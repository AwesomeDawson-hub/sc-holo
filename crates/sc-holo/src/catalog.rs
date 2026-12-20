//! RSI ship catalogue and model cache.
//!
//! The list comes from RSI's public GraphQL endpoint (the pledge store's ship
//! search, which links a `.ctm` model per ship) and is cached in
//! `models/catalog.json`. Models download on first use to `models/ships/`.
//! Both live under `models/`, which is gitignored: the models are RSI's, for
//! personal use only, and are never bundled.
//!
//! Network and decoding run on a worker thread; the UI polls [`Catalog::poll`].

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};

use anyhow::{anyhow, Context, Result};
use serde::{Deserialize, Serialize};

const GRAPHQL: &str = "https://robertsspaceindustries.com/graphql";
const SITE: &str = "https://robertsspaceindustries.com";
const MAX_PAGES: u32 = 60;
/// The ship list. Kept minimal on purpose: asking for `manufacturer` in the same
/// query changes RSI's paging order so that some ships repeat and others never
/// appear. This shape returns every ship exactly once.
const LIST_QUERY: &str = r#"query($p:Int){ store(name:"pledge", browse:true){ search(query:{ships:{all:true}, limit:30, page:$p}){ totalCount resources { ... on RSIShip { id title url media { ctm } } } } } }"#;
/// Manufacturers, fetched separately. Its paging is unreliable (see above), so it
/// runs at a few page sizes until every ship has one; leftovers go under "Other".
const MAKER_QUERY: &str = r#"query($p:Int,$l:Int){ store(name:"pledge", browse:true){ search(query:{ships:{all:true}, limit:$l, page:$p}){ resources { ... on RSIShip { id manufacturer { name } size length } } } } }"#;
const MAKER_PAGE_SIZES: [u32; 4] = [30, 25, 15, 10];
const USER_AGENT: &str = "sc-holo (personal Looking Glass ship viewer)";

/// Shield distance ("hug", see shell.rs) by ship size: user-tuned 2026-12-18.
pub const HUG_NORMAL: f32 = 1.0; // user: every ship closest by default (was 0.8, then 0.9)
pub const HUG_LARGE: f32 = 1.0;
pub const HUG_CAPITAL: f32 = 1.0;
const LARGE_FROM_M: f32 = 60.0;
const CAPITAL_FROM_M: f32 = 150.0;

pub const MODELS_DIR: &str = "models";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Ship {
    pub id: String,
    pub title: String,
    pub manufacturer: String,
    /// Ship page path on RSI's site.
    pub url: String,
    /// Absolute model URL; `None` when RSI has no model for it.
    pub ctm: Option<String>,
    /// RSI's size class as listed ("Small", "large", "Capital", ...; casing varies).
    #[serde(default)]
    pub size: Option<String>,
    /// Listed length in metres (RSI's figure; occasionally wrong).
    #[serde(default)]
    pub length_m: Option<f32>,
}

impl Ship {
    /// Cache file for this ship's model. Variants that share a model share the file.
    pub fn model_path(&self) -> Option<PathBuf> {
        let url = self.ctm.as_deref()?;
        // https://media.robertsspaceindustries.com/<id>/source.ctm  or  .../media/<id>/source/NAME.ctm
        let key: String = url
            .trim_start_matches("https://")
            .split('/')
            .filter(|s| !s.is_empty() && *s != "source.ctm" && *s != "source" && *s != "media")
            .skip(1) // host
            .collect::<Vec<_>>()
            .join("_")
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.' { c } else { '_' })
            .collect();
        let key = key.trim_end_matches(".ctm");
        Some(Path::new(MODELS_DIR).join("ships").join(format!("{key}.ctm")))
    }

    /// Shield distance for this ship: big ships get their shield closer to the
    /// hull, so it doesn't look far off on a large hull. RSI's size class or the
    /// listed length, whichever says bigger (both have occasional errors).
    pub fn shield_hug(&self) -> f32 {
        let class = match self.size.as_deref().map(str::to_ascii_lowercase).as_deref() {
            Some("capital") => HUG_CAPITAL,
            Some("large") => HUG_LARGE,
            _ => HUG_NORMAL,
        };
        let by_length = match self.length_m {
            Some(l) if l >= CAPITAL_FROM_M => HUG_CAPITAL,
            Some(l) if l >= LARGE_FROM_M => HUG_LARGE,
            _ => HUG_NORMAL,
        };
        class.max(by_length)
    }

    pub fn label(&self) -> String {
        format!("{} {}", self.manufacturer, self.title)
    }
}

/// Results from the worker.
pub enum Event {
    List(Result<Vec<Ship>>),
    /// A model was downloaded (if needed) and decoded.
    Model { ship: Ship, result: Result<ctm::Mesh> },
}

enum Job {
    FetchList,
    Load(Ship),
}

pub struct Catalog {
    pub ships: Vec<Ship>,
    /// Model files present on disk (paths).
    pub cached: HashSet<PathBuf>,
    pub busy: Option<String>,
    pub error: Option<String>,
    jobs: Sender<Job>,
    events: Receiver<Event>,
}

fn catalog_path() -> PathBuf {
    Path::new(MODELS_DIR).join("catalog.json")
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(120)))
        .user_agent(USER_AGENT)
        .build()
        .into()
}

fn graphql(agent: &ureq::Agent, query: &str, vars: serde_json::Value) -> Result<Vec<serde_json::Value>> {
    let body = serde_json::json!({ "query": query, "variables": vars });
    let resp: serde_json::Value = agent
        .post(GRAPHQL)
        .header("content-type", "application/json")
        .send_json(&body)
        .context("asking RSI for the ship list")?
        .body_mut()
        .read_json()?;
    resp.pointer("/data/store/search/resources")
        .and_then(|v| v.as_array())
        .cloned()
        .ok_or_else(|| anyhow!("unexpected reply from RSI"))
}

fn id_of(it: &serde_json::Value) -> String {
    it.get("id").map(|v| v.to_string().trim_matches('"').to_owned()).unwrap_or_default()
}

fn fetch_list() -> Result<Vec<Ship>> {
    let agent = agent();
    let mut ships: Vec<Ship> = Vec::new();
    let mut seen = HashSet::new();
    for page in 1..=MAX_PAGES {
        let items = graphql(&agent, LIST_QUERY, serde_json::json!({ "p": page }))?;
        if items.is_empty() {
            break;
        }
        for it in &items {
            let id = id_of(it);
            if id.is_empty() || !seen.insert(id.clone()) {
                continue;
            }
            let s = |p: &str| it.pointer(p).and_then(|v| v.as_str()).unwrap_or("").trim().to_owned();
            let ctm = it.pointer("/media/ctm").and_then(|v| v.as_str()).filter(|u| !u.is_empty()).map(|u| {
                if u.starts_with('/') { format!("{SITE}{u}") } else { u.to_owned() }
            });
            ships.push(Ship {
                id,
                title: s("/title"),
                manufacturer: String::new(),
                url: s("/url"),
                ctm,
                size: None,
                length_m: None,
            });
        }
    }
    if ships.is_empty() {
        return Err(anyhow!("RSI returned no ships"));
    }

    // Manufacturer, size class and length per ship id.
    let mut makers: std::collections::HashMap<String, (String, Option<String>, Option<f32>)> =
        std::collections::HashMap::new();
    'sizes: for limit in MAKER_PAGE_SIZES {
        for page in 1..=MAX_PAGES {
            let items = graphql(&agent, MAKER_QUERY, serde_json::json!({ "p": page, "l": limit }))?;
            if items.is_empty() {
                break;
            }
            for it in &items {
                if let Some(m) = it.pointer("/manufacturer/name").and_then(|v| v.as_str()) {
                    let size = it.get("size").and_then(|v| v.as_str()).filter(|v| !v.is_empty()).map(str::to_owned);
                    let length = it.get("length").and_then(|v| v.as_f64()).filter(|l| *l > 0.0).map(|l| l as f32);
                    makers.insert(id_of(it), (m.to_owned(), size, length));
                }
            }
            if ships.iter().all(|s| makers.contains_key(&s.id)) {
                break 'sizes;
            }
        }
    }
    let mut unknown = 0;
    for s in &mut ships {
        match makers.get(&s.id) {
            Some((m, size, length)) => {
                s.manufacturer = m.clone();
                s.size = size.clone();
                s.length_m = *length;
            }
            None => {
                unknown += 1;
                s.manufacturer = "Other".to_owned();
            }
        }
    }
    if unknown > 0 {
        log!("ship list: no manufacturer for {unknown} ships (listed under Other)");
    }

    ships.sort_by(|a, b| a.manufacturer.cmp(&b.manufacturer).then(a.title.cmp(&b.title)));
    std::fs::create_dir_all(MODELS_DIR)?;
    std::fs::write(catalog_path(), serde_json::to_vec_pretty(&ships)?)?;
    Ok(ships)
}

fn load_ship(ship: &Ship) -> Result<ctm::Mesh> {
    let path = ship.model_path().ok_or_else(|| anyhow!("RSI has no 3D model for {}", ship.label()))?;
    if !path.exists() {
        let url = ship.ctm.as_deref().unwrap();
        let mut resp = agent().get(url).call().with_context(|| format!("downloading {url}"))?;
        let bytes = resp.body_mut().with_config().limit(256 * 1024 * 1024).read_to_vec()?;
        if !bytes.starts_with(b"OCTM") {
            return Err(anyhow!("{url} is not an OpenCTM model"));
        }
        std::fs::create_dir_all(path.parent().unwrap())?;
        let tmp = path.with_extension("part");
        std::fs::write(&tmp, &bytes)?;
        std::fs::rename(&tmp, &path)?;
        log!("downloaded {} ({:.1} MB) to {}", ship.label(), bytes.len() as f64 / 1e6, path.display());
    }
    let bytes = std::fs::read(&path)?;
    ctm::decode(&bytes).with_context(|| format!("decoding {}", path.display()))
}

impl Catalog {
    /// Loads the cached list (if any) and starts the worker. With no cached
    /// list, fetches it from RSI.
    pub fn open() -> Catalog {
        let (jobs, job_rx) = channel::<Job>();
        let (ev_tx, events) = channel::<Event>();
        std::thread::Builder::new()
            .name("catalog".into())
            .spawn(move || {
                for job in job_rx {
                    let ev = match job {
                        Job::FetchList => Event::List(fetch_list()),
                        Job::Load(ship) => {
                            let result = load_ship(&ship);
                            Event::Model { ship, result }
                        }
                    };
                    if ev_tx.send(ev).is_err() {
                        break;
                    }
                }
            })
            .expect("spawn catalog thread");

        let ships: Vec<Ship> = std::fs::read(catalog_path())
            .ok()
            .and_then(|b| serde_json::from_slice::<Vec<Ship>>(&b).ok())
            .unwrap_or_default()
            .into_iter()
            .map(|mut s| {
                s.title = s.title.trim().to_owned();
                s
            })
            .collect();
        let mut c = Catalog { ships, cached: HashSet::new(), busy: None, error: None, jobs, events };
        c.rescan();
        // Empty, or saved before sizes were part of the list: fetch it again.
        if c.ships.is_empty() || c.ships.iter().all(|s| s.size.is_none() && s.length_m.is_none()) {
            c.refresh();
        }
        c
    }

    pub fn rescan(&mut self) {
        self.cached = self.ships.iter().filter_map(|s| s.model_path()).filter(|p| p.exists()).collect();
    }

    pub fn is_cached(&self, ship: &Ship) -> bool {
        ship.model_path().is_some_and(|p| self.cached.contains(&p))
    }

    pub fn refresh(&mut self) {
        if self.busy.is_none() {
            self.busy = Some("Fetching the ship list from RSI…".into());
            let _ = self.jobs.send(Job::FetchList);
        }
    }

    pub fn load(&mut self, ship: &Ship) {
        if self.busy.is_some() {
            return;
        }
        self.error = None;
        self.busy = Some(if self.is_cached(ship) {
            format!("Loading {}…", ship.label())
        } else {
            format!("Downloading {}…", ship.label())
        });
        let _ = self.jobs.send(Job::Load(ship.clone()));
    }

    /// Next finished job, if any. List results are applied here; model results are returned.
    pub fn poll(&mut self) -> Option<(Ship, ctm::Mesh)> {
        let ev = self.events.try_recv().ok()?;
        self.busy = None;
        match ev {
            Event::List(Ok(ships)) => {
                log!("ship list: {} ships ({} with models)", ships.len(), ships.iter().filter(|s| s.ctm.is_some()).count());
                self.ships = ships;
                self.rescan();
                None
            }
            Event::List(Err(e)) => {
                log!("ship list failed: {e:#}");
                self.error = Some(format!("{e:#}"));
                None
            }
            Event::Model { ship, result: Ok(mesh) } => {
                self.rescan();
                Some((ship, mesh))
            }
            Event::Model { ship, result: Err(e) } => {
                log!("{}: {e:#}", ship.label());
                self.error = Some(format!("{e:#}"));
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ship(size: Option<&str>, length: Option<f32>) -> Ship {
        Ship {
            id: String::new(),
            title: String::new(),
            manufacturer: String::new(),
            url: String::new(),
            ctm: None,
            size: size.map(str::to_owned),
            length_m: length,
        }
    }

    #[test]
    fn shield_hug_by_size() {
        assert_eq!(ship(Some("Small"), Some(21.0)).shield_hug(), HUG_NORMAL);
        assert_eq!(ship(Some("Medium"), Some(51.0)).shield_hug(), HUG_NORMAL);
        assert_eq!(ship(Some("large"), Some(13.4)).shield_hug(), HUG_LARGE); // Caterpillar's wrong length
        assert_eq!(ship(Some("medium"), Some(83.0)).shield_hug(), HUG_LARGE); // long for its class
        assert_eq!(ship(Some("Capital"), Some(119.0)).shield_hug(), HUG_CAPITAL);
        assert_eq!(ship(None, Some(209.0)).shield_hug(), HUG_CAPITAL);
        assert_eq!(ship(None, None).shield_hug(), HUG_NORMAL);
    }
}
