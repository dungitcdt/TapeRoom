//! Looks for a newer version among the releases on GitHub and fetches its setup file.

use crate::install::{Place, VERSION};
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use windows::Win32::Networking::WinHttp::*;
use windows::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
use windows::core::{HSTRING, PCWSTR, w};

pub const REPO: &str = "dungitcdt/TapeRoom";
/// Time between two looks on its own, in seconds.
pub const EVERY: u64 = 20 * 60 * 60;
/// Far more than a setup file will ever need.
const LARGEST: usize = 300 << 20;

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub version: String,
    pub notes: String,
    url: String,
    /// SHA-256 of the file, in hex.
    hash: String,
    size: usize,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum State {
    #[default]
    Idle,
    Looking,
    /// This is the latest version.
    Latest,
    Found(Found),
    /// How much of it is here, from 0 to 1.
    Fetching(Found, f32),
    Ready(Found, PathBuf),
    Failed(String),
}

#[derive(Clone, Default)]
pub struct Updater(Arc<Mutex<State>>);

impl Updater {
    pub fn state(&self) -> State {
        self.0.lock().unwrap().clone()
    }

    #[cfg(test)]
    pub fn set(&self, s: State) {
        *self.0.lock().unwrap() = s;
    }

    /// Looks for a newer version. A look nobody asked for keeps failures to itself.
    pub fn look(&self, asked: bool, wake: Arc<dyn Fn() + Send + Sync>) {
        let state = self.0.clone();
        *state.lock().unwrap() = if asked { State::Looking } else { State::Idle };
        std::thread::spawn(move || {
            let result = latest();
            *state.lock().unwrap() = match result {
                Ok(Some(f)) => State::Found(f),
                Ok(None) => State::Latest,
                Err(e) if asked => State::Failed(format!("{e:#}")),
                Err(_) => State::Idle,
            };
            wake();
        });
    }

    pub fn fetch(&self, found: Found, wake: Arc<dyn Fn() + Send + Sync>) {
        let state = self.0.clone();
        *state.lock().unwrap() = State::Fetching(found.clone(), 0.0);
        std::thread::spawn(move || {
            let result = get(&found.url, LARGEST, &|have| {
                *state.lock().unwrap() = State::Fetching(found.clone(), (have as f32 / found.size.max(1) as f32).min(1.0));
                wake();
            });
            let result = result.and_then(|data| keep(&found, &data));
            *state.lock().unwrap() = match result {
                Ok(path) => State::Ready(found, path),
                Err(e) => State::Failed(format!("{e:#}")),
            };
            wake();
        });
    }
}

/// Starts the setup file. An installed program is replaced without questions.
pub fn start(setup: &Path, open: Option<&Path>) -> Result<()> {
    let mut c = Command::new(setup);
    if Place::real()?.is_here() {
        c.arg("--update").args(open);
    }
    c.current_dir(std::env::temp_dir()).spawn()?;
    Ok(())
}

/// Checks a setup file and saves it.
fn keep(found: &Found, data: &[u8]) -> Result<PathBuf> {
    ensure!(sha256(data)? == found.hash, "The file arrived damaged.");
    let path = std::env::temp_dir().join(format!("TapeRoom-{}-Setup.exe", found.version));
    std::fs::write(&path, data).with_context(|| path.display().to_string())?;
    Ok(path)
}

pub fn sha256(data: &[u8]) -> Result<String> {
    let mut out = [0u8; 32];
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut out) }.ok()?;
    Ok(out.iter().map(|b| format!("{b:02x}")).collect())
}

fn latest() -> Result<Option<Found>> {
    let data = get(&format!("https://api.github.com/repos/{REPO}/releases/latest"), 4 << 20, &|_| ())?;
    newer(&data, VERSION)
}

/// The release in an answer of GitHub, if it is newer than `than`.
fn newer(answer: &[u8], than: &str) -> Result<Option<Found>> {
    #[derive(Deserialize)]
    struct Asset {
        name: String,
        browser_download_url: String,
        size: usize,
        digest: Option<String>,
    }
    #[derive(Deserialize)]
    struct Release {
        tag_name: String,
        body: Option<String>,
        assets: Vec<Asset>,
    }
    let r: Release = serde_json::from_slice(answer).context("GitHub")?;
    let version = r.tag_name.trim_start_matches('v').to_string();
    let Some(numbers) = numbers(&version) else { bail!("{version}") };
    if Some(numbers) <= self::numbers(than) {
        return Ok(None);
    }
    let setup = r.assets.into_iter().find(|a| a.name.ends_with("-Setup.exe"));
    let Some((a, hash)) = setup.and_then(|a| Some((a.digest.as_deref()?.strip_prefix("sha256:")?.to_lowercase(), a))).map(|(h, a)| (a, h)) else {
        bail!("TapeRoom {version} has no setup file.");
    };
    Ok(Some(Found { version, notes: r.body.unwrap_or_default(), url: a.browser_download_url, hash, size: a.size }))
}

/// 1.10.0 comes after 1.9.2.
pub fn numbers(version: &str) -> Option<[u32; 3]> {
    let mut parts = version.split('.').map(|p| p.parse().ok());
    let all = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(all)
}

/// Closes itself, whatever happens.
struct Handle(*mut c_void);

impl Handle {
    fn new(h: *mut c_void) -> Result<Self> {
        if h.is_null() {
            return Err(windows::core::Error::from_thread().into());
        }
        Ok(Handle(h))
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

/// Reads an address over HTTPS. Windows checks the certificate and does not
/// follow a redirection to an address without one.
pub fn get(url: &str, most: usize, progress: &dyn Fn(usize)) -> Result<Vec<u8>> {
    let (host, path) = url.strip_prefix("https://").and_then(|u| u.split_once('/')).with_context(|| url.to_string())?;
    unsafe {
        let session = Handle::new(WinHttpOpen(w!("TapeRoom"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0))?;
        WinHttpSetTimeouts(session.0, 10_000, 10_000, 15_000, 30_000)?;
        let server = Handle::new(WinHttpConnect(session.0, &HSTRING::from(host), 443, 0))?;
        let request = Handle::new(WinHttpOpenRequest(server.0, w!("GET"), &HSTRING::from(format!("/{path}")), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), WINHTTP_FLAG_SECURE))?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0)?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut())?;
        let (mut status, mut size) = (0u32, 4u32);
        WinHttpQueryHeaders(request.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(), Some((&raw mut status).cast()), &mut size, std::ptr::null_mut())?;
        ensure!(status == 200, "{host}: HTTP {status}");
        let mut data = vec![];
        let mut part = vec![0u8; 256 << 10];
        loop {
            let mut n = 0u32;
            WinHttpReadData(request.0, part.as_mut_ptr().cast(), part.len() as u32, &mut n)?;
            if n == 0 {
                return Ok(data);
            }
            data.extend_from_slice(&part[..n as usize]);
            ensure!(data.len() <= most, "{host}: too long");
            progress(data.len());
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn found(version: &str) -> Found {
        Found { version: version.into(), notes: "### Edit\n- **Better**".into(), url: String::new(), hash: String::new(), size: 1 }
    }

    #[test]
    fn a_newer_release_is_found() {
        let answer = |tag: &str, file: &str| {
            format!(r#"{{"tag_name":"{tag}","body":"- Better","assets":[{{"name":"x.zip","browser_download_url":"https://a/x","size":1,"digest":null}},{{"name":"{file}","browser_download_url":"https://a/s","size":3,"digest":"sha256:BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD"}}]}}"#)
        };
        let found = newer(answer("v1.10.0", "TapeRoom-1.10.0-Setup.exe").as_bytes(), "1.9.2").unwrap().unwrap();
        assert_eq!((found.version.as_str(), found.url.as_str(), found.notes.as_str()), ("1.10.0", "https://a/s", "- Better"));
        for tag in ["v1.9.2", "v1.9.1", "v0.10.0"] {
            assert!(newer(answer(tag, "TapeRoom-Setup.exe").as_bytes(), "1.9.2").unwrap().is_none());
        }
        assert!(newer(answer("v2.0.0", "other.exe").as_bytes(), "1.9.2").is_err());
        assert!(newer(b"{}", "1.9.2").is_err());

        // Only what GitHub promised is kept.
        let found = Found { version: format!("0.0.{}", std::process::id()), ..found };
        assert!(keep(&found, b"abd").is_err());
        let path = keep(&found, b"abc").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"abc");
        std::fs::remove_file(path).unwrap();
    }
}
