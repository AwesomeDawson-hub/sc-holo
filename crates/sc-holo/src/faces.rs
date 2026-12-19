//! Remembers how many shield faces each ship has, as the game reports them
//! (1 bubble, 2 front/back, 4 quadrant), so browsing a ship or showing it
//! offline uses its real layout. Kept in `models/shield-faces.toml` (local,
//! gitignored): `CLASS_NAME = 4` for the game's class and
//! `"/pledge/ships/..." = 4` for the catalogue page it was matched to.
use std::collections::BTreeMap;
use std::path::Path;

pub const FILE: &str = "models/shield-faces.toml";
/// Layout for ships the game hasn't reported yet.
pub const DEFAULT: usize = 4;

#[derive(Default)]
pub struct Faces {
    map: BTreeMap<String, usize>,
}

impl Faces {
    pub fn load() -> Self {
        let mut map = BTreeMap::new();
        if let Ok(text) = std::fs::read_to_string(FILE) {
            for l in text.lines().map(str::trim).filter(|l| !l.starts_with('#')) {
                if let Some((k, v)) = l.split_once('=') {
                    if let Ok(n) = v.trim().parse::<usize>() {
                        if matches!(n, 1 | 2 | 4) {
                            map.insert(k.trim().trim_matches('"').to_owned(), n);
                        }
                    }
                }
            }
        }
        Faces { map }
    }

    pub fn get(&self, key: &str) -> Option<usize> {
        self.map.get(key).copied()
    }

    /// Records a count; writes the file only when something changed.
    /// Returns true if it was new or different.
    pub fn record(&mut self, key: &str, n: usize) -> bool {
        if key.is_empty() || !matches!(n, 1 | 2 | 4) || self.map.get(key) == Some(&n) {
            return false;
        }
        self.map.insert(key.to_owned(), n);
        if let Err(e) = self.save() {
            log!("saving {FILE} failed: {e}");
        }
        true
    }

    fn save(&self) -> std::io::Result<()> {
        let mut out = String::from(
            "# Shield faces per ship, as the game reported them (1 bubble, 2 front/back, 4 quadrant).\n\
             # Written by sc-holo; game class names and catalogue pages.\n",
        );
        for (k, n) in &self.map {
            out.push_str(&format!("\"{k}\" = {n}\n"));
        }
        if let Some(dir) = Path::new(FILE).parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = Path::new(FILE).with_extension("toml.part");
        std::fs::write(&tmp, out)?;
        std::fs::rename(tmp, FILE)
    }
}
