//! Side and bottom panels: links/log, cover/metadata and the
//! download status bar (GUI foundation modernization §5).

use egui::containers::scroll_area::ScrollBarVisibility;
use egui::{Align, Color32, Key, Layout, Rect, RichText, Sense};

use crate::layout::{fit_aspect, paint_h_splitter, splitter_interaction};
use crate::theme::{
    tokens_for, UiTokens, FONT_BODY, FONT_LOG, FONT_METADATA_LABEL, FONT_MONO, FONT_SECONDARY,
};
use crate::widgets::{text_context_menu, text_context_menu_with_default};
use crate::worker::{Command, LogLevel};
use crate::{
    default_download_dir, format_speed_parts, log_color, metadata_context_menu, pattern_help_ui,
    pattern_tip_should_show, CatalogueView, MetaActions,
};

impl crate::FreecampApp {
    /// Geometry tokens for the active density preset.
    pub(crate) fn tokens(&self) -> UiTokens {
        tokens_for(self.settings.density)
    }

    pub(crate) fn current_speed_bps(&self) -> f64 {
        let (Some(first), Some(last)) = (self.speed_samples.first(), self.speed_samples.last())
        else {
            return 0.0;
        };
        let dt = last.0.duration_since(first.0).as_secs_f64();
        if dt < 0.2 || last.1 <= first.1 {
            return 0.0;
        }
        (last.1 - first.1) as f64 / dt
    }

    /// Bottom-panel status line; `None` in idle (no label at all:
    /// the speed ring already shows the numeric speed, and an
    /// "Idle"/"0 B/s" text next to it is a duplicate).
    fn download_status_text(&self) -> Option<String> {
        if self.downloading || self.dl_files_total > 0 {
            Some(format!(
                "Albums {}/{} · tracks {}/{} · failed {}",
                self.dl_albums_done,
                self.dl_albums_total,
                self.dl_files_done,
                self.dl_files_total,
                self.dl_failed
            ))
        } else {
            None
        }
    }

    pub(crate) fn bottom_panel_ui(&mut self, ui: &mut egui::Ui, accent: Color32, danger: Color32) {
        let default_path = default_download_dir();
        let default_pattern = freecamp_core::config::Settings::default().pattern;
        let mut pattern_rect: Option<Rect> = None;
        let mut pattern_hovered = false;
        let mut pattern_dragged = false;
        egui::Panel::bottom("bottom")
            .frame(
                egui::Frame::default()
                    .fill(ui.visuals().panel_fill)
                    .inner_margin(egui::Margin::symmetric(16, 8)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let total_w = ui.available_width();
                    let left_w = (total_w * 0.44).clamp(300.0, 620.0);
                    ui.vertical(|ui| {
                        ui.set_width(left_w);
                        ui.horizontal(|ui| {
                            // Path: no label — the placeholder identifies the field.
                            let path_response = ui.add(
                                egui::TextEdit::singleline(&mut self.settings_mut().download_path)
                                    .hint_text(default_path.clone())
                                    .desired_width((left_w * 0.45).max(150.0)),
                            );
                            text_context_menu_with_default(
                                ui,
                                &path_response,
                                &mut self.settings_mut().download_path,
                                Some(&default_path),
                            );
                            // Pattern: stretches to the right edge, directly before Browse.
                            let pattern_id = egui::Id::unique("pattern_field");
                            let pattern_response = ui.add(
                                egui::TextEdit::singleline(&mut self.settings_mut().pattern)
                                    .id(pattern_id)
                                    .hint_text(default_pattern.clone())
                                    .desired_width(f32::INFINITY),
                            );
                            text_context_menu_with_default(
                                ui,
                                &pattern_response,
                                &mut self.settings_mut().pattern,
                                Some(&default_pattern),
                            );
                            pattern_rect = Some(pattern_response.rect);
                            pattern_hovered = pattern_response.hovered();
                            pattern_dragged = pattern_response.dragged();
                            // Remember the cursor range so the Information
                            // window can insert a tag at the caret position.
                            // Load the state directly: nesting this inside
                            // `ctx.memory(...)` deadlocks, because `load`
                            // needs the context write lock while `memory`
                            // holds the read lock.
                            self.pattern_cursor_range =
                                egui::widgets::text_edit::TextEditState::load(ui.ctx(), pattern_id)
                                    .and_then(|s| s.cursor.char_range());
                            ui.add_space(8.0);
                            if ui.button("[i]").clicked() {
                                self.pattern_info_open = true;
                            }
                            ui.add_space(8.0);
                            if ui.button("Browse").clicked() {
                                if let Some(p) = rfd::FileDialog::new().pick_folder() {
                                    self.settings_mut().download_path = p.display().to_string();
                                }
                            }
                        });
                    });
                    ui.add_space(12.0);
                    Self::speed_ring_ui(ui, self.display_speed_bps, accent);
                    ui.add_space(10.0);
                    if let Some(status) = self.download_status_text() {
                        ui.vertical(|ui| {
                            ui.add_space(6.0);
                            ui.label(status);
                        });
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button(self.translator.t("button.about")).clicked() {
                            self.show_about = true;
                        }
                        if ui.button(self.translator.t("button.settings")).clicked() {
                            self.show_settings = true;
                        }
                        if self.downloading {
                            let (label, fill) = if self.paused {
                                (self.translator.t("button.resume"), accent)
                            } else {
                                (self.translator.t("button.pause"), danger)
                            };
                            if ui
                                .add(egui::Button::new(RichText::new(label).strong()).fill(fill))
                                .clicked()
                            {
                                if self.paused {
                                    self.worker.send(Command::Resume);
                                    self.paused = false;
                                    self.push_log(LogLevel::Info, "resumed");
                                } else {
                                    self.worker.send(Command::Pause);
                                    self.paused = true;
                                    self.push_log(LogLevel::Warn, "paused");
                                }
                            }
                        } else if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(self.translator.t("button.download")).strong(),
                                )
                                .fill(accent),
                            )
                            .clicked()
                        {
                            match self.view {
                                CatalogueView::FreeList => self.start_download(),
                                CatalogueView::Collection => self.start_collection_download(),
                            }
                        }
                    });
                });
            });
        let ctx = ui.ctx().clone();
        // Pattern help popup (redesign §5.2): stays open while the field
        // is hovered/dragged or the pointer is inside the popup itself
        // (scrolling wheel / scrollbar drag never dismisses it).
        let pointer_pos = ctx.input(|i| i.pointer.hover_pos());
        let pointer_in_tip = self
            .pattern_tip_rect
            .is_some_and(|r| pointer_pos.is_some_and(|p| r.contains(p)));
        if pattern_tip_should_show(pattern_hovered, pattern_dragged, pointer_in_tip) {
            if let Some(rect) = pattern_rect {
                let tip_y = (rect.top() - 458.0).max(8.0);
                let resp = egui::Area::new(egui::Id::unique("pattern_help_area"))
                    .order(egui::Order::Foreground)
                    .fixed_pos(egui::pos2(rect.left(), tip_y))
                    .show(&ctx, |ui| {
                        egui::Frame::popup(ui.style()).show(ui, |ui| {
                            pattern_help_ui(ui);
                        })
                    });
                self.pattern_tip_rect = Some(resp.response.rect);
            }
        } else {
            self.pattern_tip_rect = None;
        }
    }

    /// Circular download-speed indicator: arc fraction is relative to
    /// 8 MiB/s (clamped); the numeric value in the centre is the real,
    /// smoothed speed. Idle shows an explicit zero.
    fn speed_ring_ui(ui: &mut egui::Ui, bps: f64, accent: Color32) {
        let size = 56.0;
        let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), Sense::hover());
        let center = rect.center();
        let r = size / 2.0 - 4.0;
        let painter = ui.painter();
        let track = ui.visuals().weak_text_color().gamma_multiply(0.35);
        painter.circle_stroke(center, r, egui::Stroke::new(5.0_f32, track));
        let frac = if bps > 0.5 {
            (bps / (8.0 * 1024.0 * 1024.0)).clamp(0.03, 1.0)
        } else {
            0.0
        };
        if frac > 0.0 {
            let steps = 48usize;
            let mut pts = Vec::with_capacity(steps + 1);
            for i in 0..=steps {
                let a = -std::f32::consts::PI / 2.0
                    + (std::f32::consts::TAU * frac as f32) * (i as f32 / steps as f32);
                pts.push(center + egui::vec2(a.cos() * r, a.sin() * r));
            }
            painter.add(egui::Shape::line(pts, egui::Stroke::new(5.0_f32, accent)));
        }
        let (value, unit) = format_speed_parts(bps);
        painter.text(
            center + egui::vec2(0.0, -6.0),
            egui::Align2::CENTER_CENTER,
            value,
            egui::FontId::proportional(FONT_BODY),
            ui.visuals().strong_text_color(),
        );
        painter.text(
            center + egui::vec2(0.0, 8.0),
            egui::Align2::CENTER_CENTER,
            unit,
            egui::FontId::proportional(FONT_SECONDARY),
            ui.visuals().weak_text_color(),
        );
    }

    pub(crate) fn left_panel_ui(&mut self, ui: &mut egui::Ui, rect: Rect) {
        let tokens = self.tokens();
        let rect = rect.shrink(tokens.panel_pad);
        let avail_h = rect.height();
        let min_link = 108.0;
        let min_log = 78.0;
        let mut link_h = (avail_h * self.link_ratio).clamp(
            min_link,
            (avail_h - min_log - tokens.splitter).max(min_link),
        );
        let mut split_rect = Rect::from_min_size(
            egui::pos2(rect.left(), rect.top() + link_h),
            egui::vec2(rect.width(), tokens.splitter),
        );
        let split_resp = splitter_interaction(ui, "left_split", split_rect, false);
        if split_resp.double_clicked() {
            self.link_ratio = 0.25;
        } else if split_resp.dragged() {
            if let Some(p) = ui.input(|i| i.pointer.interact_pos()) {
                let new = (p.y - rect.top()).clamp(
                    min_link,
                    (avail_h - min_log - tokens.splitter).max(min_link),
                );
                self.link_ratio = (new / avail_h.max(1.0)).clamp(0.08, 0.92);
            }
        }
        link_h = (avail_h * self.link_ratio).clamp(
            min_link,
            (avail_h - min_log - tokens.splitter).max(min_link),
        );
        split_rect = Rect::from_min_size(
            egui::pos2(rect.left(), rect.top() + link_h),
            egui::vec2(rect.width(), tokens.splitter),
        );
        let input_h = link_h.max(48.0);

        // Link editor: one border, scrollbars inside it. No wrapping —
        // long URLs scroll horizontally instead of wrapping or painting
        // outside the editor. The vertical scrollbar appears only when
        // the text really exceeds the available height, so an empty or
        // single-line field never shows one, and resizing the container
        // cannot make the scrollbar flicker on and off (rows are derived
        // from the actual content height, not from the container height).
        let input_rect =
            Rect::from_min_size(rect.min, egui::vec2(rect.width(), input_h.min(link_h)));
        let inner = input_rect.shrink(2.0);
        ui.painter()
            .rect_filled(input_rect, 6.0, ui.visuals().extreme_bg_color);
        let (line_h, max_line_w) = ui.fonts_mut(|f| {
            let font = egui::FontId::monospace(FONT_MONO);
            let lh = f.row_height(&font);
            let mw = self
                .link_input
                .lines()
                .map(|line| {
                    f.layout_no_wrap(line.to_owned(), font.clone(), Color32::BLACK)
                        .size()
                        .x
                })
                .fold(0.0f32, f32::max);
            (lh, mw)
        });
        let line_h = line_h.max(1.0);
        let content_lines = self.link_input.lines().count().max(1);
        let content_h = content_lines as f32 * line_h;
        // Fill the allocated rect while the text is short (stable
        // geometry, no empty scrollbar); once the text genuinely
        // overflows, match the content height so the ScrollArea scrolls.
        let rows = if content_h + line_h < inner.height() {
            (inner.height() / line_h).floor() as usize
        } else {
            content_lines
        }
        .max(1);
        let content_w = (max_line_w + 16.0).max(inner.width());
        ui.scope_builder(
            egui::UiBuilder::new()
                .id_salt("link_input_area")
                .max_rect(inner),
            |ui| {
                ui.set_clip_rect(inner.intersect(ui.clip_rect()));
                ui.set_min_size(inner.size());
                egui::ScrollArea::both()
                    .id_salt("links_scroll")
                    .max_width(inner.width())
                    .max_height(inner.height())
                    .auto_shrink([false, false])
                    .scroll_bar_visibility(ScrollBarVisibility::VisibleWhenNeeded)
                    .scroll_source(egui::scroll_area::ScrollSource {
                        scroll_bar: true,
                        drag: egui::scroll_area::DragScroll::Never,
                        mouse_wheel: true,
                    })
                    .show(ui, |ui| {
                        let mut layouter =
                            |ui: &egui::Ui, text: &dyn egui::TextBuffer, _wrap: f32| {
                                let job = egui::text::LayoutJob::simple(
                                    text.as_str().to_owned(),
                                    egui::FontId::monospace(FONT_MONO),
                                    ui.visuals().text_color(),
                                    f32::INFINITY,
                                );
                                ui.fonts_mut(|f| f.layout_job(job))
                            };
                        let response = ui.add(
                            egui::TextEdit::multiline(&mut self.link_input)
                                .id_salt("links_input")
                                .desired_rows(rows)
                                .desired_width(content_w)
                                .clip_text(true)
                                .frame(egui::Frame::default())
                                .layouter(&mut layouter)
                                .hint_text("https://artist.bandcamp.com/album/..."),
                        );
                        text_context_menu(ui, &response, &mut self.link_input);

                        // Ellipsis indicator: when the field is not focused and
                        // the text is wider than the available width, show a
                        // trailing ellipsis so the user knows the text continues.
                        // When focused, the full text is editable with horizontal
                        // scroll (clip_text(true) + layout_no_wrap layouter).
                        if !response.has_focus() && !self.link_input.is_empty() {
                            let text_w = ui.fonts_mut(|f| {
                                f.layout_no_wrap(
                                    self.link_input.clone(),
                                    egui::FontId::monospace(FONT_MONO),
                                    Color32::BLACK,
                                )
                                .size()
                                .x
                            });
                            if text_w > inner.width() {
                                ui.label("…");
                                response.on_hover_text(&self.link_input);
                            }
                        }
                    });
            },
        );
        // The single editor border, painted last so it stays crisp
        // above the inset scrollbars.
        ui.painter().rect_stroke(
            input_rect.shrink(0.5),
            6.0,
            egui::Stroke::new(1.0_f32, ui.visuals().widgets.noninteractive.bg_stroke.color),
            egui::StrokeKind::Middle,
        );

        // Log.
        let log_rect = Rect::from_min_max(
            egui::pos2(rect.left(), split_rect.bottom()),
            egui::pos2(rect.right(), rect.bottom()),
        );
        ui.painter()
            .rect_filled(log_rect, 0.0, ui.visuals().extreme_bg_color);
        let inner = log_rect.shrink(4.0);
        let messages = self.log.clone();
        let mut autoscroll = self.log_autoscroll;
        let mut clear_log = false;
        ui.scope_builder(
            egui::UiBuilder::new()
                .id_salt("log_area_scope")
                .max_rect(inner),
            |ui| {
                ui.set_clip_rect(inner.intersect(ui.clip_rect()));
                ui.set_min_size(inner.size());
                ui.spacing_mut().item_spacing.y = 2.0;
                let log_background =
                    ui.interact(inner, egui::Id::unique("log_context_area"), Sense::click());
                log_background.context_menu(|ui| {
                    ui.checkbox(&mut autoscroll, "Auto-scroll");
                    if ui.button("Clear").clicked() {
                        clear_log = true;
                        ui.close();
                    }
                });
                egui::ScrollArea::vertical()
                    .id_salt("log_scroll")
                    .auto_shrink([false, false])
                    .scroll_bar_visibility(ScrollBarVisibility::VisibleWhenNeeded)
                    .scroll_source(egui::scroll_area::ScrollSource {
                        scroll_bar: true,
                        drag: egui::scroll_area::DragScroll::Never,
                        mouse_wheel: true,
                    })
                    .stick_to_bottom(autoscroll)
                    .show(ui, |ui| {
                        for (lvl, msg) in &messages {
                            let color = log_color(*lvl, ui.visuals());
                            let mut job = egui::text::LayoutJob::simple(
                                msg.clone(),
                                egui::FontId::monospace(FONT_LOG),
                                color,
                                f32::INFINITY,
                            );
                            job.wrap.break_anywhere = true;
                            job.justify = false;
                            let response = ui.add(
                                egui::Label::new(job)
                                    .wrap()
                                    .selectable(true)
                                    .sense(Sense::click()),
                            );
                            response.context_menu(|ui| {
                                ui.checkbox(&mut autoscroll, "Auto-scroll");
                                if ui.button("Clear").clicked() {
                                    clear_log = true;
                                    ui.close();
                                }
                            });
                        }
                    });
            },
        );
        self.log_autoscroll = autoscroll;
        if clear_log {
            self.log.clear();
        }
        // Full frame around the log, including its bottom edge.
        ui.painter().rect_stroke(
            log_rect.shrink(0.5),
            6.0,
            egui::Stroke::new(1.0_f32, ui.visuals().widgets.noninteractive.bg_stroke.color),
            egui::StrokeKind::Middle,
        );
        paint_h_splitter(ui, split_rect, split_resp.hovered() || split_resp.dragged());
    }

    pub(crate) fn right_panel_ui(&mut self, ui: &mut egui::Ui) {
        // No decorative outer frame/card: the panel sits directly on
        // the common workspace background with only the standard
        // panel padding inset (acceptance corrections §7).
        let rect = ui
            .max_rect()
            .shrink(self.tokens().panel_pad)
            .intersect(ui.clip_rect());
        ui.scope_builder(
            egui::UiBuilder::new()
                .id_salt("right_panel_content")
                .max_rect(rect),
            |ui| {
                ui.set_clip_rect(rect);
                ui.set_min_size(rect.size());
                self.cover_ui(ui);
                ui.add_space(6.0);
                self.tag_ui(ui);
            },
        );
    }

    fn cover_ui(&mut self, ui: &mut egui::Ui) {
        let max_w = (ui.available_width() - 8.0)
            .max(40.0)
            .min(self.settings.cover_size as f32);
        let max_h = (ui.available_height() * 0.55)
            .max(80.0)
            .min(self.settings.cover_size as f32);
        let target = self
            .cover_color
            .as_ref()
            .map(|c| {
                fit_aspect(
                    c.resolution()[0] as f32,
                    c.resolution()[1] as f32,
                    max_w,
                    max_h,
                )
            })
            .unwrap_or_else(|| egui::vec2(max_w, max_w.min(max_h)));
        if self.cover_image.is_none() {
            if let Some(c) = self.cover_color.clone() {
                self.cover_image = Some(ui.ctx().load_texture(
                    "freecamp_cover",
                    c,
                    egui::TextureOptions::LINEAR,
                ));
            }
        }
        let area_h = target.y.max(40.0);
        let (rect, response) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), area_h), Sense::click());
        let image_rect = Rect::from_center_size(rect.center(), target);
        ui.painter()
            .rect_filled(image_rect, 3.0, ui.visuals().faint_bg_color);
        if self.cover_enabled {
            if let Some(tex) = &self.cover_image {
                ui.painter().image(
                    tex.id(),
                    image_rect,
                    Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
            } else {
                let text = if self.cover_loading {
                    "Loading cover…"
                } else {
                    "No cover"
                };
                ui.painter().text(
                    image_rect.center(),
                    egui::Align2::CENTER_CENTER,
                    text,
                    egui::FontId::proportional(FONT_SECONDARY),
                    ui.visuals().weak_text_color(),
                );
            }
        } else {
            ui.painter().text(
                image_rect.center(),
                egui::Align2::CENTER_CENTER,
                "cover disabled",
                egui::FontId::proportional(FONT_SECONDARY),
                ui.visuals().weak_text_color(),
            );
        }
        response.context_menu(|ui| {
            ui.separator();
            ui.checkbox(&mut self.cover_enabled, "Enable cover");
        });
    }

    fn tag_ui(&mut self, ui: &mut egui::Ui) {
        self.refresh_metadata_values();
        let remaining = ui.available_height();
        let mut meta = MetaActions::default();
        {
            egui::ScrollArea::vertical()
                .id_salt("metadata_scroll")
                .max_height((remaining - 12.0).max(60.0))
                .auto_shrink([false, false])
                .scroll_bar_visibility(ScrollBarVisibility::VisibleWhenNeeded)
                .scroll_source(egui::scroll_area::ScrollSource {
                        scroll_bar: true,
                        drag: egui::scroll_area::DragScroll::Never,
                        mouse_wheel: true,
                    })
                .show(ui, |ui| {
                    egui::Grid::new("metadata_table")
                        .num_columns(2)
                        .striped(true)
                        .spacing([12.0, 4.0])
                        .show(ui, |ui| {
                            for i in 0..self.metadata.len() {
                                let name = self.metadata[i].name.clone();
                                let conflict = self.focused_conflict(&name);
                                let label_response = ui
                                    .allocate_ui_with_layout(
                                        egui::vec2(112.0, 18.0),
                                        Layout::left_to_right(Align::Center),
                                        |ui| {
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(if conflict.is_some() {
                                                        format!("{name} ⚠")
                                                    } else {
                                                        name.clone()
                                                    })
                                                    .size(FONT_METADATA_LABEL)
                                                        .strong()
                                                        .color(ui.visuals().weak_text_color()),
                                                )
                                                .truncate()
                                                .sense(Sense::click()),
                                            )
                                        },
                                    )
                                    .inner;
                                label_response.context_menu(|ui| {
                                    metadata_context_menu(ui, i, &mut meta, conflict.is_some());
                                });
                                if let Some((was, now, yours)) = &conflict {
                                    label_response.on_hover_text(format!(
                                        "Bandcamp value changed:\nwas: {was}\nnow: {now}\nyours: {yours}"
                                    ));
                                }
                                let multiline = self.metadata[i].multiline;
                                if self.editing_metadata == Some(i) {
                                    let id = egui::Id::unique(format!("metadata_edit_{i}"));
                                    let mut buf = std::mem::take(&mut self.edit_buffer);
                                    let edit_width = (ui.available_width() - 4.0).max(80.0);
                                    let response = if multiline {
                                        egui::ScrollArea::vertical()
                                            .id_salt(format!("metadata_edit_scroll_{i}"))
                                            .max_height(84.0)
                                            .show(ui, |ui| {
                                                ui.add(
                                                    egui::TextEdit::multiline(&mut buf)
                                                        .id(id)
                                                        .desired_rows(4)
                                                        .desired_width(edit_width)
                                                        .clip_text(true)
                                                        .frame(egui::Frame::default()),
                                                )
                                            })
                                            .inner
                                    } else {
                                        ui.add(
                                            egui::TextEdit::singleline(&mut buf)
                                                .id(id)
                                                .desired_width(edit_width)
                                                .clip_text(true)
                                                .frame(egui::Frame::default()),
                                        )
                                    };
                                    if self.editing_from_sentinel {
                                        ui.label(
                                            RichText::new(
                                                "Values differ — enter a value to apply to all selected, or leave empty to keep them",
                                            )
                                            .small()
                                            .color(ui.visuals().weak_text_color()),
                                        );
                                    }
                                    if response.ctx.input(|inp| inp.key_pressed(Key::Escape)) {
                                        self.editing_metadata = None;
                                        self.edit_buffer.clear();
                                        self.editing_from_sentinel = false;
                                    } else if response.ctx.input(|inp| {
                                        inp.key_pressed(Key::Enter) && !inp.modifiers.shift
                                    }) || response.lost_focus()
                                    {
                                        self.edit_buffer = buf;
                                        self.commit_metadata_edit(i);
                                    } else {
                                        self.edit_buffer = buf;
                                    }
                                } else {
                                    // metadata_value() already encodes
                                    // equal / differing / empty correctly.
                                    let value = self.metadata[i].value.clone();
                                    let mut job = egui::text::LayoutJob::simple(
                                        value,
                                        egui::FontId::proportional(crate::theme::FONT_BODY),
                                        ui.visuals().text_color(),
                                        f32::INFINITY,
                                    );
                                    job.wrap.break_anywhere = true;
                                    let response = ui.add(
                                        egui::Label::new(job)
                                            .wrap()
                                            .selectable(true)
                                            .sense(Sense::click()),
                                    );
                                    if response.clicked() {
                                        meta.start_edit = Some(i);
                                    }
                                    response.context_menu(|ui| {
                                        metadata_context_menu(ui, i, &mut meta, conflict.is_some());
                                    });
                                }
                                ui.end_row();
                            }
                        });
                });
        }

        if meta.add {
            self.new_field_name.clear();
            self.show_add_field = true;
        }
        if meta.default {
            self.reset_metadata_to_default();
            self.stage_metadata_layout();
        }
        if let Some(i) = meta.remove {
            if i < self.metadata.len() {
                self.metadata.remove(i);
                self.metadata_focus_sig.clear();
                self.editing_metadata = None;
                self.edit_buffer.clear();
                self.stage_metadata_layout();
            }
        }
        if let Some(i) = meta.start_edit {
            if i < self.metadata.len() {
                self.editing_from_sentinel = self.metadata[i].value == "<multiple values>";
                self.editing_metadata = Some(i);
                self.edit_buffer = self.edit_buffer_for(i);
            }
        }
        if let Some(i) = meta.clear_value {
            if i < self.metadata.len() {
                let name = self.metadata[i].name.clone();
                self.clear_metadata_field(&name);
            }
        }
        if let Some(i) = meta.keep_mine {
            if i < self.metadata.len() {
                let name = self.metadata[i].name.clone();
                self.resolve_field_conflict(&name, true);
            }
        }
        if let Some(i) = meta.revert {
            if i < self.metadata.len() {
                let name = self.metadata[i].name.clone();
                self.resolve_field_conflict(&name, false);
            }
        }
    }
}
