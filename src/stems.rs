//! Takes the voice out of a song with the help of an add-on: a program of its
//! own in the folder `addons` beside TapeRoom. It writes what it does line by
//! line, and stops by itself when TapeRoom ends.

use crate::i18n::tr;
use crate::media;
use anyhow::{Context, Result, anyhow, bail};
use std::io::{BufRead, BufReader};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// The sample rate the add-on works at.
const RATE: u32 = 44_100;

/// Where the add-on belongs.
pub fn place() -> Result<PathBuf> {
    Ok(std::env::current_exe()?.parent().context("folder")?.join("addons").join("stems").join("taperoom-stems.exe"))
}

/// The add-on, if it is there.
pub fn addon() -> Option<PathBuf> {
    place().ok().filter(|p| p.exists())
}

/// What an add-on says about itself.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct About {
    /// Megabytes that are fetched before the first use.
    pub missing: u64,
    pub version: String,
    /// `open` if it needs no key, `none` if one is missing, `ok` if it has one.
    pub licence: String,
}

pub fn about(addon: &Path) -> Option<About> {
    let mut about = About::default();
    let mut known = false;
    talk(addon, &["check".as_ref()], &Arc::default(), &mut |line| match line.split_once(' ') {
        Some(("missing", b)) => {
            known = true;
            about.missing = b.parse::<u64>().unwrap_or(0).div_ceil(1_000_000);
        }
        Some(("version", v)) => about.version = v.into(),
        Some(("licence", l)) => about.licence = l.into(),
        _ => {}
    })
    .ok()?;
    known.then_some(about)
}

/// Uses a key on this computer.
pub fn activate(addon: &Path, key: &str) -> Result<()> {
    talk(addon, &["activate".as_ref(), key.as_ref()], &Arc::default(), &mut |_| ())
}

/// Frees the key of this computer for another one.
pub fn release(addon: &Path) -> Result<()> {
    talk(addon, &["release".as_ref()], &Arc::default(), &mut |_| ())
}

/// Puts what went wrong with a key into words.
fn in_words(error: &str) -> String {
    match error {
        "key missing" => tr("Voice separation needs a key. Enter it in the plugin store.").into(),
        "key unknown" => tr("This key is not known. Look whether all of it was entered.").into(),
        "key refused" => tr("This key is in use on as many computers as it allows, or it has ended.").into(),
        "key ended" => tr("This key is no longer valid.").into(),
        e if e.starts_with("shop") => tr("The shop cannot be reached. Try again later.").into(),
        e => e.into(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    Fetching,
    Reading,
    Splitting,
}

#[derive(Default)]
struct Running {
    child: Option<Child>,
    cancelled: bool,
}

/// What is wanted of the add-on.
pub struct Order {
    pub addon: PathBuf,
    pub song: PathBuf,
    /// The part of the song, in seconds.
    pub from: f64,
    pub to: f64,
    pub best: bool,
    pub voice: PathBuf,
    pub music: PathBuf,
}

/// Work that is going on.
#[derive(Clone)]
pub struct Job {
    now: Arc<Mutex<(Step, f64, Instant)>>,
    running: Arc<Mutex<Running>>,
}

impl Job {
    /// `finished` is told None if the work was cancelled.
    pub fn start(order: Order, wake: Arc<dyn Fn() + Send + Sync>, finished: impl FnOnce(Option<Result<()>>) + Send + 'static) -> Job {
        let job = Job { now: Arc::new(Mutex::new((Step::Reading, 0.0, Instant::now()))), running: Arc::default() };
        let me = job.clone();
        std::thread::spawn(move || {
            let result = me.work(&order, &wake);
            let cancelled = me.running.lock().unwrap().cancelled;
            if cancelled || result.is_err() {
                let _ = std::fs::remove_file(&order.voice);
                let _ = std::fs::remove_file(&order.music);
            }
            finished((!cancelled).then_some(result));
            wake();
        });
        job
    }

    /// The present step, how much of it is done, and the seconds it still needs.
    pub fn now(&self) -> (Step, f64, Option<f64>) {
        let (step, part, since) = *self.now.lock().unwrap();
        let spent = since.elapsed().as_secs_f64();
        (step, part, (part > 0.02 && spent > 5.0).then(|| spent * (1.0 - part) / part))
    }

    pub fn cancel(&self) {
        let mut r = self.running.lock().unwrap();
        r.cancelled = true;
        if let Some(c) = &mut r.child {
            let _ = c.kill();
        }
    }

    fn work(&self, o: &Order, wake: &Arc<dyn Fn() + Send + Sync>) -> Result<()> {
        let begin = |step| *self.now.lock().unwrap() = (step, 0.0, Instant::now());
        let mut listen = |line: &str| {
            if let Some(x) = line.strip_prefix("progress ").and_then(|x| x.parse().ok()) {
                self.now.lock().unwrap().1 = x;
                wake();
            }
        };
        if about(&o.addon).is_none_or(|a| a.missing > 0) {
            begin(Step::Fetching);
            talk(&o.addon, &["fetch".as_ref()], &self.running, &mut listen)?;
        }
        begin(Step::Reading);
        let song = media::load_audio(&o.song, RATE)?;
        let given = o.voice.with_extension("song.tmp");
        let result = (|| {
            write_part(&song, o.from, o.to, &given)?;
            drop(song);
            begin(Step::Splitting);
            let mut args = vec!["split".as_ref(), given.as_path(), &o.voice, &o.music];
            if o.best {
                args.push("best".as_ref());
            }
            talk(&o.addon, &args, &self.running, &mut listen)
        })();
        let _ = std::fs::remove_file(&given);
        result
    }
}

fn write_part(song: &media::AudioSource, from: f64, to: f64, path: &Path) -> Result<()> {
    let (l, r) = (&song.channels[0], song.channels.last().context("sound")?);
    let at = |t: f64| ((t * RATE as f64).round().max(0.0) as usize).min(l.len());
    if at(to) <= at(from) {
        bail!(tr("The clip has no sound."));
    }
    let spec = hound::WavSpec { channels: 2, sample_rate: RATE, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
    let mut file = hound::WavWriter::create(path, spec)?;
    for i in at(from)..at(to) {
        file.write_sample(l[i])?;
        file.write_sample(r[i])?;
    }
    Ok(file.finalize()?)
}

/// Starts the add-on and hands on each line it writes, until it is done.
fn talk(addon: &Path, args: &[&Path], running: &Arc<Mutex<Running>>, line: &mut dyn FnMut(&str)) -> Result<()> {
    // Without a window, and behind whatever is playing.
    const FLAGS: u32 = 0x0800_0000 | 0x0000_4000;
    let mut child = {
        let mut r = running.lock().unwrap();
        if r.cancelled {
            bail!("cancelled");
        }
        // It ends when its input is closed, which happens if TapeRoom ends.
        let mut c = Command::new(addon).args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).creation_flags(FLAGS).spawn().with_context(|| addon.display().to_string())?;
        let out = c.stdout.take();
        r.child = Some(c);
        out
    };
    let mut end = Err(anyhow!(tr("The add-on ended unexpectedly.")));
    for text in BufReader::new(child.take().context("output")?).lines().map_while(Result::ok) {
        match text.trim() {
            "done" => end = Ok(()),
            t => match t.strip_prefix("error ") {
                Some(e) => end = Err(anyhow!(in_words(e))),
                None => line(t),
            },
        }
    }
    if let Some(mut c) = running.lock().unwrap().child.take() {
        let _ = c.wait();
    }
    end
}
