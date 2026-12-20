//! The help window (F1 or the Help button): getting started, then every key
//! grouped by what it's for. Keep it in step with `State::key` in main.rs.

type Row = (&'static str, &'static str);

const VIEW: &[Row] = &[
    ("F11", "Monitor mode: the ship fills the screen, for a normal monitor (no 3D depth). F11 or Esc to go back."),
    ("Left-drag", "Rotate the ship"),
    ("Wheel  or  - =", "Ship size"),
    ("Space", "Slow spin on/off"),
    ("M", "Mirror the ship left/right"),
];

const SHIELDS: &[Row] = &[
    ("H", "Shield closeness for this ship: 0 / 25 / 50 / 80 / 90 / 100 % (100 = hugging the hull, the default)"),
    ("B", "Shield brightness: 100 / 60 / 30 / 150 %"),
    ("L", "Nose tilt and shake from your flying (in game) on/off"),
];

const GO: &[Row] = &[
    ("[  ]", "Sink the ship into the Go / pop it out"),
    (";  '", "Less / more 3D depth"),
    ("1 - 5", "Hologram resolution 100 / 85 / 75 / 60 / 50 % (lower is lighter on the PC)"),
    ("S", "Save the hologram image to out/quilt.png"),
    ("W", "Save this window to out/window.png"),
    ("K", "Re-send rate to the Go (advanced; leave it unless the Go flickers)"),
];

const TEST: &[Row] = &[
    ("Arrows", "Hit a shield face: Up front, Down back, Left, Right"),
    (",  .", "Hull health -/+ 10 %"),
    ("F", "Shield layout: 4 faces, 2, 1, none"),
    ("R", "Restore shields and hull"),
    ("P", "Shield generators off/on"),
    ("O", "Whole ship power off/on"),
    ("A", "Shield warning light"),
    ("G", "Shields recharge by themselves on/off"),
];

fn rows(ui: &mut egui::Ui, id: &str, rows: &[Row]) {
    egui::Grid::new(id).num_columns(2).min_col_width(120.0).spacing([14.0, 5.0]).striped(true).show(ui, |ui| {
        for (key, what) in rows {
            ui.label(egui::RichText::new(*key).monospace().strong().color(egui::Color32::from_rgb(120, 200, 255)));
            ui.add(egui::Label::new(*what).wrap());
            ui.end_row();
        }
    });
}

/// Draws the help window while `open`; its close button clears it.
pub fn window(ctx: &egui::Context, open: &mut bool, live: bool) {
    egui::Window::new("Help: keys and settings")
        .open(open)
        .collapsible(false)
        .resizable(true)
        .default_width(470.0)
        .default_height(520.0)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                ui.heading("Getting started");
                ui.label(
                    "Turn on Game Telemetry in Star Citizen (Options > Comms, FOIP, VR & Head Tracking) \
                     and give sc-holo its passphrase. Sit in a ship and sc-holo shows it, with live \
                     shields and hull. To look at any other ship, pick it from the list on the left.",
                );
                ui.label(
                    egui::RichText::new(
                        "The keys work when the sc-holo window is in front (click the ship view first if \
                         you were typing in the search box).",
                    )
                    .small()
                    .weak(),
                );
                ui.add_space(8.0);
                ui.heading("View");
                rows(ui, "help-view", VIEW);
                ui.add_space(8.0);
                ui.heading("Shields");
                rows(ui, "help-shields", SHIELDS);
                ui.add_space(8.0);
                ui.heading("Looking Glass Go");
                rows(ui, "help-go", GO);
                ui.add_space(8.0);
                ui.heading("Test controls");
                ui.label(
                    egui::RichText::new(if live {
                        "Off while the game is connected: the game's own values are shown."
                    } else {
                        "For trying things out when the game isn't connected."
                    })
                    .small()
                    .weak(),
                );
                rows(ui, "help-test", TEST);
                ui.add_space(8.0);
                ui.heading("Other");
                rows(ui, "help-other", &[("F1", "Show or hide this help"), ("Esc", "Leave monitor mode or close this help; otherwise quit")]);
            });
        });
}
