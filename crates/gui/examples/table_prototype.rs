//! TableBuilder prototype (GUI foundation modernization, task §8 step 7).
//!
//! Renders a synthetic Freecamp-like catalogue (group headers, album
//! rows, track rows) with `egui_extras::TableBuilder` over the same
//! column set as the production table. Run with
//! `cargo run --example table_prototype`.
//!
//! Known gaps vs the production renderer (documented in the audit doc):
//! group rows have no column-span API (label sits in the first cell),
//! double-click autosize is not built in, and persisted widths must be
//! read back through `Table::widths()` after each frame.

use egui::RichText;
use egui_extras::{Column, TableBuilder};

#[derive(Clone)]
struct Row {
    first: String,
    year: String,
    artist: String,
    album: String,
    title: String,
    time: String,
    audio: String,
    format: String,
}

fn synthetic_rows() -> Vec<Row> {
    let mut rows = Vec::new();
    for g in 0..20 {
        rows.push(Row {
            first: format!("group{g}.example.com"),
            year: String::new(),
            artist: String::new(),
            album: String::new(),
            title: String::new(),
            time: String::new(),
            audio: String::new(),
            format: String::new(),
        });
        for a in 0..10 {
            rows.push(Row {
                first: String::new(),
                year: "2024".into(),
                artist: format!("Artist {a}"),
                album: format!("Album {a}"),
                title: String::new(),
                time: "42:10".into(),
                audio: "44.1/16".into(),
                format: "FLAC".into(),
            });
            for t in 0..5 {
                rows.push(Row {
                    first: String::new(),
                    year: String::new(),
                    artist: String::new(),
                    album: String::new(),
                    title: format!("Track {t}"),
                    time: "3:45".into(),
                    audio: "44.1/16".into(),
                    format: "FLAC".into(),
                });
            }
        }
    }
    rows
}

struct App {
    rows: Vec<Row>,
    selected: bool,
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        ui.horizontal(|ui| {
            ui.label(format!("rows: {}", self.rows.len()));
            ui.label("TableBuilder prototype — not the production renderer");
        });
        let rows = &self.rows;
        TableBuilder::new(ui)
            .id_salt("proto_table")
            .resizable(true)
            .striped(false)
            .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
            .column(Column::exact(28.0).resizable(false))
            .column(Column::initial(58.0))
            .column(Column::initial(180.0))
            .column(Column::initial(320.0))
            .column(Column::initial(220.0))
            .column(Column::initial(54.0))
            .column(Column::initial(76.0))
            .column(Column::initial(84.0))
            .header(26.0, |mut header| {
                for title in [
                    "", "Year", "Artist", "Album", "Title", "Time", "Audio", "Format",
                ] {
                    header.col(|ui| {
                        ui.label(RichText::new(title).strong().size(13.0));
                    });
                }
            })
            .body(|body| {
                body.rows(24.0, rows.len(), |mut row| {
                    let r = &rows[row.index()];
                    row.col(|ui| {
                        ui.label(&r.first);
                    });
                    for text in [
                        &r.year, &r.artist, &r.album, &r.title, &r.time, &r.audio, &r.format,
                    ] {
                        row.col(|ui| {
                            ui.label(if text.is_empty() {
                                "—"
                            } else {
                                text.as_str()
                            });
                        });
                    }
                });
            });
        let _ = self.selected;
    }
}

fn main() -> eframe::Result<()> {
    let viewport = egui::ViewportBuilder::default().with_min_inner_size([1050.0, 640.0]);
    eframe::run_native(
        "Freecamp TableBuilder prototype",
        eframe::NativeOptions {
            viewport,
            ..Default::default()
        },
        Box::new(|_cc| {
            Ok(Box::new(App {
                rows: synthetic_rows(),
                selected: false,
            }))
        }),
    )
}
