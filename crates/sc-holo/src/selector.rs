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
pub fn panel(ui: &mut egui::Ui, sel: &mut Selector, cat: &Catalog, live: Option<&LiveInfo>) -> (Option<Action>, egui::Rect) {
    let mut action = None;
    egui::Panel::left("ships").exact_size(PANEL_WIDTH).resizable(false).show(ui, |ui| {
        ui.add_space(6.0);
        ui.heading("Ships");
        ui.label(egui::RichText::new(format!("On the Go: {}", sel.current)).strong());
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
        egui::RichText::new("Drag: rotate · Wheel: size · [ ] pop-out · ; ' depth")
            .small()
            .weak(),
    );
    (action, ui.available_rect_before_wrap())
}
