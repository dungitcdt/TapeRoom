//! A copy of unsaved work, written every few seconds, so that a crash (often a
//! plugin's) or a power cut costs next to nothing.
//!
//! Each running TapeRoom has its own file and holds a lock beside it. A file
//! whose lock is free was left behind by a program that did not end properly.

use crate::model::Project;
use crate::session::config_dir;
use serde::{Deserialize, Serialize};
use std::fs::{File, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

/// A recording that was still running.
#[derive(Clone, Serialize, Deserialize)]
pub struct Unfinished {
    pub track: u64,
    pub path: PathBuf,
    /// All in samples.
    pub rate: u32,
    pub start: i64,
    pub latency: usize,
    pub region: (i64, i64),
    pub looped: Option<(i64, i64)>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Copy {
    /// Where the project was saved, if ever.
    pub path: Option<PathBuf>,
    pub project: Project,
    pub takes: Vec<Unfinished>,
}

/// Work left behind by a program that ended badly.
pub struct Leftover {
    pub file: PathBuf,
    pub when: SystemTime,
    pub copy: Copy,
}

impl Leftover {
    pub fn remove(&self) {
        let _ = std::fs::remove_file(&self.file);
        let _ = std::fs::remove_file(lock_of(&self.file));
    }
}

fn dir() -> PathBuf {
    config_dir().join("recovery")
}

fn lock_of(file: &Path) -> PathBuf {
    file.with_extension("lock")
}

/// Opens the lock so that nobody else can, for as long as the file is held.
fn lock(file: &Path) -> std::io::Result<File> {
    OpenOptions::new().write(true).create(true).truncate(false).share_mode(0).open(lock_of(file))
}

pub fn leftovers() -> Vec<Leftover> {
    let mut found = vec![];
    for entry in std::fs::read_dir(dir()).into_iter().flatten().flatten() {
        let file = entry.path();
        if file.extension().is_none_or(|e| e != "json") || lock(&file).is_err() {
            continue;
        }
        let when = entry.metadata().and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
        let copy = std::fs::read(&file).ok().and_then(|d| serde_json::from_slice(&d).ok());
        found.extend(copy.map(|copy| Leftover { file, when, copy }));
    }
    found.sort_by_key(|l| std::cmp::Reverse(l.when));
    found
}

#[derive(Default)]
struct State {
    /// Counts the copies; an older one never replaces a newer one.
    newest: u64,
    written: u64,
    lock: Option<File>,
}

pub struct Recovery {
    file: PathBuf,
    state: Arc<Mutex<State>>,
    next: u64,
}

impl Recovery {
    pub fn new() -> Self {
        let stamp = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_nanos();
        Recovery { file: dir().join(format!("{stamp}-{}.json", std::process::id())), state: Arc::default(), next: 0 }
    }

    /// Writes a copy without holding up the caller.
    pub fn write(&mut self, copy: Copy) -> std::thread::JoinHandle<()> {
        self.next += 1;
        let (number, file, state) = (self.next, self.file.clone(), self.state.clone());
        state.lock().unwrap().newest = number;
        std::thread::spawn(move || {
            let Ok(data) = serde_json::to_vec(&copy) else { return };
            let mut s = state.lock().unwrap();
            // Something newer, or a removal, came first.
            if s.newest != number {
                return;
            }
            let _ = std::fs::create_dir_all(dir());
            if s.lock.is_none() {
                s.lock = lock(&file).ok();
            }
            let tmp = file.with_extension("tmp");
            match std::fs::write(&tmp, data).and_then(|_| std::fs::rename(&tmp, &file)) {
                Ok(()) => s.written = number,
                Err(e) => eprintln!("cannot write the recovery file: {e}"),
            }
        })
    }

    /// The work is saved or no longer wanted.
    pub fn clear(&mut self) {
        self.next += 1;
        let mut s = self.state.lock().unwrap();
        s.newest = self.next;
        if std::mem::take(&mut s.written) > 0 {
            let _ = std::fs::remove_file(&self.file);
        }
        if s.lock.take().is_some() {
            let _ = std::fs::remove_file(lock_of(&self.file));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_abandoned_work_is_offered() {
        let mut project = Project::default();
        project.bpm = 91.0;
        let copy = Copy { path: None, project, takes: vec![] };
        let mine = |l: &Leftover| l.copy.project.bpm == 91.0;
        let mut r = Recovery::new();
        r.write(copy.clone()).join().unwrap();
        // Still held by the program that wrote it.
        assert!(!leftovers().iter().any(mine));
        r.state.lock().unwrap().lock = None;
        let left = leftovers();
        assert_eq!(left.iter().filter(|l| mine(l)).count(), 1);
        left.iter().filter(|l| mine(l)).for_each(Leftover::remove);
        assert!(!r.file.exists());
        r.write(copy).join().unwrap();
        r.clear();
        assert!(!r.file.exists() && !lock_of(&r.file).exists());
    }
}
