//! Matches the ship the game reports (display `name` + internal `class_name`)
//! to an entry in RSI's catalogue, so the right model loads automatically.
//!
//! 1. Saved overrides in `ship-map.toml` win (class name → catalogue page URL).
//!    sc-holo writes one when you pick a ship by hand while seated in it.
//! 2. Otherwise each catalogue ship is scored by word overlap after
//!    normalising: manufacturer names and codes are dropped ("RSI", "CRUS",
//!    "Roberts Space Industries"), "Mk II" / "Mk2" / "MkII" become `mk2`, and a
//!    name with no Mk implies Mk I. The page URL's words count too (the
//!    catalogue calls the Mercury Star Runner just "Mercury", but its URL is
//!    `crusader-mercury-star-runner`).
//! 3. A match must be clearly better than the runner-up; otherwise nothing
//!    switches and the candidates are logged.

use std::collections::HashSet;
use std::path::Path;

use crate::catalog::Ship;

pub const MAP_FILE: &str = "ship-map.toml";

/// Words that only name the manufacturer (full names and the game's class prefixes).
const MAKER_WORDS: &[&str] = &[
    "rsi", "roberts", "space", "industries", "crus", "crusader", "anvl", "anvil", "aerospace", "aegs", "aegis",
    "dynamics", "drak", "drake", "interplanetary", "misc", "orig", "origin", "jumpworks", "cnou", "consolidated",
    "outland", "argo", "astronautics", "espr", "esperia", "banu", "gama", "gatac", "manufacture", "grin", "greycat",
    "industrial", "krig", "kruger", "intergalactic", "tmbl", "tumbril", "mrai", "mirai", "aopoa", "xnaa", "vncl",
    "vanduul", "grey", "greys", "market", "xian",
];

const ROMAN: &[(&str, &str)] = &[("i", "1"), ("ii", "2"), ("iii", "3"), ("iv", "4"), ("v", "5")];

fn roman_or_digit(t: &str) -> Option<&str> {
    if t.len() == 1 && t.chars().all(|c| c.is_ascii_digit()) {
        return Some(t);
    }
    ROMAN.iter().find(|(r, _)| *r == t).map(|(_, d)| *d)
}

/// Lower-case words with Mk variants unified, manufacturer words removed.
pub fn tokens(text: &str) -> Vec<String> {
    let raw: Vec<String> = text
        .to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
        .collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < raw.len() {
        let t = &raw[i];
        if t == "mk" {
            if let Some(n) = raw.get(i + 1).and_then(|n| roman_or_digit(n)) {
                out.push(format!("mk{n}"));
                i += 2;
                continue;
            }
        } else if let Some(rest) = t.strip_prefix("mk") {
            if let Some(n) = roman_or_digit(rest) {
                out.push(format!("mk{n}"));
                i += 1;
                continue;
            }
        }
        if !MAKER_WORDS.contains(&t.as_str()) && t != "w" {
            out.push(t.clone());
        }
        i += 1;
    }
    out
}

fn has_mk(t: &HashSet<String>) -> bool {
    t.iter().any(|w| w.starts_with("mk") && w.len() == 3)
}

/// Score 0..1 of how well `ship` fits the game's `name` / `class_name`.
pub fn score(name: &str, class_name: &str, ship: &Ship) -> f32 {
    let q: HashSet<String> = tokens(name).into_iter().chain(tokens(class_name)).collect();
    let mut t: HashSet<String> = tokens(&ship.title).into_iter().collect();
    let mut bonus = 0.0;
    if has_mk(&q) {
        // The game names the Mk: a title without one is Mk I.
        if !has_mk(&t) {
            t.insert("mk1".into());
        }
    } else {
        // No Mk from the game (older names, e.g. "Constellation Andromeda" before
        // RSI's "Mk IV" rename): ignore Mk words, but prefer Mk I on a tie.
        let title_mk1 = t.contains("mk1") || !has_mk(&t);
        t.retain(|w| !(w.starts_with("mk") && w.len() == 3));
        if title_mk1 {
            bonus = 0.05;
        }
    }
    if t.is_empty() || q.is_empty() {
        return 0.0;
    }
    // Words from the page URL's first segment, e.g. crusader-mercury-star-runner.
    let slug = ship.url.trim_start_matches("/pledge/ships/").split('/').next().unwrap_or("");
    let s: HashSet<String> = tokens(slug).into_iter().collect();

    let title_covered = t.iter().filter(|w| q.contains(*w)).count() as f32 / t.len() as f32;
    let query_explained = q.iter().filter(|w| t.contains(*w) || s.contains(*w)).count() as f32 / q.len() as f32;
    0.6 * title_covered + 0.4 * query_explained + bonus
}

#[derive(Debug, Clone, PartialEq)]
pub enum Match {
    /// From `ship-map.toml`.
    Saved(Ship),
    Auto { ship: Ship, score: f32 },
    /// No confident match; best guesses for the log.
    None { candidates: Vec<(String, f32)> },
}

const MIN_SCORE: f32 = 0.75;
const MIN_LEAD: f32 = 0.04;

/// Finds the catalogue entry for the game's ship. Only ships with a model qualify.
pub fn find(name: &str, class_name: &str, ships: &[Ship], overrides: &[(String, String)]) -> Match {
    if let Some((_, url)) = overrides.iter().find(|(c, _)| c.eq_ignore_ascii_case(class_name)) {
        if let Some(s) = ships.iter().find(|s| &s.url == url && s.ctm.is_some()) {
            return Match::Saved(s.clone());
        }
    }
    let mut scored: Vec<(f32, &Ship)> =
        ships.iter().filter(|s| s.ctm.is_some()).map(|s| (score(name, class_name, s), s)).collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    let candidates = || scored.iter().take(3).map(|(sc, s)| (s.label(), *sc)).collect();
    match scored.as_slice() {
        [(best, ship), rest @ ..] if *best >= MIN_SCORE => {
            let second = rest.first().map_or(0.0, |r| r.0);
            // Entries that share one model are equally right.
            let same_model = rest.first().is_some_and(|r| r.1.ctm == ship.ctm);
            if best - second >= MIN_LEAD || same_model {
                Match::Auto { ship: (*ship).clone(), score: *best }
            } else {
                Match::None { candidates: candidates() }
            }
        }
        _ => Match::None { candidates: candidates() },
    }
}

/// Reads `ship-map.toml`: lines of `CLASS_NAME = "/pledge/ships/..."`.
pub fn load_overrides() -> Vec<(String, String)> {
    let Ok(text) = std::fs::read_to_string(MAP_FILE) else { return Vec::new() };
    text.lines()
        .filter_map(|l| {
            let l = l.trim();
            if l.starts_with('#') {
                return None;
            }
            let (k, v) = l.split_once('=')?;
            Some((k.trim().trim_matches('"').to_owned(), v.trim().trim_matches('"').to_owned()))
        })
        .filter(|(k, v)| !k.is_empty() && !v.is_empty())
        .collect()
}

/// Saves (or replaces) the override for `class_name`.
pub fn save_override(class_name: &str, ship: &Ship) -> std::io::Result<()> {
    let mut map = load_overrides();
    map.retain(|(c, _)| !c.eq_ignore_ascii_case(class_name));
    map.push((class_name.to_owned(), ship.url.clone()));
    map.sort();
    let mut out = String::from(
        "# Game ship class name -> RSI catalogue page, for ships the automatic match gets wrong.\n\
         # sc-holo adds a line when you pick a ship by hand while seated in it.\n",
    );
    for (c, u) in &map {
        out.push_str(&format!("{c} = \"{u}\"\n"));
    }
    let tmp = Path::new(MAP_FILE).with_extension("toml.part");
    std::fs::write(&tmp, out)?;
    std::fs::rename(tmp, MAP_FILE)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ship(maker: &str, title: &str, url: &str, ctm: &str) -> Ship {
        Ship {
            id: url.into(),
            title: title.into(),
            manufacturer: maker.into(),
            url: url.into(),
            ctm: Some(ctm.into()),
            size: None,
            length_m: None,
        }
    }

    fn catalogue() -> Vec<Ship> {
        vec![
            ship("Crusader Industries", "Mercury", "/pledge/ships/crusader-mercury-star-runner/Mercury", "m1"),
            ship("Crusader Industries", "Spirit C1", "/pledge/ships/crusader-spirit/Spirit-C1", "m2"),
            ship("Roberts Space Industries", "Aurora Mk I MR", "/pledge/ships/rsi-aurora/Aurora-Mk-I-MR", "a1"),
            ship("Roberts Space Industries", "Aurora Mk I LN", "/pledge/ships/rsi-aurora/Aurora-Mk-I-LN", "a1"),
            ship("Roberts Space Industries", "Aurora Mk II", "/pledge/ships/aurora-mk-ii/Aurora-Mk-II", "a2"),
            ship("Anvil Aerospace", "F7C Hornet Mk I", "/pledge/ships/anvil-hornet/F7C-Hornet-Mk-I", "h1"),
            ship("Anvil Aerospace", "F7C Hornet Mk II", "/pledge/ships/anvil-hornet-mkii/F7C-Hornet-Mk-II", "h2"),
            ship("Anvil Aerospace", "F7C-M Super Hornet Mk II", "/pledge/ships/anvil-hornet-mkii/F7C-M-Super-Hornet-Mk-II", "h3"),
            ship("Drake Interplanetary", "Cutlass Black", "/pledge/ships/drake-cutlass/Cutlass-Black", "c1"),
            ship("Drake Interplanetary", "Cutlass Blue", "/pledge/ships/drake-cutlass/Cutlass-Blue", "c2"),
            ship("Origin Jumpworks", "300i", "/pledge/ships/origin-300/300i", "o1"),
            ship("Origin Jumpworks", "325a", "/pledge/ships/origin-300/325a", "o2"),
            ship("MISC", "Hull C", "/pledge/ships/hull/Hull-C", "hc"),
        ]
    }

    fn title_of(m: Match) -> String {
        match m {
            Match::Saved(s) | Match::Auto { ship: s, .. } => s.title.trim().to_owned(),
            Match::None { candidates } => format!("NONE {candidates:?}"),
        }
    }

    #[test]
    fn tokens_normalise() {
        assert_eq!(tokens("RSI Aurora Mk I MR"), ["aurora", "mk1", "mr"]);
        assert_eq!(tokens("ANVL_Hornet_F7C_Mk2"), ["hornet", "f7c", "mk2"]);
        assert_eq!(tokens("Anvil F7C Hornet MkII"), ["f7c", "hornet", "mk2"]);
        assert_eq!(tokens("Carrack w/C8X"), ["carrack", "c8x"]);
    }

    #[test]
    fn matches_known_ships() {
        let c = catalogue();
        let cases = [
            ("Crusader Mercury Star Runner", "CRUS_Star_Runner", "Mercury"),
            ("RSI Aurora Mk I MR", "RSI_Aurora_MR", "Aurora Mk I MR"),
            ("RSI Aurora Mk II", "RSI_Aurora_Mk2", "Aurora Mk II"),
            ("Anvil F7C Hornet Mk II", "ANVL_Hornet_F7C_Mk2", "F7C Hornet Mk II"),
            ("Anvil F7C Hornet", "ANVL_Hornet_F7C", "F7C Hornet Mk I"),
            ("Anvil F7C-M Super Hornet Mk II", "ANVL_Hornet_F7CM_Mk2", "F7C-M Super Hornet Mk II"),
            ("Drake Cutlass Black", "DRAK_Cutlass_Black", "Cutlass Black"),
            ("Origin 300i", "ORIG_300i", "300i"),
            ("MISC Hull C", "MISC_Hull_C", "Hull C"),
        ];
        for (name, class, want) in cases {
            assert_eq!(title_of(find(name, class, &c, &[])), want, "{name} / {class}");
        }
    }

    /// Against the real catalogue, when it has been fetched (models/catalog.json).
    #[test]
    fn real_catalogue() {
        let Ok(bytes) = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../models/catalog.json")) else {
            eprintln!("no models/catalog.json; skipped");
            return;
        };
        let c: Vec<Ship> = serde_json::from_slice(&bytes).unwrap();
        let cases = [
            ("Crusader Mercury Star Runner", "CRUS_Star_Runner", "Mercury"),
            ("RSI Aurora Mk I MR", "RSI_Aurora_MR", "Aurora Mk I MR"),
            ("RSI Aurora Mk I LN", "RSI_Aurora_LN", "Aurora Mk I LN"),
            ("Anvil F7C Hornet Mk II", "ANVL_Hornet_F7C_Mk2", "F7C Hornet Mk II"),
            ("Anvil F7C Hornet Mk I", "ANVL_Hornet_F7C", "F7C Hornet Mk I"),
            ("Drake Cutlass Black", "DRAK_Cutlass_Black", "Cutlass Black"),
            ("Origin 300i", "ORIG_300i", "300i"),
            ("MISC Hull C", "MISC_Hull_C", "Hull C"),
            ("RSI Constellation Andromeda", "RSI_Constellation_Andromeda", "Constellation Mk IV Andromeda"),
            ("Anvil Carrack", "ANVL_Carrack", "Carrack"),
            ("Consolidated Outland Mustang Alpha", "CNOU_Mustang_Alpha", "Mustang Alpha"),
            ("Aegis Avenger Titan", "AEGS_Avenger_Titan", "Avenger Titan"),
            ("Anvil C8X Pisces Expedition", "ANVL_C8X_Pisces_Expedition", "C8X Pisces Expedition"),
        ];
        let mut bad = Vec::new();
        for (name, class, want) in cases {
            let got = title_of(find(name, class, &c, &[]));
            if got != want {
                bad.push(format!("{name} / {class}: got {got}, want {want}"));
            }
        }
        assert!(bad.is_empty(), "{bad:#?}");
    }

    #[test]
    fn unknown_ship_is_not_forced() {
        let c = catalogue();
        assert!(matches!(find("Drake Caterpillar", "DRAK_Caterpillar", &c, &[]), Match::None { .. }));
    }

    #[test]
    fn override_wins() {
        let c = catalogue();
        let o = vec![("DRAK_Cutlass_Black".to_owned(), "/pledge/ships/drake-cutlass/Cutlass-Blue".to_owned())];
        assert_eq!(title_of(find("Drake Cutlass Black", "DRAK_Cutlass_Black", &c, &o)), "Cutlass Blue");
    }
}
