//! Freecamp egui desktop interface.
//!
//! Architecture: the GUI thread only renders and handles input. All networking,
//! parsing and downloading happens on background `tokio` tasks; results and
//! progress arrive over channels and are drained each frame. This keeps the UI
//! responsive and gives the user full control (Fetch / Download / Stop).
//!
//! The interface layout (top-left: URL list + Fetch; bottom-left: log; centre:
//! smart release list; top-right: cover preview; bottom-right: tag panel; bottom
//! bar: download path / pattern / Download·Stop / Settings / About) is built out
//! incrementally. This is the foundation render.

use eframe::egui;
use egui::{Color32, RichText};

fn main() -> eframe::Result<()> {
    tracing_subscriber::fmt::init();
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1180.0, 760.0])
            .with_min_inner_size([960.0, 640.0])
            .with_icon(load_icon()),
        ..Default::default()
    };
    eframe::run_native(
        "Freecamp",
        opts,
        Box::new(|_cc| Ok(Box::new(FreecampApp::default()))),
    )
}

/// Load the bundled window icon, if present.
fn load_icon() -> egui::IconData {
    // A 1x1 transparent placeholder until real icons are added under assets/.
    egui::IconData {
        rgba: vec![0, 0, 0, 0],
        width: 1,
        height: 1,
    }
}

/// A URL entry in the top-left list.
#[derive(Debug, Clone, Default)]
struct UrlEntry {
    text: String,
}

/// The top-level application state.
struct FreecampApp {
    urls: Vec<UrlEntry>,
    log: Vec<String>,
    pattern: String,
    download_path: String,
    cover_size: u32,
    dark: bool,
    last_fetch: Option<String>,
}

impl Default for FreecampApp {
    fn default() -> Self {
        Self {
            urls: Vec::new(),
            log: vec!["Freecamp foundation — interface under construction.".to_string()],
            pattern: "%artist%/%album%/%tracknumber% - %title%".to_string(),
            download_path: String::new(),
            cover_size: 250,
            dark: true,
            last_fetch: None,
        }
    }
}

impl eframe::App for FreecampApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Apply theme.
        if self.dark {
            ctx.set_visuals(egui::Visuals::dark());
        } else {
            ctx.set_visuals(egui::Visuals::light());
        }

        // Top panel: title + theme toggle.
        egui::TopBottomPanel::top("top").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.heading(RichText::new("Freecamp").size(18.0));
                ui.add_space(ui.available_width() - 120.0);
                ui.checkbox(&mut self.dark, "Dark");
            });
        });

        // Bottom panel: path / pattern / buttons.
        egui::TopBottomPanel::bottom("bottom").show(ctx, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label("Path:");
                ui.add(egui::TextEdit::singleline(&mut self.download_path).desired_width(200.0));
                if ui.button("📁").clicked() {
                    if let Some(p) = rfd::FileDialog::new().pick_folder() {
                        self.download_path = p.display().to_string();
                    }
                }
                ui.label("Pattern:");
                ui.add(egui::TextEdit::singleline(&mut self.pattern).desired_width(240.0));
                ui.add_space(8.0);
                if ui
                    .add(egui::Button::new(RichText::new("⬇ Download").strong()).fill(accent()))
                    .clicked()
                {
                    self.log.push("Download pressed (not yet wired).".into());
                }
                if ui.button("⚙ Settings").clicked() {
                    self.log.push("Settings pressed.".into());
                }
                if ui.button("? About").clicked() {
                    self.log
                        .push(format!("Freecamp {}", freecamp_core::VERSION));
                }
            });
            ui.add_space(2.0);
        });

        // Left column: URL list + Fetch + log.
        egui::SidePanel::left("left")
            .default_width(300.0)
            .show(ctx, |ui| {
                ui.label(RichText::new("Links").strong());
                ui.separator();
                let avail = ui.available_height() - 120.0;
                egui::ScrollArea::vertical()
                    .max_height(avail.max(80.0))
                    .show(ui, |ui| {
                        let mut to_remove = None;
                        for (i, e) in self.urls.iter_mut().enumerate() {
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::TextEdit::singleline(&mut e.text)
                                        .desired_width(ui.available_width() - 24.0),
                                );
                                if ui.small_button("✕").clicked() {
                                    to_remove = Some(i);
                                }
                            });
                        }
                        if let Some(i) = to_remove {
                            self.urls.remove(i);
                        }
                    });
                ui.horizontal(|ui| {
                    if ui.button("➕ Add").clicked() {
                        self.urls.push(UrlEntry::default());
                    }
                    if ui
                        .add(egui::Button::new(RichText::new("Fetch releases").strong()))
                        .clicked()
                    {
                        self.do_fetch();
                    }
                });
                ui.separator();
                ui.label(RichText::new("Log").strong());
                egui::ScrollArea::vertical().show(ui, |ui| {
                    for line in &self.log {
                        ui.label(
                            RichText::new(line)
                                .monospace()
                                .size(11.0)
                                .color(Color32::GRAY),
                        );
                    }
                });
            });

        // Centre: smart release list (placeholder).
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.label(RichText::new("Releases").strong());
            ui.separator();
            if let Some(msg) = &self.last_fetch {
                ui.label(msg);
            } else {
                ui.label("Paste links on the left and press Fetch.");
            }
            ui.add_space(10.0);
            ui.label("Cover previews, per-track indicators and the tag panel land here as the UI is built out.");
        });

        // Right column: cover + tags (placeholder).
        egui::SidePanel::right("right")
            .default_width(self.cover_size as f32 + 40.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Cover:");
                    egui::ComboBox::from_id_salt("cover_size")
                        .selected_text(format!("{} px", self.cover_size))
                        .show_ui(ui, |ui| {
                            for s in [200u32, 250, 300] {
                                ui.selectable_value(&mut self.cover_size, s, format!("{s} px"));
                            }
                        });
                });
                ui.add_space(6.0);
                let (rect, _) = ui.allocate_exact_size(
                    egui::vec2(self.cover_size as f32, self.cover_size as f32),
                    egui::Sense::hover(),
                );
                ui.painter()
                    .rect_filled(rect, 4.0, Color32::from_rgb(40, 40, 40));
                ui.separator();
                ui.label(RichText::new("Tags").strong());
                for f in [
                    "Artist",
                    "Album Artist",
                    "Album",
                    "Title",
                    "Track",
                    "Year",
                    "Genre",
                    "Comment",
                ] {
                    ui.label(format!("{f}: —"));
                }
            });
    }
}

fn accent() -> Color32 {
    Color32::from_rgb(46, 160, 90)
}

impl FreecampApp {
    /// Placeholder fetch: records the action in the log.
    fn do_fetch(&mut self) {
        let n = self
            .urls
            .iter()
            .filter(|u| !u.text.trim().is_empty())
            .count();
        self.last_fetch = Some(format!("Fetched {n} link(s) (stub)."));
        self.log.push(format!("Fetch: {n} link(s)."));
    }
}
