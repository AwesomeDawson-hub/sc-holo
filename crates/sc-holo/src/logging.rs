//! Log to `sc-holo.log` (current directory) as well as stdout.
//!
//! Loading `bridge_inproc.dll` breaks the process's standard output/error
//! (observed with Bridge 2.6.3), so console output alone is not reliable.

use std::io::Write;
use std::sync::{Mutex, OnceLock};

static FILE: OnceLock<Option<Mutex<std::fs::File>>> = OnceLock::new();

pub fn line(msg: &str) {
    let file = FILE.get_or_init(|| std::fs::File::create("sc-holo.log").ok().map(Mutex::new));
    if let Some(f) = file {
        if let Ok(mut f) = f.lock() {
            let t = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs_f64() % 86400.0)
                .unwrap_or(0.0);
            let _ = writeln!(f, "[{t:9.3}] {msg}");
            let _ = f.flush();
        }
    }
    let _ = writeln!(std::io::stdout(), "{msg}");
}

macro_rules! log {
    ($($t:tt)*) => { $crate::logging::line(&format!($($t)*)) };
}
