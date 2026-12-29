//! Translations. English text in the code is the key, so English needs no file
//! and a missing translation simply shows in English.
//!
//! Built-in languages live in `assets/lang`. Users can add more by putting
//! `<name>.json` files of the same shape in the `languages` settings folder.

use std::collections::HashMap;
use std::fmt::Display;
use std::path::Path;
use std::sync::{LazyLock, RwLock};

type Table = HashMap<String, &'static str>;

const BUILT_IN: [(&str, &str); 9] = [
    ("vi", include_str!("../assets/lang/vi.json")),
    ("zh", include_str!("../assets/lang/zh.json")),
    ("es", include_str!("../assets/lang/es.json")),
    ("fr", include_str!("../assets/lang/fr.json")),
    ("de", include_str!("../assets/lang/de.json")),
    ("pt", include_str!("../assets/lang/pt.json")),
    ("ja", include_str!("../assets/lang/ja.json")),
    ("ko", include_str!("../assets/lang/ko.json")),
    ("ru", include_str!("../assets/lang/ru.json")),
];
/// The entry in each file that holds the language's own name.
const NAME: &str = "@name";

struct State {
    languages: Vec<(String, &'static Table)>,
}

static STATE: LazyLock<RwLock<State>> = LazyLock::new(|| {
    let languages = BUILT_IN.iter().map(|(code, json)| (code.to_string(), parse(json).expect("built-in language"))).collect();
    RwLock::new(State { languages })
});

/// The language in use; none for English.
#[cfg(not(test))]
static CURRENT: RwLock<Option<&'static Table>> = RwLock::new(None);

// Tests run side by side, so each has a language of its own.
#[cfg(test)]
thread_local!(static CURRENT: std::cell::Cell<Option<&'static Table>> = const { std::cell::Cell::new(None) });

fn current() -> Option<&'static Table> {
    #[cfg(not(test))]
    return *CURRENT.read().unwrap();
    #[cfg(test)]
    CURRENT.get()
}

/// Languages stay loaded for the life of the app, so text can be `'static`.
fn parse(json: &str) -> serde_json::Result<&'static Table> {
    let map: HashMap<String, String> = serde_json::from_str(json)?;
    Ok(Box::leak(Box::new(map.into_iter().map(|(k, v)| (k, &*v.leak())).collect())))
}

/// Adds the user's own language files. Returns a message for each broken one.
pub fn load_user_languages(dir: &Path) -> Vec<String> {
    let mut problems = vec![];
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let code = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        match std::fs::read_to_string(&path).map_err(|e| e.to_string()).and_then(|s| parse(&s).map_err(|e| e.to_string())) {
            Ok(table) => {
                let mut s = STATE.write().unwrap();
                s.languages.retain(|(c, _)| *c != code);
                s.languages.push((code, table));
            }
            Err(e) => problems.push(format!("{}: {e}", path.display())),
        }
    }
    problems
}

/// (code, display name) of every language; English is first.
pub fn languages() -> Vec<(String, String)> {
    let s = STATE.read().unwrap();
    let others = s.languages.iter().map(|(c, t)| (c.clone(), t.get(NAME).copied().unwrap_or(c).to_string()));
    std::iter::once(("en".to_string(), "English".to_string())).chain(others).collect()
}

/// Every text of the language in use.
#[cfg(test)]
pub fn texts() -> Vec<&'static str> {
    current().map(|t| t.values().copied().collect()).unwrap_or_default()
}

pub fn set_language(code: &str) {
    let table = STATE.read().unwrap().languages.iter().find(|(c, _)| c == code).map(|(_, t)| *t);
    #[cfg(not(test))]
    (*CURRENT.write().unwrap() = table);
    #[cfg(test)]
    CURRENT.set(table);
}

pub fn tr(english: &'static str) -> &'static str {
    current().and_then(|t| t.get(english).copied()).unwrap_or(english)
}

/// Translates, then fills each `{}` in order.
pub fn trf(english: &'static str, args: &[&dyn Display]) -> String {
    let mut out = String::new();
    let mut args = args.iter();
    let mut parts = tr(english).split("{}");
    out += parts.next().unwrap_or_default();
    for part in parts {
        if let Some(a) = args.next() {
            out += &a.to_string();
        }
        out += part;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sources(dir: &Path, out: &mut String) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            if e.path().is_dir() {
                sources(&e.path(), out);
            } else if !e.path().ends_with("i18n.rs") {
                *out += &std::fs::read_to_string(e.path()).unwrap();
            }
        }
    }

    /// Every string passed to `tr` or `trf` in the source code.
    fn used_keys() -> Vec<String> {
        let mut code = String::new();
        sources(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut code);
        let mut keys = vec![];
        for (at, _) in code.match_indices("tr(").chain(code.match_indices("trf(")) {
            let rest = code[at..].split_once('(').unwrap().1.trim_start();
            if let Some(rest) = rest.strip_prefix('"') {
                let end = rest.char_indices().find(|(i, c)| *c == '"' && !rest[..*i].ends_with('\\')).unwrap().0;
                keys.push(rest[..end].replace("\\\"", "\"").replace("\\n", "\n"));
            }
        }
        keys.sort();
        keys.dedup();
        keys
    }

    #[test]
    fn every_language_is_complete() {
        let keys = used_keys();
        assert!(keys.len() > 50, "the source scan is broken");
        for (code, json) in BUILT_IN {
            let table: HashMap<String, String> = serde_json::from_str(json).unwrap();
            let missing: Vec<_> = keys.iter().filter(|k| !table.contains_key(*k)).collect();
            assert!(missing.is_empty(), "{code}.json lacks: {missing:#?}");
            let stale: Vec<_> = table.keys().filter(|k| *k != NAME && !keys.contains(k)).collect();
            assert!(stale.is_empty(), "{code}.json has unused entries: {stale:#?}");
            for (k, v) in &table {
                assert_eq!(k.matches("{}").count(), v.matches("{}").count(), "placeholders differ in {k:?}");
            }
        }
    }
}
