//! The plugin store: what can be bought for TapeRoom, and fetching it. The list
//! is a file in the repository, so prices change without a new version. Buying
//! happens in the browser; the add-on itself checks the key.

use crate::stems::{self, About};
use crate::update::{self, REPO};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const LIST: &str = include_str!("../store/addons.json");
/// Far more than an add-on will ever need. Its model is fetched by itself.
const LARGEST: usize = 100 << 20;

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Offer {
    pub id: String,
    pub version: String,
    /// As it is shown, with its currency.
    pub price: String,
    /// The page where it is paid.
    pub buy: String,
    url: String,
    sha256: String,
    size: usize,
}

impl Offer {
    pub fn on_sale(&self) -> bool {
        [&self.buy, &self.url].iter().all(|u| u.starts_with("https://")) && self.sha256.len() == 64
    }
}

/// Everything in a list, which always has the voice separation.
fn read(list: &[u8]) -> Result<Vec<Offer>> {
    #[derive(Deserialize)]
    struct List {
        addons: Vec<Offer>,
    }
    let list: List = serde_json::from_slice(list).context("addons.json")?;
    ensure!(list.addons.iter().any(|o| o.id == "stems"), "addons.json");
    Ok(list.addons)
}

#[derive(Clone, Debug)]
pub struct State {
    pub offers: Vec<Offer>,
    /// The voice separation on this computer.
    pub here: Option<About>,
    /// Something is going on, with how much of it is done if that is known.
    pub work: Option<Option<f32>>,
    pub failed: Option<String>,
}

impl State {
    pub fn offer(&self, id: &str) -> Offer {
        self.offers.iter().find(|o| o.id == id).cloned().unwrap_or_default()
    }
}

#[derive(Clone)]
pub struct Store(Arc<Mutex<State>>);

impl Default for Store {
    fn default() -> Self {
        Store(Arc::new(Mutex::new(State { offers: read(LIST.as_bytes()).unwrap_or_default(), here: None, work: None, failed: None })))
    }
}

type Wake = Arc<dyn Fn() + Send + Sync>;

impl Store {
    pub fn state(&self) -> State {
        self.0.lock().unwrap().clone()
    }

    #[cfg(test)]
    pub fn set(&self, s: State) {
        *self.0.lock().unwrap() = s;
    }

    /// Reads the latest list, and looks at what is installed.
    pub fn look(&self, wake: Wake) {
        self.work(wake, |s| {
            s.see();
            // Without a network the list that came with this version stays.
            if let Ok(offers) = update::get(&format!("https://raw.githubusercontent.com/{REPO}/main/store/addons.json"), 1 << 20, &|_| ()).and_then(|l| read(&l)) {
                s.0.lock().unwrap().offers = offers;
            }
            Ok(())
        });
    }

    /// Installs the add-on if it is not there, and opens it with a key.
    pub fn activate(&self, key: String, wake: Wake) {
        let w = wake.clone();
        self.work(wake, move |s| {
            let addon = match stems::addon() {
                Some(a) => a,
                None => s.fetch(&w)?,
            };
            stems::activate(&addon, key.trim())
        });
    }

    pub fn install(&self, wake: Wake) {
        let w = wake.clone();
        self.work(wake, move |s| s.fetch(&w).map(|_| ()));
    }

    /// Takes the key off this computer.
    pub fn release(&self, wake: Wake) {
        self.work(wake, |_| stems::addon().map_or(Ok(()), |a| stems::release(&a)));
    }

    /// Removes the add-on with its model. The key stays for the next time.
    pub fn remove(&self, wake: Wake) {
        self.work(wake, |_| {
            let dir = stems::place()?;
            let dir = dir.parent().context("folder")?;
            std::fs::remove_dir_all(dir).with_context(|| dir.display().to_string())
        });
    }

    fn work(&self, wake: Wake, job: impl FnOnce(&Store) -> Result<()> + Send + 'static) {
        {
            let mut s = self.0.lock().unwrap();
            if s.work.is_some() {
                return;
            }
            (s.work, s.failed) = (Some(None), None);
        }
        let me = self.clone();
        std::thread::spawn(move || {
            let result = job(&me);
            me.see();
            let mut s = me.0.lock().unwrap();
            (s.work, s.failed) = (None, result.err().map(|e| format!("{e:#}")));
            drop(s);
            wake();
        });
    }

    fn see(&self) {
        let here = stems::addon().and_then(|a| stems::about(&a));
        self.0.lock().unwrap().here = here;
    }

    fn fetch(&self, wake: &Wake) -> Result<PathBuf> {
        let offer = self.state().offer("stems");
        ensure!(offer.on_sale(), "addons.json");
        let data = update::get(&offer.url, LARGEST, &|have| {
            self.0.lock().unwrap().work = Some(Some((have as f32 / offer.size.max(1) as f32).min(1.0)));
            wake();
        })?;
        self.0.lock().unwrap().work = Some(None);
        let to = stems::place()?;
        put(&offer, &data, &to)?;
        Ok(to)
    }
}

/// Checks an add-on and saves it.
fn put(offer: &Offer, data: &[u8], to: &Path) -> Result<()> {
    ensure!(update::sha256(data)? == offer.sha256.to_lowercase(), "The file arrived damaged.");
    let say = || to.display().to_string();
    std::fs::create_dir_all(to.parent().context("folder")?).with_context(say)?;
    let new = to.with_extension("new");
    std::fs::write(&new, data).with_context(say)?;
    std::fs::rename(&new, to).with_context(say)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn on_sale() -> Offer {
        Offer { id: "stems".into(), version: "1.0.0".into(), price: "$9".into(), buy: "https://a/buy".into(), url: "https://a/x.exe".into(), sha256: "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD".into(), size: 3 }
    }

    #[test]
    fn only_a_complete_offer_is_sold_and_only_the_right_file_kept() {
        assert!(!read(LIST.as_bytes()).unwrap()[0].version.is_empty());
        let offer = on_sale();
        assert!(offer.on_sale());
        for broken in [Offer { buy: "http://a".into(), ..offer.clone() }, Offer { url: String::new(), ..offer.clone() }, Offer { sha256: String::new(), ..offer.clone() }] {
            assert!(!broken.on_sale());
        }
        assert!(read(b"<html>").is_err() && read(br#"{"addons":[]}"#).is_err());

        let dir = std::env::temp_dir().join(format!("taperoom-store-{}", std::process::id()));
        let to = dir.join("stems").join("x.exe");
        assert!(put(&offer, b"abd", &to).is_err() && !to.exists());
        put(&offer, b"abc", &to).unwrap();
        // An update takes its place.
        put(&offer, b"abc", &to).unwrap();
        assert_eq!(std::fs::read_dir(dir.join("stems")).unwrap().count(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
