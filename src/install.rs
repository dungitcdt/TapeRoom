//! Installs the program for one user, without administrator rights, and removes
//! it again. The setup file is the program itself under another name.

use anyhow::{Context, Result, bail};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree, IPersistFile};
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Shell::*;
use windows::core::{GUID, HSTRING, Interface};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const EXE: &str = "TapeRoom.exe";
const LINK: &str = "TapeRoom.lnk";
/// What Windows calls a project file.
const KIND: &str = "TapeRoom.Project";

/// Where everything goes.
#[derive(Clone)]
pub struct Place {
    pub dir: PathBuf,
    menu: PathBuf,
    desktop: PathBuf,
    /// Registry key, below the user's own, of installed programs and of file types.
    programs: String,
    classes: String,
}

impl Place {
    pub fn real() -> Result<Self> {
        Ok(Place {
            dir: folder(&FOLDERID_LocalAppData)?.join("Programs").join("TapeRoom"),
            menu: folder(&FOLDERID_Programs)?,
            desktop: folder(&FOLDERID_Desktop)?,
            programs: r"Software\Microsoft\Windows\CurrentVersion\Uninstall\TapeRoom".into(),
            classes: r"Software\Classes".into(),
        })
    }

    pub fn exe(&self) -> PathBuf {
        self.dir.join(EXE)
    }

    pub fn installed(&self) -> bool {
        self.exe().exists()
    }

    pub fn on_desktop(&self) -> bool {
        self.desktop.join(LINK).exists()
    }

    /// Windows does not let anyone write to a program that is running.
    pub fn running(&self) -> bool {
        self.installed() && std::fs::OpenOptions::new().write(true).open(self.exe()).is_err()
    }

    /// Whether this very process is the installed program.
    pub fn is_here(&self) -> bool {
        let real = |p: &Path| p.canonicalize().ok();
        std::env::current_exe().ok().and_then(|e| real(&e)).is_some_and(|e| Some(e) == real(&self.exe()))
    }

    /// Puts `from` in place. `desktop` is None to leave the desktop as it is.
    pub fn install(&self, from: &Path, desktop: Option<bool>) -> Result<()> {
        let exe = self.exe();
        std::fs::create_dir_all(&self.dir).with_context(|| self.dir.display().to_string())?;
        // An interrupted copy must not replace a working program.
        let new = self.dir.join("TapeRoom.new");
        std::fs::copy(from, &new).with_context(|| new.display().to_string())?;
        if let Err(e) = std::fs::rename(&new, &exe) {
            let _ = std::fs::remove_file(&new);
            return Err(e).with_context(|| exe.display().to_string());
        }
        link(&self.menu.join(LINK), &exe)?;
        match desktop {
            Some(true) => link(&self.desktop.join(LINK), &exe)?,
            Some(false) => remove(&self.desktop.join(LINK))?,
            None => {}
        }

        let path = exe.display().to_string();
        let texts = [
            ("DisplayName", "TapeRoom".to_string()),
            ("DisplayVersion", VERSION.into()),
            ("Publisher", env!("CARGO_PKG_AUTHORS").into()),
            ("DisplayIcon", path.clone()),
            ("InstallLocation", self.dir.display().to_string()),
            ("UninstallString", format!("\"{path}\" --uninstall")),
            ("URLInfoAbout", format!("https://github.com/{}", crate::update::REPO)),
        ];
        for (name, value) in texts {
            set_text(&self.programs, name, &value)?;
        }
        let size = std::fs::metadata(&exe).map_or(0, |m| m.len() / 1024) as u32;
        for (name, value) in [("EstimatedSize", size), ("NoModify", 1), ("NoRepair", 1)] {
            set_number(&self.programs, name, value)?;
        }

        let kind = format!(r"{}\{KIND}", self.classes);
        set_text(&kind, "", "TapeRoom project")?;
        set_text(&format!(r"{kind}\DefaultIcon"), "", &format!("\"{path}\",0"))?;
        set_text(&format!(r"{kind}\shell\open\command"), "", &format!("\"{path}\" \"%1\""))?;
        set_text(&format!(r"{}\.taperoom", self.classes), "", KIND)?;
        tell_windows();
        Ok(())
    }

    /// Takes the program away. Projects, recordings and settings stay.
    pub fn uninstall(&self) -> Result<()> {
        let exe = self.exe();
        // A folder in which a program works cannot be deleted.
        let _ = std::env::set_current_dir(std::env::temp_dir());
        if self.is_here() {
            // A running program cannot be deleted, but it can be moved.
            let gone = std::env::temp_dir().join(format!("TapeRoom-removed-{}.exe", std::process::id()));
            if std::fs::rename(&exe, &gone).is_err() {
                bail!("{}", exe.display());
            }
            // Deletes it once this process has ended, however long its window stays open.
            const NO_WINDOW: u32 = 0x0800_0000;
            let line = format!("/d /c for /l %i in (1,1,3600) do (del \"{0}\" 2>nul & if not exist \"{0}\" (exit) else (ping -n 2 127.0.0.1 >nul))", gone.display());
            let _ = Command::new("cmd.exe").raw_arg(line).current_dir(std::env::temp_dir()).creation_flags(NO_WINDOW).spawn();
        } else {
            remove(&exe)?;
        }
        remove(&self.menu.join(LINK))?;
        remove(&self.desktop.join(LINK))?;
        let _ = std::fs::remove_dir_all(self.dir.join("addons"));
        // Only if nothing else was put there.
        let _ = std::fs::remove_dir(&self.dir);
        let ending = format!(r"{}\.taperoom", self.classes);
        if text(&ending, "").as_deref() == Some(KIND) {
            delete(&ending);
        }
        delete(&format!(r"{}\{KIND}", self.classes));
        delete(&self.programs);
        tell_windows();
        Ok(())
    }
}

fn folder(id: &GUID) -> Result<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None)?;
        let path = p.to_string();
        CoTaskMemFree(Some(p.0.cast()));
        Ok(path?.into())
    }
}

fn remove(file: &Path) -> Result<()> {
    match std::fs::remove_file(file) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e).with_context(|| file.display().to_string()),
        _ => Ok(()),
    }
}

fn link(at: &Path, exe: &Path) -> Result<()> {
    unsafe {
        let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        l.SetPath(&HSTRING::from(exe))?;
        l.SetDescription(&HSTRING::from("TapeRoom"))?;
        if let Some(dir) = exe.parent() {
            l.SetWorkingDirectory(&HSTRING::from(dir))?;
        }
        l.cast::<IPersistFile>()?.Save(&HSTRING::from(at), true).with_context(|| at.display().to_string())
    }
}

fn set(key: &str, name: &str, kind: REG_VALUE_TYPE, data: &[u8]) -> Result<()> {
    let r = unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(key), &HSTRING::from(name), kind.0, Some(data.as_ptr().cast()), data.len() as u32) };
    r.ok().with_context(|| key.to_string())
}

fn set_text(key: &str, name: &str, value: &str) -> Result<()> {
    let data: Vec<u8> = value.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    set(key, name, REG_SZ, &data)
}

fn set_number(key: &str, name: &str, value: u32) -> Result<()> {
    set(key, name, REG_DWORD, &value.to_le_bytes())
}

fn text(key: &str, name: &str) -> Option<String> {
    let mut buf = [0u16; 1024];
    let mut size = size_of_val(&buf) as u32;
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, &HSTRING::from(key), &HSTRING::from(name), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr().cast()), Some(&mut size)) };
    (r == ERROR_SUCCESS).then(|| String::from_utf16_lossy(&buf[..(size as usize / 2).saturating_sub(1)]))
}

fn delete(key: &str) {
    let _ = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(key)) };
}

/// Icons and file types are read again.
fn tell_windows() {
    if !cfg!(test) {
        unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
    }
}

/// What the program was started for.
#[derive(Clone, Debug, PartialEq)]
pub enum Job {
    Setup,
    /// An update that needs no answers. Opens this project afterwards.
    Update(Option<PathBuf>),
    Remove,
}

pub fn job(args: &[String]) -> Option<Job> {
    let name = Path::new(args.first()?).file_stem()?.to_string_lossy().to_lowercase();
    match args.get(1).map(String::as_str) {
        Some("--uninstall") => Some(Job::Remove),
        Some("--update") => Some(Job::Update(args.get(2).map(PathBuf::from))),
        Some("--install") => Some(Job::Setup),
        None if name.contains("setup") => Some(Job::Setup),
        _ => None,
    }
}

/// Replaces the program once it has ended, and starts the new one.
pub fn update(place: &Place, open: Option<&Path>) -> Result<()> {
    let from = Instant::now();
    while place.running() && from.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(Duration::from_millis(100));
    }
    place.install(&std::env::current_exe()?, None)?;
    start(place, open)
}

pub fn start(place: &Place, open: Option<&Path>) -> Result<()> {
    Command::new(place.exe()).args(open).current_dir(&place.dir).spawn()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_installed_and_removed_without_a_trace() {
        unsafe {
            use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        // Everything goes to places of its own, not to those of the person running this.
        let root = std::env::temp_dir().join(format!("taperoom-install-{}", std::process::id()));
        let key = format!(r"Software\TapeRoom-test-{}", std::process::id());
        let place = Place { dir: root.join("Programs/TapeRoom"), menu: root.join("menu"), desktop: root.join("desktop"), programs: format!(r"{key}\programs"), classes: format!(r"{key}\classes") };
        for d in [&place.menu, &place.desktop] {
            std::fs::create_dir_all(d).unwrap();
        }
        let setup = root.join("setup.exe");
        std::fs::write(&setup, b"one").unwrap();
        assert!(!place.installed() && !place.running());
        place.install(&setup, Some(true)).unwrap();
        assert_eq!(std::fs::read(place.exe()).unwrap(), b"one");
        assert!(place.on_desktop() && place.menu.join(LINK).exists());
        assert_eq!(text(&place.programs, "DisplayVersion").unwrap(), VERSION);
        assert_eq!(text(&format!(r"{}\.taperoom", place.classes), "").unwrap(), KIND);
        let command = text(&format!(r"{}\{KIND}\shell\open\command", place.classes), "").unwrap();
        assert_eq!(command, format!("\"{}\" \"%1\"", place.exe().display()));

        // An update respects a shortcut that was thrown away.
        std::fs::remove_file(place.desktop.join(LINK)).unwrap();
        std::fs::write(&setup, b"two").unwrap();
        place.install(&setup, None).unwrap();
        assert!(!place.on_desktop() && std::fs::read(place.exe()).unwrap() == b"two");

        place.uninstall().unwrap();
        assert!(!place.dir.exists() && !place.menu.join(LINK).exists());
        assert!(text(&place.programs, "DisplayName").is_none() && text(&format!(r"{}\.taperoom", place.classes), "").is_none());
        delete(&key);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_name_of_the_file_tells_what_to_do() {
        let of = |args: &[&str]| job(&args.iter().map(|a| a.to_string()).collect::<Vec<_>>());
        assert_eq!(of(&[r"C:\Downloads\TapeRoom-1.1.0-Setup (1).exe"]), Some(Job::Setup));
        assert_eq!(of(&["TapeRoom.exe"]), None);
        assert_eq!(of(&["TapeRoom.exe", "song.taperoom"]), None);
        assert_eq!(of(&["TapeRoom.exe", "--uninstall"]), Some(Job::Remove));
        assert_eq!(of(&["x-Setup.exe", "--update", "a.taperoom"]), Some(Job::Update(Some("a.taperoom".into()))));
    }
}
