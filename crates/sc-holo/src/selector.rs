//! Ship selector: a searchable list of RSI's ships in a panel beside the 3D
//! preview. Picking a ship downloads its model on first use and shows it.

use crate::catalog::{Catalog, Ship};

pub struct Selector {
    pub search: String,
    /// Label of the model on screen.
    pub current: String,
}

pub enum Action {
    Load(Ship),
    Refresh,
    /// Save the model on screen as the one for the live game ship.
    Remember,
    /// Go back to matching the live game ship automatically.
    Auto,
    /// Show the help window.
    Help,
    /// Switch to monitor mode (the ship fills the screen).
    Monitor,
    /// The Demo: start (from the beginning), pause, play on, restart, stop.
    DemoStart,
    DemoPause,
    DemoPlay,
    DemoRestart,
    DemoStop,
    /// Save the passphrase typed into the box and connect with it.
    SavePassphrase,
}

/// The game connection, for the panel's top section.
#[derive(Default)]
pub struct Conn {
    /// What the connection is doing, in plain words, and its colour.
    pub status: String,
    pub color: [u8; 3],
    pub demo_running: bool,
    pub demo_paused: bool,
    /// Seconds into the demo, and its length.
    pub demo_pos: f32,
    pub demo_len: f32,
    /// A Looking Glass display was found (else the ship is shown on this screen only).
    pub go_found: bool,
    /// No passphrase yet, or the game refused it: show the box.
    pub needs_passphrase: bool,
    /// The box is open because "Change passphrase" was clicked.
    pub editing: bool,
    /// What's typed in the box (kept across frames; cleared once saved).
    pub input: String,
    pub error: Option<String>,
}

fn connection(ui: &mut egui::Ui, conn: &mut Conn, action: &mut Option<Action>) {
    ui.horizontal(|ui| {
        let [r, g, b] = conn.color;
        let color = egui::Color32::from_rgb(r, g, b);
        // A drawn dot: the font has no circle glyph.
        let (rect, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
        ui.painter().circle_filled(rect.center(), 4.5, color);
        ui.label(egui::RichText::new(&conn.status).color(color));
    });
    ui.horizontal(|ui| {
        if conn.demo_running {
            if conn.demo_paused {
                if ui.button("Play").on_hover_text("Carry on from here").clicked() {
                    *action = Some(Action::DemoPlay);
                }
            } else if ui.button("Pause").on_hover_text("Hold the demo where it is").clicked() {
                *action = Some(Action::DemoPause);
            }
            if ui.button("Restart").on_hover_text("Back to the start of the fight").clicked() {
                *action = Some(Action::DemoRestart);
            }
            if ui.button("Stop").on_hover_text("End the demo and wait for Star Citizen again").clicked() {
                *action = Some(Action::DemoStop);
            }
            let mmss = |s: f32| format!("{}:{:02}", s as u32 / 60, s as u32 % 60);
            ui.label(egui::RichText::new(format!("{} / {}", mmss(conn.demo_pos), mmss(conn.demo_len))).monospace().weak());
        } else if ui
            .button("Play demo")
            .on_hover_text("A 4-minute test fight in a Perseus, to see everything working without the game")
            .clicked()
        {
            *action = Some(Action::DemoStart);
        }
        if !conn.needs_passphrase && !conn.editing && !conn.demo_running && ui.small_button("Change passphrase").clicked() {
            conn.editing = true;
        }
    });
    if (conn.needs_passphrase || conn.editing) && !conn.demo_running {
        ui.label(
            egui::RichText::new(
                "In Star Citizen: Options > Comms, FOIP, VR & Head Tracking. Set Game Telemetry to Yes, \
                 then copy the Game Telemetry Passphrase and paste it here.",
            )
            .small(),
        );
        ui.horizontal(|ui| {
            let edit = ui.add(
                egui::TextEdit::singleline(&mut conn.input)
                    .password(true)
                    .hint_text("Paste the passphrase")
                    .desired_width(170.0),
            );
            let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if ui.button("Connect").clicked() || enter {
                *action = Some(Action::SavePassphrase);
            }
            if conn.editing && ui.small_button("Cancel").clicked() {
                conn.editing = false;
                conn.input.clear();
                conn.error = None;
            }
        });
        ui.label(egui::RichText::new("Saved on this PC only, in sc-holo.local.toml. Never shared.").small().weak());
    }
    if let Some(e) = &conn.error {
        ui.colored_label(egui::Color32::from_rgb(255, 110, 90), e);
    }
}

/// The ship the game reports, and how its model was chosen.
pub struct LiveInfo {
    pub name: String,
    pub note: String,
    /// A model was picked by hand while in this ship (automatic matching paused).
    pub manual: bool,
    /// Offer "Remember": the model on screen isn't yet the saved one for this ship.
    pub can_remember: bool,
    /// Live shield faces: (label, strength 0..1, colour sc-holo draws it in).
    pub shields: Vec<(&'static str, f32, [u8; 3])>,
    /// Shield generators running.
    pub shields_powered: bool,
    /// Hull health 0..1 and the colour the hologram tints the hull.
    pub hull: Option<(f32, [u8; 3])>,
}

const PANEL_WIDTH: f32 = 300.0;

/// Draws the panel. Returns the clicked action and the rect left for the 3D view (points).
pub fn panel(ui: &mut egui::Ui, sel: &mut Selector, cat: &Catalog, live: Option<&LiveInfo>, conn: &mut Conn) -> (Option<Action>, egui::Rect) {
    let mut action = None;
    egui::Panel::left("ships").exact_size(PANEL_WIDTH).resizable(false).show(ui, |ui| {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.heading("Ships");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Help").on_hover_text("Keys and settings (F1)").clicked() {
                    action = Some(Action::Help);
                }
                if ui
                    .button("Monitor mode")
                    .on_hover_text("Fill the screen with the ship, for a normal monitor (F11; F11 or Esc to go back)")
                    .clicked()
                {
                    action = Some(Action::Monitor);
                }
            });
        });
        connection(ui, conn, &mut action);
        ui.separator();
        if conn.go_found {
            ui.label(egui::RichText::new(format!("On the Go: {}", sel.current)).strong());
        } else {
            ui.label(egui::RichText::new(format!("Showing: {}", sel.current)).strong());
            ui.label(
                egui::RichText::new(
                    "No Looking Glass found, so the ship is shown on this screen only. \
                     Monitor mode (F11) fills the screen with it.",
                )
                .small()
                .weak(),
            );
        }
        if let Some(l) = live {
            ui.label(egui::RichText::new(format!("Live game ship: {}", l.name)).color(egui::Color32::from_rgb(120, 200, 255)));
            ui.label(egui::RichText::new(&l.note).small().weak());
            if !l.shields.is_empty() {
                // Exact strength per face, in the colour the hologram uses, for
                // comparing against the game's own shield display.
                ui.horizontal_wrapped(|ui| {
                    for (name, v, c) in &l.shields {
                        ui.label(
                            egui::RichText::new(format!("{name} {:.0}%", v * 100.0))
                                .monospace()
                                .size(16.0)
                                .color(egui::Color32::from_rgb(c[0], c[1], c[2])),
                        );
                    }
                });
                if !l.shields_powered {
                    ui.label(egui::RichText::new("Shield generators off").small().color(egui::Color32::GRAY));
                }
            }
            if let Some((h, c)) = l.hull {
                ui.label(
                    egui::RichText::new(format!("Hull {:.0}%", h * 100.0))
                        .monospace()
                        .size(16.0)
                        .color(egui::Color32::from_rgb(c[0], c[1], c[2])),
                );
            }
            ui.horizontal(|ui| {
                if l.can_remember
                    && ui
                        .small_button("Remember for this ship")
                        .on_hover_text("Always show this model when the game reports this ship (saved in ship-map.toml)")
                        .clicked()
                {
                    action = Some(Action::Remember);
                }
                if l.manual && ui.small_button("Back to automatic").clicked() {
                    action = Some(Action::Auto);
                }
            });
        }
        ui.add_space(4.0);
        ui.add(
            egui::TextEdit::singleline(&mut sel.search)
                .hint_text("Search ships or manufacturers")
                .desired_width(f32::INFINITY),
        );

        let terms: Vec<String> = sel.search.to_lowercase().split_whitespace().map(str::to_owned).collect();
        let shown: Vec<&Ship> = cat
            .ships
            .iter()
            .filter(|s| {
                let hay = s.label().to_lowercase();
                terms.iter().all(|t| hay.contains(t))
            })
            .collect();

        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(format!(
                    "{} of {} ships · {} saved",
                    shown.len(),
                    cat.ships.len(),
                    cat.cached.len()
                ))
                .weak(),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add_enabled(cat.busy.is_none(), egui::Button::new("Refresh list").small()).clicked() {
                    action = Some(Action::Refresh);
                }
            });
        });
        if let Some(b) = &cat.busy {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(b);
            });
        }
        if let Some(e) = &cat.error {
            ui.colored_label(egui::Color32::from_rgb(255, 110, 90), e);
        }
        ui.separator();

        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            let mut last_maker = "";
            for ship in shown {
                if ship.manufacturer != last_maker {
                    last_maker = &ship.manufacturer;
                    ui.add_space(4.0);
                    ui.label(egui::RichText::new(&ship.manufacturer).small().weak());
                }
                let selected = sel.current == ship.label();
                // Downloaded models in full white; not yet downloaded slightly dimmer.
                let text = match (&ship.ctm, cat.is_cached(ship)) {
                    (None, _) => egui::RichText::new(format!("{}  (no model)", ship.title)).weak(),
                    (Some(_), true) => egui::RichText::new(&ship.title).color(egui::Color32::WHITE),
                    (Some(_), false) => egui::RichText::new(&ship.title),
                };
                let enabled = ship.ctm.is_some() && cat.busy.is_none();
                let resp = ui.add_enabled(enabled, egui::Button::selectable(selected, text));
                if resp.clicked() {
                    // Keep keyboard focus off the list so Space etc. stay app shortcuts.
                    resp.surrender_focus();
                    action = Some(Action::Load(ship.clone()));
                }
            }
        });
    });
    ui.label(
        egui::RichText::new("Drag: rotate · Wheel: size · Space: spin · F1: all keys")
            .small()
            .weak(),
    );
    (action, ui.available_rect_before_wrap())
}

/// Monitor mode: a small readout over the full-screen ship (name, live
/// shields and hull) and a way back. Returns true when "Leave" is clicked.
pub fn monitor_overlay(ui: &mut egui::Ui, current: &str, live: Option<&LiveInfo>) -> bool {
    let mut leave = false;
    egui::Area::new(egui::Id::unique("monitor-overlay"))
        .anchor(egui::Align2::LEFT_TOP, [16.0, 14.0])
        .show(ui.ctx(), |ui| {
            egui::Frame::new()
                .fill(egui::Color32::from_black_alpha(150))
                .corner_radius(6.0)
                .inner_margin(10.0)
                .show(ui, |ui| {
                    let name = live.map_or(current, |l| l.name.as_str());
                    ui.label(egui::RichText::new(name).size(20.0).strong().color(egui::Color32::WHITE));
                    if let Some(l) = live {
                        if !l.shields.is_empty() {
                            ui.horizontal_wrapped(|ui| {
                                for (name, v, c) in &l.shields {
                                    ui.label(
                                        egui::RichText::new(format!("{name} {:.0}%", v * 100.0))
                                            .monospace()
                                            .size(18.0)
                                            .color(egui::Color32::from_rgb(c[0], c[1], c[2])),
                                    );
                                }
                            });
                            if !l.shields_powered {
                                ui.label(egui::RichText::new("Shield generators off").color(egui::Color32::GRAY));
                            }
                        }
                        if let Some((h, c)) = l.hull {
                            ui.label(
                                egui::RichText::new(format!("Hull {:.0}%", h * 100.0))
                                    .monospace()
                                    .size(18.0)
                                    .color(egui::Color32::from_rgb(c[0], c[1], c[2])),
                            );
                        }
                    }
                });
        });
    egui::Area::new(egui::Id::unique("monitor-hint"))
        .anchor(egui::Align2::RIGHT_BOTTOM, [-14.0, -12.0])
        .show(ui.ctx(), |ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("F1 help · F11 or Esc to leave").weak());
                if ui.small_button("Leave monitor mode").clicked() {
                    leave = true;
                }
            });
        });
    leave
}
