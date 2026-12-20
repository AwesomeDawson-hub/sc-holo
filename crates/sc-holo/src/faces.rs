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

/// Folds quadrant faces (Front, Back, Left, Right) into a smaller layout, for
/// the test game, which always sends four: 2 = front half / back half (each
/// side covers both halves, so it counts half to each), 1 = one bubble at the
/// average. Other counts are returned unchanged.
pub fn fold(faces: &[f32], n: usize) -> Vec<f32> {
    if faces.len() != 4 || n == 4 {
        return faces.to_vec();
    }
    match n {
        1 => vec![faces.iter().sum::<f32>() / 4.0],
        2 => {
            let sides = (faces[2] + faces[3]) / 4.0;
            vec![faces[0] / 2.0 + sides, faces[1] / 2.0 + sides]
        }
        _ => faces.to_vec(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folds_quadrants() {
        let q = [0.2, 1.0, 0.6, 0.4];
        assert_eq!(fold(&q, 4), q.to_vec());
        // Front 0.2 and back 1.0, each with a quarter of left 0.6 and right 0.4.
        let two = fold(&q, 2);
        assert!((two[0] - 0.35).abs() < 1e-6 && (two[1] - 0.75).abs() < 1e-6, "{two:?}");
        assert!((fold(&q, 1)[0] - 0.55).abs() < 1e-6);
        assert_eq!(fold(&[0.5], 1), vec![0.5]); // already a bubble
    }
}
