//! The Demo: sc-holo plays its scripted 4-minute Perseus fight (scenario.rs)
//! by itself, as if the game were sending it, so it can be tried without Star
//! Citizen. The frames go through the same telemetry code as the real game's.
//! Play, pause and restart from the panel.

use std::sync::{Arc, Mutex};

/// Where the demo is, shared with the playback thread (telemetry.rs).
#[derive(Debug, Default)]
pub struct Clock {
    /// Seconds into the scenario.
    pub pos: f32,
    pub paused: bool,
}

pub struct Demo {
    pub clock: Arc<Mutex<Clock>>,
}

impl Demo {
    /// Starts the demo playing from the beginning; returns it and the telemetry
    /// source that plays it.
    pub fn start() -> (Demo, crate::telemetry::Telemetry) {
        let clock = Arc::new(Mutex::new(Clock::default()));
        let frames = crate::scenario::scenario("RSI Perseus", "RSI_Perseus", 4);
        log!("demo: playing the test scenario ({} frames, {:.0} s)", frames.len(), crate::scenario::SECONDS);
        let source = crate::telemetry::Telemetry::playback(frames, Arc::clone(&clock));
        (Demo { clock }, source)
    }

    pub fn paused(&self) -> bool {
        self.clock.lock().unwrap().paused
    }

    pub fn set_paused(&self, paused: bool) {
        self.clock.lock().unwrap().paused = paused;
        log!("demo: {}", if paused { "paused" } else { "playing" });
    }

    pub fn restart(&self) {
        let mut c = self.clock.lock().unwrap();
        c.pos = 0.0;
        c.paused = false;
        log!("demo: restarted");
    }

    /// Seconds into the scenario.
    pub fn position(&self) -> f32 {
        self.clock.lock().unwrap().pos
    }
}

impl Drop for Demo {
    fn drop(&mut self) {
        log!("demo: stopped");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn play_pause_restart() {
        let (demo, source) = Demo::start();
        std::thread::sleep(Duration::from_millis(400));
        let playing = demo.position();
        assert!(playing > 0.2, "plays on its own: {playing}");
        assert!(source.poll().is_some(), "frames arrive like the game's");
        assert_eq!(source.link(), crate::telemetry::Link::Live);

        demo.set_paused(true);
        let held = demo.position();
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(demo.position(), held, "paused: time stands still");
        assert_eq!(source.link(), crate::telemetry::Link::Live, "and still counts as connected");

        demo.restart();
        std::thread::sleep(Duration::from_millis(100));
        assert!(!demo.paused(), "restart plays");
        assert!(demo.position() < 0.3, "from the start: {}", demo.position());
    }
}
