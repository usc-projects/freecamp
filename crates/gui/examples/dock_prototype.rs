//! Docking prototype (GUI foundation modernization, task §8 step 6).
//!
//! Evaluates `egui_dock` 0.23 against Freecamp's fixed three-area layout:
//! links/log on the left (stacked split), Queue in the centre, metadata
//! on the right. Run with `cargo run --example dock_prototype`.
//!
//! Evaluation notes (see the audit doc decision section): tabs can be
//! dragged/closed/floated by default; restricting that fights the
//! framework (`is_closeable=false`, `allowed_in_windows=false`, no add
//! buttons), and the bottom panel in the real app sits outside this
//! area, so the dock tree would only own the workspace rectangle.

use egui::{Id, WidgetText};
use egui_dock::{DockArea, DockState, NodeIndex, TabViewer};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum ProtoTab {
    Links,
    Log,
    Queue,
    Metadata,
}

struct Viewer {
    links: String,
}

impl TabViewer for Viewer {
    type Tab = ProtoTab;

    fn id(&mut self, tab: &mut ProtoTab) -> Id {
        Id::unique(match tab {
            ProtoTab::Links => "proto-links",
            ProtoTab::Log => "proto-log",
            ProtoTab::Queue => "proto-queue",
            ProtoTab::Metadata => "proto-metadata",
        })
    }

    fn title(&mut self, tab: &mut ProtoTab) -> WidgetText {
        match tab {
            ProtoTab::Links => "Links",
            ProtoTab::Log => "Log",
            ProtoTab::Queue => "Queue",
            ProtoTab::Metadata => "Metadata",
        }
        .into()
    }

    fn ui(&mut self, ui: &mut egui::Ui, tab: &mut ProtoTab) {
        match tab {
            ProtoTab::Links => {
                ui.label("Links pane (prototype)");
                ui.add(
                    egui::TextEdit::multiline(&mut self.links)
                        .hint_text("https://artist.bandcamp.com/album/..."),
                );
            }
            ProtoTab::Log => {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    for i in 0..50 {
                        ui.label(format!("log line {i}"));
                    }
                });
            }
            ProtoTab::Queue => {
                ui.label("Queue/Collection table would live here");
            }
            ProtoTab::Metadata => {
                ui.label("Metadata");
                ui.label("Artist: prototype");
            }
        }
    }

    fn is_closeable(&self, _tab: &ProtoTab) -> bool {
        false
    }

    fn allowed_in_windows(&self, _tab: &mut ProtoTab) -> bool {
        false
    }
}

struct App {
    dock: DockState<ProtoTab>,
    viewer: Viewer,
}

impl App {
    fn new() -> Self {
        let mut dock = DockState::new(vec![ProtoTab::Queue]);
        let surface = dock.main_surface_mut();
        // Left column (25%): Links above Log (25/75 inside the column).
        let [center, left] = surface.split_left(NodeIndex::root(), 0.75, vec![ProtoTab::Links]);
        surface.split_below(left, 0.25, vec![ProtoTab::Log]);
        // Metadata pane on the right (30% of the remaining centre area).
        surface.split_right(center, 0.70, vec![ProtoTab::Metadata]);
        Self {
            dock,
            viewer: Viewer {
                links: String::new(),
            },
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        DockArea::new(&mut self.dock)
            .show_close_buttons(false)
            .show_inside(ui, &mut self.viewer);
    }
}

fn main() -> eframe::Result<()> {
    let viewport = egui::ViewportBuilder::default().with_min_inner_size([1050.0, 640.0]);
    eframe::run_native(
        "Freecamp dock prototype",
        eframe::NativeOptions {
            viewport,
            ..Default::default()
        },
        Box::new(|_cc| Ok(Box::new(App::new()))),
    )
}
