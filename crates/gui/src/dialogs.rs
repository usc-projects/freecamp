//! Dialogs: Settings (with searchable index) and About as separate
//! native top-level windows, confirmations and the add-field prompt
//! as in-window modals, plus the track-info viewer.

use egui::containers::scroll_area::ScrollBarVisibility;
use egui::{Align, Color32, Context, Key, Layout, Rect, RichText};
use freecamp_core::config::RangeSelection;
use freecamp_core::sanitize::sanitize_text;

use crate::layout::fit_aspect;
use crate::theme::theme_is_dark;
use crate::widgets::{color_row, framed_empty_state, freecamp_logo_texture, status_color_row};
use crate::worker::{self, LogLevel};
use crate::{default_metadata, MetadataField, ABOUT_CREDITS, COUNTRIES};

/// Return the factory default value for a setting field, formatted for
/// display next to the parameter name. Values come from `Default::default()`
/// so they always match the real defaults in the configuration.
pub(crate) fn settings_default_value(tab: SettingsTab, field: &str) -> &'static str {
    match tab {
        SettingsTab::Appearance => match field {
            "theme" => "System",
            "cover_size" => "250 px",
            "density" => "Standard",
            "range_selection" => "Invert",
            "palette_background" => "—",
            "palette_surface" => "—",
            "palette_text" => "—",
            "palette_accent" => "—",
            "palette_progress" => "—",
            "palette_progress_alt" => "—",
            "status_yellow" => "#e8c86a",
            "status_red" => "#e07a6a",
            "status_blue" => "#7aa8d8",
            "status_green" => "#86bb7a",
            "status_orange" => "#e8a05c",
            "status_purple" => "#b494c7",
            "status_pink" => "#e8a0b4",
            "status_neutral" => "#9aa0a6",
            "progress_gradient" => "horizontal",
            "progress_preset" => "green",
            _ => "",
        },
        SettingsTab::Downloads => match field {
            "concurrent_files" => "3",
            "connections_per_file" => "4",
            "retries" => "5",
            "retry_cooldown" => "5 s",
            "resume_downloads" => "On",
            "delete_incomplete" => "On",
            "tags_modify" => "On",
            "tags_info_txt" => "On",
            _ => "",
        },
        SettingsTab::Artwork => match field {
            "save_in_folder" => "On",
            "save_in_tags" => "On",
            "save_track_covers" => "On",
            "save_extra_artwork" => "Off",
            "save_profile_image" => "On",
            "save_top_bar_image" => "On",
            "strip_alpha_covers" => "Off",
            "strip_alpha_extra" => "Off",
            "strip_alpha_misc" => "Off",
            "alpha_background" => "#ffffff",
            _ => "",
        },
        SettingsTab::Free => match field {
            "free_format" => "FLAC",
            "free_limit" => "1000",
            "free_country" => "United States",
            "free_postcode" => "00000",
            "mail_providers" => "guerrillamail, mail.tm, 1secmail",
            _ => "",
        },
        SettingsTab::Config => match field {
            "language" => "auto",
            "config_location" => "Portable",
            _ => "",
        },
        SettingsTab::Defaults => "",
    }
}

/// Create a label with an appended `(default: X)` annotation.
/// The default text is shown in a muted secondary style.
pub(crate) fn default_label(
    ui: &mut egui::Ui,
    text: impl AsRef<str>,
    default: &str,
) -> egui::Response {
    let text = text.as_ref();
    if default.is_empty() {
        ui.label(text)
    } else {
        let rich = egui::RichText::new(format!("{text} (default: {default})"))
            .small()
            .color(ui.visuals().weak_text_color());
        ui.label(rich)
    }
}

/// A pending confirmation-dialog request.
pub(crate) struct PendingConfirm {
    pub(crate) slug: String,
    pub(crate) title: String,
    pub(crate) message: String,
    pub(crate) action: ConfirmAction,
}

#[derive(Clone)]
pub(crate) enum ConfirmAction {
    RemoveAlbum { url: String },
    RemoveGroup { domain: String },
    ClearFreeList,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SettingsTab {
    Appearance,
    Downloads,
    Artwork,
    Free,
    Config,
    Defaults,
}

pub(crate) fn settings_tab_label(tab: SettingsTab) -> &'static str {
    match tab {
        SettingsTab::Appearance => "Appearance",
        SettingsTab::Downloads => "Downloads",
        SettingsTab::Artwork => "Artwork",
        SettingsTab::Free => "Free downloads",
        SettingsTab::Config => "Configuration",
        SettingsTab::Defaults => "Defaults",
    }
}

/// One searchable Settings parameter (redesign §7.3). `field` is the
/// stable id used by jump-to-field scrolling in the tab contents.
pub(crate) struct SettingsIndexEntry {
    pub(crate) tab: SettingsTab,
    pub(crate) field: &'static str,
    pub(crate) title: &'static str,
    pub(crate) description: &'static str,
    pub(crate) keywords: &'static str,
}

pub(crate) const SETTINGS_INDEX: &[SettingsIndexEntry] = &[
    SettingsIndexEntry {
        tab: SettingsTab::Appearance,
        field: "theme",
        title: "Theme",
        description: "Interface theme: system, light or dark variants.",
        keywords: "dark light system appearance color тема тёмная светлая",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Appearance,
        field: "cover_size",
        title: "Cover size",
        description: "Artwork thumbnail size in the release list.",
        keywords: "cover thumbnail artwork image cover_size размер обложка",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Appearance,
        field: "density",
        title: "Density",
        description: "Interface density: standard, compact or ultra-compact spacing and row heights.",
        keywords: "density compact spacing плотностью компактная плотность интерфейс",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Appearance,
        field: "range_selection",
        title: "Range selection",
        description: "Shift-click behaviour in the release list: add or invert.",
        keywords: "shift click selection range range_selection invert add выделение",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Appearance,
        field: "palette_background",
        title: "Palette background",
        description: "Custom background colour of the interface.",
        keywords: "palette background colour color фон палитра",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Appearance,
        field: "palette_surface",
        title: "Palette surface",
        description: "Custom surface colour of panels and buttons.",
        keywords: "palette surface colour color панель фон",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Appearance,
        field: "palette_text",
        title: "Palette text",
        description: "Custom text colour of the interface.",
        keywords: "palette text colour color текст",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Appearance,
        field: "palette_accent",
        title: "Palette accent",
        description: "Custom accent colour (selection, links, progress).",
        keywords: "palette accent highlight colour color акцент",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Appearance,
        field: "palette_progress",
        title: "Palette progress",
        description: "Primary progress-bar colour.",
        keywords: "palette progress bar colour color прогресс полоса",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Appearance,
        field: "palette_progress_alt",
        title: "Palette progress alt",
        description: "Secondary progress-bar colour.",
        keywords: "palette progress alt bar colour color прогресс",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Appearance,
        field: "status_yellow",
        title: "Status colour: yellow",
        description: "Colour for link/paid status icons.",
        keywords: "status icon yellow link paid цвет статус",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Appearance,
        field: "status_red",
        title: "Status colour: red",
        description: "Colour for copyright/unavailable status icons.",
        keywords: "status icon red copyright unavailable цвет статус",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Appearance,
        field: "status_blue",
        title: "Status colour: blue",
        description: "Colour for Creative Commons status icons.",
        keywords: "status icon blue creative commons cc цвет статус",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Appearance,
        field: "status_green",
        title: "Status colour: green",
        description: "Colour for available/free status icons.",
        keywords: "status icon green available free colour цвет статус",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Appearance,
        field: "status_orange",
        title: "Status colour: orange",
        description: "Colour for partial status icons.",
        keywords: "status icon orange partial colour цвет статус",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Appearance,
        field: "status_purple",
        title: "Status colour: purple",
        description: "Colour for delegated/packages status icons.",
        keywords: "status icon purple delegated packages colour цвет статус",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Appearance,
        field: "status_pink",
        title: "Status colour: pink",
        description: "Colour for track-artwork status icons.",
        keywords: "status icon pink track artwork colour цвет статус",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Appearance,
        field: "status_neutral",
        title: "Status colour: neutral",
        description: "Colour for neutral/info status icons.",
        keywords: "status icon neutral info colour цвет статус",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Appearance,
        field: "progress_gradient",
        title: "Progress gradient",
        description: "Progress-bar fill style: none, horizontal or vertical.",
        keywords: "progress gradient style fill полоса прогресс градиент",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Appearance,
        field: "progress_preset",
        title: "Progress preset",
        description: "Named progress-bar preset selection.",
        keywords: "progress preset style полоса прогресс",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Downloads,
        field: "download_path",
        title: "Download path",
        description: "Folder where downloads are saved.",
        keywords: "path folder directory save downloads download_path папка путь загрузки",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Downloads,
        field: "pattern",
        title: "Pattern",
        description: "foobar2000 title formatting pattern for output paths.",
        keywords: "pattern format path title formatting шаблон путь",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Downloads,
        field: "concurrent_files",
        title: "Concurrent files",
        description: "How many files download at the same time.",
        keywords: "concurrent parallel files threads max_concurrent_files одновременно файлов",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Downloads,
        field: "connections_per_file",
        title: "Connections per file",
        description: "Parallel connections used for a single file.",
        keywords: "connections segments parallel file max_connections_per_file файл соединений",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Downloads,
        field: "retries",
        title: "Retries",
        description: "Retry count for failed transfers.",
        keywords: "retry attempts fail max_retries повтор попытки",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Downloads,
        field: "retry_cooldown",
        title: "Retry cooldown",
        description: "Delay between retries, in seconds.",
        keywords: "cooldown delay seconds retry retry_cooldown_secs пауза задержка",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Downloads,
        field: "resume_downloads",
        title: "Resume downloads",
        description: "Automatically resume interrupted downloads.",
        keywords: "resume continue interrupted downloads продолжить",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Downloads,
        field: "delete_incomplete",
        title: "Delete incomplete on failure",
        description: "Delete partial files when a download ultimately fails.",
        keywords: "delete incomplete partial failure cleanup delete_incomplete_on_failure удалять незавершённые",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Downloads,
        field: "tags_modify",
        title: "Modify tags",
        description: "Write metadata tags into downloaded audio files.",
        keywords: "tags modify write metadata тег изменить писать",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Downloads,
        field: "tags_info_txt",
        title: "Write info.txt",
        description: "Write the release description file info.txt next to downloads.",
        keywords: "info txt description file write_info_txt описание файл",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Artwork,
        field: "save_in_folder",
        title: "Save cover in folder",
        description: "Write cover art files next to the tracks.",
        keywords: "cover folder artwork save обложка папка",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Artwork,
        field: "save_in_tags",
        title: "Embed cover in tags",
        description: "Embed artwork into audio file tags.",
        keywords: "cover tags embed artwork тег обложка встроить",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Artwork,
        field: "save_track_covers",
        title: "Save per-track covers",
        description: "Save individual artwork for every track.",
        keywords: "track covers artwork per-track обложки треков",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Artwork,
        field: "save_extra_artwork",
        title: "Save extra artwork",
        description: "Download additional album artwork images.",
        keywords: "extra artwork bonus images дополнительное",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Artwork,
        field: "save_profile_image",
        title: "Save profile image",
        description: "Download artist profile pictures.",
        keywords: "profile image avatar picture профиль",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Artwork,
        field: "save_top_bar_image",
        title: "Save top bar image",
        description: "Download artist top-bar artwork.",
        keywords: "top bar banner image баннер",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Artwork,
        field: "strip_alpha_covers",
        title: "Strip alpha: covers",
        description: "Remove transparency from cover images.",
        keywords: "alpha transparent strip png covers прозрачность",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Artwork,
        field: "strip_alpha_extra",
        title: "Strip alpha: extra",
        description: "Remove transparency from extra artwork.",
        keywords: "alpha transparent strip png extra прозрачность",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Artwork,
        field: "strip_alpha_misc",
        title: "Strip alpha: misc",
        description: "Remove transparency from profile/top-bar images.",
        keywords: "alpha transparent strip png misc profile bar прозрачность",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Artwork,
        field: "alpha_background",
        title: "Alpha background",
        description: "Background colour behind transparent PNG artwork.",
        keywords: "alpha background png colour transparent png_alpha_background прозрачность фон",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Free,
        field: "free_format",
        title: "Free format",
        description: "Audio format used for free downloads.",
        keywords: "format flac mp3 free download формат бесплатные",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Free,
        field: "free_limit",
        title: "Free List limit",
        description: "Maximum number of unique releases in the Free List.",
        keywords: "limit maximum releases queue list_limit лимит очередь",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Free,
        field: "free_country",
        title: "Country",
        description: "Store country for free-download availability checks.",
        keywords: "country store region check страна магазин",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Free,
        field: "free_postcode",
        title: "Postcode",
        description: "Postcode used for availability checks.",
        keywords: "postcode zip postal индекс",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Free,
        field: "mail_providers",
        title: "Mail providers",
        description: "Disposable mailbox providers for free downloads.",
        keywords: "mail provider mailbox disposable guerrilla mail.tm 1secmail почта",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Config,
        field: "language",
        title: "Language",
        description: "Interface language tag (en, ru, ...).",
        keywords: "language locale translation язык локализация",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Config,
        field: "bandcamp_login",
        title: "Bandcamp login",
        description:
            "Log in with username/email and password; CAPTCHA and email confirmation are supported.",
        keywords: "bandcamp account login sign in password username email вход аккаунт пароль",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Config,
        field: "bandcamp_identity",
        title: "Identity cookie",
        description: "Manual Bandcamp identity cookie value (alternative to login).",
        keywords: "identity cookie manual session кука вход",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Config,
        field: "config_location",
        title: "Data location",
        description: "Portable (next to the executable) or per-user storage.",
        keywords: "location portable user profile storage данные расположение профиль",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Config,
        field: "remembered_confirmations",
        title: "Remembered confirmations",
        description: "Stored answers to removal confirmations; reset them here.",
        keywords: "confirmations remembered reset forget подтверждение сброс",
    },
    SettingsIndexEntry {
        tab: SettingsTab::Defaults,
        field: "reset_defaults",
        title: "Reset to default",
        description: "Reset all settings to factory defaults.",
        keywords: "reset default factory сброс настройки по умолчанию",
    },
];

/// Settings search (redesign §7.3): case-insensitive, partial matches;
/// every whitespace-separated query token must appear somewhere in the
/// entry text, so word order does not matter.
pub(crate) fn settings_search_matches(query: &str, entry: &SettingsIndexEntry) -> bool {
    let tokens: Vec<String> = query
        .to_lowercase()
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    if tokens.is_empty() {
        return false;
    }
    let hay = format!(
        "{} {} {} {}",
        entry.title,
        entry.description,
        entry.keywords,
        settings_tab_label(entry.tab)
    )
    .to_lowercase();
    tokens.iter().all(|t| hay.contains(t.as_str()))
}

/// Keep a native dialog window in step with its owner: when the
/// owner is minimized the dialog minimizes too, and restoring the
/// owner restores and focuses the dialog. eframe 0.38 child
/// viewports have no OS owner, so this viewport-command sync is the
/// portable approximation (a minimized owner may not run frames,
/// in which case the sync lands on the next frame after restore).
fn sync_dialog_with_owner(ctx: &egui::Context, id: egui::ViewportId, was_minimized: &mut bool) {
    let minimized = ctx.input(|i| i.viewport().minimized) == Some(true);
    if minimized == *was_minimized {
        return;
    }
    *was_minimized = minimized;
    ctx.send_viewport_cmd_to(id, egui::ViewportCommand::Minimized(minimized));
    if !minimized {
        ctx.send_viewport_cmd_to(id, egui::ViewportCommand::Focus);
    }
}

impl crate::FreecampApp {
    /// Track-description viewer (Stage 3E): shows the fetched individual
    /// track description only; never the album description.
    // Deliberately a non-modal Window: reading track info must not
    // block the main UI (Settings/About are native modal dialogs;
    // confirmations are in-window modals).
    pub(crate) fn info_viewer_ui(&mut self, ctx: &Context) {
        let Some((title, text)) = self.viewing_info.clone() else {
            return;
        };
        let mut open = true;
        let mut close_clicked = false;
        egui::Window::new(format!("Track info — {title}"))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_width(420.0)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("track_info_scroll")
                    .max_height(320.0)
                    .show(ui, |ui| {
                        ui.label(&text);
                    });
                if ui.button("Close").clicked() {
                    close_clicked = true;
                }
            });
        if close_clicked {
            open = false;
        }
        if !open {
            self.viewing_info = None;
        }
    }

    pub(crate) fn confirm_ui(&mut self, ctx: &Context) {
        let Some(pending) = &self.pending_confirm else {
            return;
        };
        let mut decision: Option<bool> = None;
        let mut remember = self.confirm_remember;
        let title = pending.title.clone();
        let message = pending.message.clone();
        // Backdrop click is exactly No (including when Remember is
        // checked): the modal backdrop is the close affordance.
        let resp = egui::Modal::new(egui::Id::unique("confirm_dialog")).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.heading(&title);
            ui.add_space(4.0);
            ui.label(&message);
            ui.add_space(6.0);
            ui.checkbox(&mut remember, "Remember my choice for this action");
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.button("Yes").clicked() {
                    decision = Some(true);
                }
                if ui.button("No").clicked() {
                    decision = Some(false);
                }
            });
        });
        self.confirm_remember = remember;
        if resp.backdrop_response.clicked() && decision.is_none() {
            decision = Some(false);
        }
        // Escape means No.
        if decision.is_none() && ctx.input(|i| i.key_pressed(Key::Escape)) {
            decision = Some(false);
        }
        if let Some(yes) = decision {
            self.resolve_confirm(yes, remember);
        }
    }

    pub(crate) fn add_field_window(&mut self, ctx: &Context) {
        if !self.show_add_field {
            return;
        }
        let mut close = false;
        let mut add = false;
        let mut add_error: Option<String> = None;
        let reserved = freecamp_core::config::reserved_slugs();
        let existing: Vec<String> = self
            .metadata
            .iter()
            .filter_map(|f| {
                if f.slug.is_empty() {
                    None
                } else {
                    Some(f.slug.clone())
                }
            })
            .collect();
        egui::Modal::new(egui::Id::unique("add_field_dialog")).show(ctx, |ui| {
            ui.set_width(320.0);
            ui.heading("Add field");
            ui.add_space(4.0);
            ui.label("Display name:");
            let name_resp =
                ui.add(egui::TextEdit::singleline(&mut self.new_field_name).desired_width(260.0));
            ui.add_space(4.0);
            ui.label("Slug (pattern token %slug%):");
            let _slug_resp =
                ui.add(egui::TextEdit::singleline(&mut self.new_field_slug).desired_width(260.0));
            if let Some(e) = &add_error {
                ui.add_space(2.0);
                ui.colored_label(egui::Color32::from_rgb(220, 80, 80), e);
            }
            let submit = name_resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            ui.horizontal(|ui| {
                if ui.button("Add").clicked() || submit {
                    add = true;
                }
                if ui.button("Cancel").clicked() {
                    close = true;
                }
            });
            if ui.input(|i| i.key_pressed(Key::Escape)) {
                close = true;
            }
            if add {
                let name = sanitize_text(self.new_field_name.trim());
                let slug = sanitize_text(self.new_field_slug.trim());
                let slug = if slug.is_empty() {
                    freecamp_core::config::normalize_slug(&name)
                } else {
                    slug
                };
                if name.is_empty() {
                    add_error = Some("Enter a display name.".to_string());
                } else if self
                    .metadata
                    .iter()
                    .any(|f| f.name.eq_ignore_ascii_case(&name))
                {
                    add_error = Some(format!("A field named “{name}” already exists."));
                } else if let Err(e) =
                    freecamp_core::config::validate_slug(&slug, &reserved, &existing)
                {
                    add_error = Some(e);
                } else {
                    self.metadata.push(MetadataField {
                        name,
                        slug,
                        value: String::new(),
                        multiline: false,
                    });
                    self.metadata_focus_sig.clear();
                    self.stage_metadata_layout();
                    close = true;
                }
            }
            if close {
                self.show_add_field = false;
                self.new_field_name.clear();
                self.new_field_slug.clear();
                add_error = None;
            }
        });
        if close && add_error.is_none() {
            self.show_add_field = false;
            self.new_field_name.clear();
            self.new_field_slug.clear();
        }
    }

    /// Scroll the Settings content to a field after a search jump.
    /// `top_left` is the cursor position captured just before the
    /// field's row is rendered.
    fn jump_to(&mut self, ui: &mut egui::Ui, field: &'static str, top_left: egui::Pos2) {
        if self.settings_jump == Some(field) {
            self.settings_jump = None;
            let rect = Rect::from_min_size(top_left, egui::vec2(360.0, 28.0));
            ui.scroll_to_rect(rect, Some(Align::Center));
        }
    }

    /// Search-results pane shown instead of tab contents while the
    /// query is non-empty (redesign §7.3). Each result names its
    /// category; activating one jumps to that tab and field.
    fn settings_search_results_ui(&mut self, ui: &mut egui::Ui) {
        ui.heading("Search results");
        ui.label(
            RichText::new(format!("for \"{}\"", self.settings_search.trim()))
                .weak()
                .size(12.5),
        );
        ui.add_space(4.0);
        let results: Vec<&SettingsIndexEntry> = SETTINGS_INDEX
            .iter()
            .filter(|e| settings_search_matches(&self.settings_search, e))
            .collect();
        if results.is_empty() {
            framed_empty_state(
                ui,
                "No settings match",
                "Try different words, or clear the search to browse by category.",
                self.tokens().panel_pad + 4.0,
            );
            return;
        }
        let mut jump: Option<(&'static str, SettingsTab)> = None;
        for e in results {
            ui.horizontal(|ui| {
                ui.allocate_ui_with_layout(
                    egui::vec2(105.0, 20.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.label(RichText::new(settings_tab_label(e.tab)).weak().size(12.0));
                    },
                );
                if ui.button(e.title).clicked() {
                    jump = Some((e.field, e.tab));
                }
            });
            ui.label(RichText::new(e.description).weak().size(12.5));
            ui.separator();
        }
        if let Some((field, tab)) = jump {
            self.settings_tab = tab;
            self.settings_jump = Some(field);
            self.settings_search.clear();
        }
    }

    pub(crate) fn settings_ui(&mut self, ctx: &egui::Context) {
        if !self.show_settings {
            return;
        }
        let settings_viewport_id = egui::ViewportId::from_hash_of("freecamp_settings");
        crate::modal_window::modal_begin(settings_viewport_id);
        // Immediate-apply model: edits go directly into live settings and
        // are persisted on every change. No draft, no Apply/Cancel round-trip.
        let settings_before = self.settings.clone();
        sync_dialog_with_owner(
            ctx,
            settings_viewport_id,
            &mut self.settings_parent_minimized,
        );
        let this = self;
        let parent = ctx.input(|i| i.viewport().clone());
        let size = crate::layout::dialog_size(parent.monitor_size, egui::vec2(760.0, 560.0), 24.0);
        let pos = crate::layout::dialog_position(parent.outer_rect, size);
        ctx.show_viewport_immediate(
            egui::ViewportId::from_hash_of("freecamp_settings"),
            egui::ViewportBuilder::default()
                .with_title("Settings")
                .with_inner_size([size.x, size.y])
                .with_min_inner_size([620.0, 420.0])
                .with_resizable(true)
                .with_taskbar(false)
                .with_always_on_top()
                .with_position(pos),
            |ui, _class| {
                if ui.ctx().input(|i| i.key_pressed(Key::Escape))
                    || ui.ctx().input(|i| i.viewport().close_requested())
                {
                    this.show_settings = false;
                    crate::modal_window::modal_end(settings_viewport_id);
                    return;
                }
                let this = &mut *this;
                ui.vertical(|ui| {
                    ui.add_space(8.0);
                    // True tabs: active tab fills and merges visually with content area.
                    ui.vertical(|ui| {
                        for (tab, label) in [
                            (SettingsTab::Appearance, "Appearance"),
                            (SettingsTab::Downloads, "Downloads"),
                            (SettingsTab::Artwork, "Artwork"),
                            (SettingsTab::Free, "Free downloads"),
                            (SettingsTab::Config, "Configuration"),
                            (SettingsTab::Defaults, "Defaults"),
                        ] {
                            let active = this.settings_tab == tab;
                            let btn = egui::Button::new(label);
                            let btn = if active {
                                btn.fill(
                                    ui.visuals()
                                        .selection
                                        .bg_fill
                                        .gamma_multiply(0.35),
                                )
                            } else {
                                btn
                            };
                            if ui.add(btn).clicked() {
                                this.settings_tab = tab;
                            }
                        }
                    });
                    ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                        let resp = ui.add(
                            egui::TextEdit::singleline(&mut this.settings_search)
                                .desired_width(150.0)
                                .hint_text("Search settings..."),
                        );
                        resp.on_hover_text(
                            "Filters settings by title, description and keywords. Word order does not matter.",
                        );
                    });
                    ui.separator();
                    egui::ScrollArea::vertical()
                        .id_salt("settings_scroll")
                        .auto_shrink([false, false])
                        .max_height((ui.available_height() - 44.0).max(80.0))
                        .scroll_bar_visibility(ScrollBarVisibility::VisibleWhenNeeded)
                        .show(ui, |ui| {
                            ui.add_space(8.0);
                            if !this.settings_search.trim().is_empty() {
                                this.settings_search_results_ui(ui);
                            } else {
                            match this.settings_tab {
                                SettingsTab::Appearance => {
                                    ui.add_space(8.0);
                                    egui::Grid::new("settings_appearance")
                                        .num_columns(2)
                                        .spacing([20.0, 4.0])
                                        .show(ui, |ui| {
                                            // Theme
                                            this.jump_to(ui, "theme", ui.cursor().min);
                                            let theme_label = default_label(
                                                ui,
                                                this.translator.t("label.theme"),
                                                settings_default_value(SettingsTab::Appearance, "theme"),
                                            );
                                            let mut theme = this.settings.theme;
                                            let theme_combo = egui::ComboBox::from_id_salt("theme")
                                                .selected_text(format!("{theme:?}"))
                                                .show_ui(ui, |ui| {
                                                    use freecamp_core::config::Theme;
                                                    ui.selectable_value(&mut theme, Theme::System, "System");
                                                    ui.selectable_value(&mut theme, Theme::Light, "Light");
                                                    ui.selectable_value(&mut theme, Theme::Dark, "Dark");
                                                    ui.selectable_value(&mut theme, Theme::DarkGray, "Dark gray");
                                                    ui.selectable_value(&mut theme, Theme::LightGray, "Light gray");
                                                    ui.selectable_value(&mut theme, Theme::Neutral, "Neutral");
                                                });
                                            theme_combo.response.labelled_by(theme_label.id);
                                            this.settings.theme = theme;
                                            this.dark = theme_is_dark(theme);
                                            ui.end_row();

                                            // Cover size
                                            this.jump_to(ui, "cover_size", ui.cursor().min);
                                            let cover_label = default_label(
                                                ui,
                                                this.translator.t("label.cover_size"),
                                                settings_default_value(SettingsTab::Appearance, "cover_size"),
                                            );
                                            let mut size = this.settings.cover_size;
                                            let cover_combo = egui::ComboBox::from_id_salt("cover_size")
                                                .selected_text(format!("{size} px"))
                                                .show_ui(ui, |ui| {
                                                    for s in [200u32, 250, 300] {
                                                        ui.selectable_value(&mut size, s, format!("{s} px"));
                                                    }
                                                });
                                            cover_combo.response.labelled_by(cover_label.id);
                                            this.settings.cover_size = size;
                                            ui.end_row();

                                            // Density
                                            ui.add_space(6.0);
                                            this.jump_to(ui, "density", ui.cursor().min);
                                            default_label(
                                                ui,
                                                "Density:",
                                                settings_default_value(SettingsTab::Appearance, "density"),
                                            );
                                            for (value, label) in [
                                                (freecamp_core::config::Density::Standard, "Standard"),
                                                (freecamp_core::config::Density::Compact, "Compact"),
                                                (freecamp_core::config::Density::UltraCompact, "Ultra-compact"),
                                            ] {
                                                ui.selectable_value(&mut this.settings.density, value, label);
                                            }
                                            ui.end_row();

                                            // Range selection
                                            this.jump_to(ui, "range_selection", ui.cursor().min);
                                            default_label(
                                                ui,
                                                "Range selection in release list:",
                                                settings_default_value(SettingsTab::Appearance, "range_selection"),
                                            );
                                            ui.selectable_value(
                                                &mut this.settings.range_selection,
                                                RangeSelection::Add,
                                                "Add",
                                            );
                                            ui.selectable_value(
                                                &mut this.settings.range_selection,
                                                RangeSelection::Invert,
                                                "Invert",
                                            );
                                            ui.end_row();

                                            // Palette colors (color_row needs special handling)
                                            let bg_label = this.translator.t("label.background");
                                            let surface_label = this.translator.t("label.surface");
                                            let text_label = this.translator.t("label.text");
                                            let accent_label = this.translator.t("label.accent");
                                            let progress_label = this.translator.t("label.progress");
                                            let progress_alt_label =
                                                this.translator.t("label.progress_alt");

                                            this.jump_to(ui, "palette_background", ui.cursor().min);
                                            let bg_label_widget = default_label(
                                                ui,
                                                &bg_label,
                                                settings_default_value(SettingsTab::Appearance, "palette_background"),
                                            );
                                            color_row(
                                                ui,
                                                &mut this.settings.palette.background,
                                                Color32::from_rgb(30, 30, 30),
                                            );
                                            bg_label_widget.id; // keep labelled_by
                                            ui.end_row();

                                            this.jump_to(ui, "palette_surface", ui.cursor().min);
                                            let surface_label_widget = default_label(
                                                ui,
                                                &surface_label,
                                                settings_default_value(SettingsTab::Appearance, "palette_surface"),
                                            );
                                            color_row(
                                                ui,
                                                &mut this.settings.palette.surface,
                                                Color32::from_rgb(45, 45, 45),
                                            );
                                            surface_label_widget.id;
                                            ui.end_row();

                                            this.jump_to(ui, "palette_text", ui.cursor().min);
                                            let text_label_widget = default_label(
                                                ui,
                                                &text_label,
                                                settings_default_value(SettingsTab::Appearance, "palette_text"),
                                            );
                                            color_row(
                                                ui,
                                                &mut this.settings.palette.text,
                                                Color32::from_rgb(230, 230, 230),
                                            );
                                            text_label_widget.id;
                                            ui.end_row();

                                            this.jump_to(ui, "palette_accent", ui.cursor().min);
                                            let accent_label_widget = default_label(
                                                ui,
                                                &accent_label,
                                                settings_default_value(SettingsTab::Appearance, "palette_accent"),
                                            );
                                            color_row(
                                                ui,
                                                &mut this.settings.palette.accent,
                                                Color32::from_rgb(46, 160, 90),
                                            );
                                            accent_label_widget.id;
                                            ui.end_row();

                                            this.jump_to(ui, "palette_progress", ui.cursor().min);
                                            let progress_label_widget = default_label(
                                                ui,
                                                &progress_label,
                                                settings_default_value(SettingsTab::Appearance, "palette_progress"),
                                            );
                                            color_row(
                                                ui,
                                                &mut this.settings.palette.progress,
                                                Color32::from_rgb(46, 160, 90),
                                            );
                                            progress_label_widget.id;
                                            ui.end_row();

                                            this.jump_to(ui, "palette_progress_alt", ui.cursor().min);
                                            let progress_alt_label_widget = default_label(
                                                ui,
                                                &progress_alt_label,
                                                settings_default_value(SettingsTab::Appearance, "palette_progress_alt"),
                                            );
                                            color_row(
                                                ui,
                                                &mut this.settings.palette.progress_alt,
                                                Color32::from_rgb(120, 220, 140),
                                            );
                                            progress_alt_label_widget.id;
                                            ui.end_row();

                                            if ui.button("Reset palette").clicked() {
                                                this.settings.palette = Default::default();
                                            }
                                            ui.end_row();

                                            // Status icon colours
                                            let yellow_label = this.translator.t("label.status");
                                            this.jump_to(ui, "status_yellow", ui.cursor().min);
                                            let yellow_widget = default_label(
                                                ui,
                                                &yellow_label,
                                                settings_default_value(SettingsTab::Appearance, "status_yellow"),
                                            );
                                            status_color_row(
                                                ui,
                                                "Yellow (link / paid)",
                                                &mut this.settings.status_colors.yellow,
                                            );
                                            yellow_widget.id;
                                            ui.end_row();

                                            this.jump_to(ui, "status_red", ui.cursor().min);
                                            let red_widget = default_label(
                                                ui,
                                                "Red (copyright / unavailable)",
                                                settings_default_value(SettingsTab::Appearance, "status_red"),
                                            );
                                            status_color_row(
                                                ui,
                                                "Red (copyright / unavailable)",
                                                &mut this.settings.status_colors.red,
                                            );
                                            red_widget.id;
                                            ui.end_row();

                                            this.jump_to(ui, "status_blue", ui.cursor().min);
                                            let blue_widget = default_label(
                                                ui,
                                                "Blue (Creative Commons)",
                                                settings_default_value(SettingsTab::Appearance, "status_blue"),
                                            );
                                            status_color_row(
                                                ui,
                                                "Blue (Creative Commons)",
                                                &mut this.settings.status_colors.blue,
                                            );
                                            blue_widget.id;
                                            ui.end_row();

                                            this.jump_to(ui, "status_green", ui.cursor().min);
                                            let green_widget = default_label(
                                                ui,
                                                "Green (available / free)",
                                                settings_default_value(SettingsTab::Appearance, "status_green"),
                                            );
                                            status_color_row(
                                                ui,
                                                "Green (available / free)",
                                                &mut this.settings.status_colors.green,
                                            );
                                            green_widget.id;
                                            ui.end_row();

                                            this.jump_to(ui, "status_orange", ui.cursor().min);
                                            let orange_widget = default_label(
                                                ui,
                                                "Orange (partial)",
                                                settings_default_value(SettingsTab::Appearance, "status_orange"),
                                            );
                                            status_color_row(
                                                ui,
                                                "Orange (partial)",
                                                &mut this.settings.status_colors.orange,
                                            );
                                            orange_widget.id;
                                            ui.end_row();

                                            this.jump_to(ui, "status_purple", ui.cursor().min);
                                            let purple_widget = default_label(
                                                ui,
                                                "Purple (delegated / packages)",
                                                settings_default_value(SettingsTab::Appearance, "status_purple"),
                                            );
                                            status_color_row(
                                                ui,
                                                "Purple (delegated / packages)",
                                                &mut this.settings.status_colors.purple,
                                            );
                                            purple_widget.id;
                                            ui.end_row();

                                            this.jump_to(ui, "status_pink", ui.cursor().min);
                                            let pink_widget = default_label(
                                                ui,
                                                "Pink (track artwork)",
                                                settings_default_value(SettingsTab::Appearance, "status_pink"),
                                            );
                                            status_color_row(
                                                ui,
                                                "Pink (track artwork)",
                                                &mut this.settings.status_colors.pink,
                                            );
                                            pink_widget.id;
                                            ui.end_row();

                                            this.jump_to(ui, "status_neutral", ui.cursor().min);
                                            let neutral_widget = default_label(
                                                ui,
                                                "Neutral (info)",
                                                settings_default_value(SettingsTab::Appearance, "status_neutral"),
                                            );
                                            status_color_row(
                                                ui,
                                                "Neutral (info)",
                                                &mut this.settings.status_colors.neutral,
                                            );
                                            neutral_widget.id;
                                            ui.end_row();

                                            if ui.button("Reset status colours").clicked() {
                                                this.settings.status_colors = Default::default();
                                            }
                                            ui.end_row();

                                            // Progress gradient
                                            this.jump_to(ui, "progress_gradient", ui.cursor().min);
                                            let gradient_label = default_label(
                                                ui,
                                                this.translator.t("label.gradient"),
                                                settings_default_value(SettingsTab::Appearance, "progress_gradient"),
                                            );
                                            let mut g = this.settings.progress_style.gradient.clone();
                                            let gradient_combo = egui::ComboBox::from_id_salt("gradient")
                                                .selected_text(if g.is_empty() { "none" } else { &g })
                                                .show_ui(ui, |ui| {
                                                    for v in ["none", "horizontal", "vertical"] {
                                                        ui.selectable_value(&mut g, v.to_string(), v);
                                                    }
                                                });
                                            gradient_combo.response.labelled_by(gradient_label.id);
                                            this.settings.progress_style.gradient = g;
                                            ui.end_row();

                                            // Progress preset
                                            this.jump_to(ui, "progress_preset", ui.cursor().min);
                                            let preset_label = default_label(
                                                ui,
                                                this.translator.t("label.preset"),
                                                settings_default_value(SettingsTab::Appearance, "progress_preset"),
                                            );
                                            let preset_resp = ui.add(
                                                egui::TextEdit::singleline(
                                                    &mut this.settings.progress_style.preset,
                                                )
                                                .desired_width(160.0),
                                            );
                                            preset_resp.labelled_by(preset_label.id);
                                            ui.end_row();
                                        });
                                    }
                                    SettingsTab::Downloads => {
                                        egui::Grid::new("settings_downloads")
                                            .num_columns(2)
                                            .spacing([20.0, 4.0])
                                            .show(ui, |ui| {
                                            // Concurrent files
                                            this.jump_to(ui, "concurrent_files", ui.cursor().min);
                                            this.jump_to(ui, "connections_per_file", ui.cursor().min);
                                            let conc_label = default_label(
                                                ui,
                                                "Concurrent files:",
                                                settings_default_value(SettingsTab::Downloads, "concurrent_files"),
                                            );
                                            let conc_resp = ui.add(
                                                egui::DragValue::new(
                                                    &mut this.settings.download.max_concurrent_files,
                                                )
                                                .range(1..=16),
                                            );
                                            conc_resp.labelled_by(conc_label.id);
                                            ui.end_row();

                                            // Connections per file
                                            let conn_label = default_label(
                                                ui,
                                                "Connections/file:",
                                                settings_default_value(SettingsTab::Downloads, "connections_per_file"),
                                            );
                                            let conn_resp = ui.add(
                                                egui::DragValue::new(
                                                    &mut this.settings.download.max_connections_per_file,
                                                )
                                                .range(1..=16),
                                            );
                                            conn_resp.labelled_by(conn_label.id);
                                            ui.end_row();

                                            // Retries
                                            this.jump_to(ui, "retries", ui.cursor().min);
                                            this.jump_to(ui, "retry_cooldown", ui.cursor().min);
                                            this.jump_to(ui, "resume_downloads", ui.cursor().min);
                                            let retries_label = default_label(
                                                ui,
                                                "Retries:",
                                                settings_default_value(SettingsTab::Downloads, "retries"),
                                            );
                                            let retries_resp = ui.add(
                                                egui::DragValue::new(
                                                    &mut this.settings.download.max_retries,
                                                )
                                                .range(0..=20),
                                            );
                                            retries_resp.labelled_by(retries_label.id);
                                            ui.end_row();

                                            // Cooldown
                                            let cooldown_label = default_label(
                                                ui,
                                                "Cooldown (s):",
                                                settings_default_value(SettingsTab::Downloads, "retry_cooldown"),
                                            );
                                            let cooldown_resp = ui.add(
                                                egui::DragValue::new(
                                                    &mut this.settings.download.retry_cooldown_secs,
                                                )
                                                .range(0..=120),
                                            );
                                            cooldown_resp.labelled_by(cooldown_label.id);
                                            ui.end_row();

                                            // Resume
                                            default_label(
                                                ui,
                                                "Resume:",
                                                settings_default_value(SettingsTab::Downloads, "resume_downloads"),
                                            );
                                            ui.checkbox(&mut this.settings.download.resume, "");
                                            ui.end_row();

                                            // Delete incomplete
                                            this.jump_to(ui, "delete_incomplete", ui.cursor().min);
                                            default_label(
                                                ui,
                                                "Delete incomplete on failure:",
                                                settings_default_value(SettingsTab::Downloads, "delete_incomplete"),
                                            );
                                            ui.checkbox(
                                                &mut this.settings.download.delete_incomplete_on_failure,
                                                "",
                                            );
                                            ui.end_row();

                                            // Tags section
                                            ui.add_space(6.0);
                                            ui.label("Tags:");
                                            ui.end_row();

                                            // Modify tags
                                            this.jump_to(ui, "tags_modify", ui.cursor().min);
                                            default_label(
                                                ui,
                                                "Modify tags:",
                                                settings_default_value(SettingsTab::Downloads, "tags_modify"),
                                            );
                                            ui.checkbox(&mut this.settings.tags.modify_tags, "");
                                            ui.end_row();

                                            // Write info.txt
                                            this.jump_to(ui, "tags_info_txt", ui.cursor().min);
                                            default_label(
                                                ui,
                                                "Write info.txt:",
                                                settings_default_value(SettingsTab::Downloads, "tags_info_txt"),
                                            );
                                            ui.checkbox(&mut this.settings.tags.write_info_txt, "");
                                            ui.end_row();
                                        });
                                    }
                                    SettingsTab::Artwork => {
                                        ui.add_space(8.0);
                                        egui::Grid::new("settings_artwork")
                                            .num_columns(2)
                                            .spacing([20.0, 4.0])
                                            .show(ui, |ui| {
                                            // Save cover in folder
                                            this.jump_to(ui, "save_in_folder", ui.cursor().min);
                                            default_label(
                                                ui,
                                                "Save cover in folder:",
                                                settings_default_value(SettingsTab::Artwork, "save_in_folder"),
                                            );
                                            ui.checkbox(&mut this.settings.artwork.save_in_folder, "");
                                            ui.end_row();

                                            // Embed cover in tags
                                            this.jump_to(ui, "save_in_tags", ui.cursor().min);
                                            default_label(
                                                ui,
                                                "Embed cover in tags:",
                                                settings_default_value(SettingsTab::Artwork, "save_in_tags"),
                                            );
                                            ui.checkbox(&mut this.settings.artwork.save_in_tags, "");
                                            ui.end_row();

                                            // Save per-track covers
                                            this.jump_to(ui, "save_track_covers", ui.cursor().min);
                                            default_label(
                                                ui,
                                                "Save per-track covers:",
                                                settings_default_value(SettingsTab::Artwork, "save_track_covers"),
                                            );
                                            ui.checkbox(&mut this.settings.artwork.save_track_covers, "");
                                            ui.end_row();

                                            // Save extra artwork
                                            this.jump_to(ui, "save_extra_artwork", ui.cursor().min);
                                            default_label(
                                                ui,
                                                "Save extra artwork:",
                                                settings_default_value(SettingsTab::Artwork, "save_extra_artwork"),
                                            );
                                            ui.checkbox(&mut this.settings.artwork.save_extra_artwork, "");
                                            ui.end_row();

                                            // Save profile image
                                            this.jump_to(ui, "save_profile_image", ui.cursor().min);
                                            default_label(
                                                ui,
                                                "Save profile image:",
                                                settings_default_value(SettingsTab::Artwork, "save_profile_image"),
                                            );
                                            ui.checkbox(&mut this.settings.artwork.save_profile_image, "");
                                            ui.end_row();

                                            // Save top bar image
                                            this.jump_to(ui, "save_top_bar_image", ui.cursor().min);
                                            default_label(
                                                ui,
                                                "Save top bar image:",
                                                settings_default_value(SettingsTab::Artwork, "save_top_bar_image"),
                                            );
                                            ui.checkbox(&mut this.settings.artwork.save_top_bar_image, "");
                                            ui.end_row();

                                            ui.add_space(6.0);

                                            // Strip alpha covers
                                            this.jump_to(ui, "strip_alpha_covers", ui.cursor().min);
                                            default_label(
                                                ui,
                                                "Strip alpha: covers:",
                                                settings_default_value(SettingsTab::Artwork, "strip_alpha_covers"),
                                            );
                                            ui.checkbox(&mut this.settings.artwork.strip_alpha_covers, "");
                                            ui.end_row();

                                            // Strip alpha extra
                                            this.jump_to(ui, "strip_alpha_extra", ui.cursor().min);
                                            default_label(
                                                ui,
                                                "Strip alpha: extra:",
                                                settings_default_value(SettingsTab::Artwork, "strip_alpha_extra"),
                                            );
                                            ui.checkbox(&mut this.settings.artwork.strip_alpha_extra, "");
                                            ui.end_row();

                                            // Strip alpha misc
                                            this.jump_to(ui, "strip_alpha_misc", ui.cursor().min);
                                            default_label(
                                                ui,
                                                "Strip alpha: misc:",
                                                settings_default_value(SettingsTab::Artwork, "strip_alpha_misc"),
                                            );
                                            ui.checkbox(&mut this.settings.artwork.strip_alpha_misc, "");
                                            ui.end_row();

                                            // Alpha background
                                            let bg = this.settings.artwork.png_alpha_background;
                                            this.jump_to(ui, "alpha_background", ui.cursor().min);
                                            let alpha_label = default_label(
                                                ui,
                                                "Alpha background:",
                                                settings_default_value(SettingsTab::Artwork, "alpha_background"),
                                            );
                                            let mut rgb = egui::Color32::from_rgb(bg[0], bg[1], bg[2]);
                                            ui.color_edit_button_srgba(&mut rgb);
                                            this.settings.artwork.png_alpha_background =
                                                [rgb.r(), rgb.g(), rgb.b()];
                                            alpha_label.id;
                                            ui.end_row();
                                        });
                                    }
                                    SettingsTab::Free => {
                                        ui.add_space(8.0);
                                        egui::Grid::new("settings_free")
                                            .num_columns(2)
                                            .spacing([20.0, 4.0])
                                            .show(ui, |ui| {
                                            // Format
                                            default_label(
                                                ui,
                                                "Format:",
                                                settings_default_value(SettingsTab::Free, "free_format"),
                                            );
                                            let mut fmt = this.settings.free.format.clone();
                                            this.jump_to(ui, "free_format", ui.cursor().min);
                                            egui::ComboBox::from_id_salt("free_format")
                                                .selected_text(if fmt.is_empty() { "FLAC" } else { &fmt })
                                                .show_ui(ui, |ui| {
                                                    for v in [
                                                        "FLAC", "MP3 V0", "MP3 320", "AAC", "OGG",
                                                        "ALAC", "WAV", "AIFF",
                                                    ] {
                                                        ui.selectable_value(&mut fmt, v.to_string(), v);
                                                    }
                                                });
                                            this.settings.free.format = fmt;
                                            ui.end_row();

                                            // Free List limit
                                            this.jump_to(ui, "free_limit", ui.cursor().min);
                                            default_label(
                                                ui,
                                                "Free List limit:",
                                                settings_default_value(SettingsTab::Free, "free_limit"),
                                            );
                                            let mut limit = this.settings.free.list_limit;
                                            ui.add(
                                                egui::DragValue::new(&mut limit)
                                                    .range(1..=9999)
                                                    .speed(10),
                                            );
                                            this.settings.free.list_limit = limit;
                                            ui.label("(unique releases, default 1000)");
                                            ui.end_row();

                                            // Country
                                            default_label(
                                                ui,
                                                "Country:",
                                                settings_default_value(SettingsTab::Free, "free_country"),
                                            );
                                            let mut country = this.settings.free.country.clone();
                                            this.jump_to(ui, "free_country", ui.cursor().min);
                                            egui::ComboBox::from_id_salt("free_country")
                                                .selected_text(if country.is_empty() { "United States" } else { &country })
                                                .show_ui(ui, |ui| {
                                                    for v in COUNTRIES {
                                                        ui.selectable_value(&mut country, v.to_string(), *v);
                                                    }
                                                });
                                            this.settings.free.country = country;
                                            ui.end_row();

                                            // Postcode
                                            let postcode_label = default_label(
                                                ui,
                                                "Postcode:",
                                                settings_default_value(SettingsTab::Free, "free_postcode"),
                                            );
                                            this.jump_to(ui, "free_postcode", ui.cursor().min);
                                            let postcode_resp = ui.add(
                                                egui::TextEdit::singleline(
                                                    &mut this.settings.free.postcode,
                                                )
                                                .desired_width(120.0),
                                            );
                                            postcode_resp.labelled_by(postcode_label.id);
                                            ui.end_row();

                                            // Mail providers
                                            this.jump_to(ui, "mail_providers", ui.cursor().min);
                                            default_label(
                                                ui,
                                                "Mail providers:",
                                                settings_default_value(SettingsTab::Free, "mail_providers"),
                                            );
                                            let mut provider_changed = false;
                                            for (key, label) in [
                                                ("guerrillamail", "Guerrilla Mail"),
                                                ("mail.tm", "Mail.tm"),
                                                ("1secmail", "1SecMail"),
                                            ] {
                                                let mut checked = this
                                                    .settings
                                                    .free
                                                    .mail_providers
                                                    .iter()
                                                    .any(|p| p == key);
                                                if ui.checkbox(&mut checked, label).changed() {
                                                    provider_changed = true;
                                                    if checked {
                                                        if !this
                                                            .settings
                                                            .free
                                                            .mail_providers
                                                            .iter()
                                                            .any(|p| p == key)
                                                        {
                                                            this.settings
                                                                .free
                                                                .mail_providers
                                                                .push(key.to_string());
                                                        }
                                                    } else {
                                                        this.settings
                                                            .free
                                                            .mail_providers
                                                            .retain(|p| p != key);
                                                    }
                                                }
                                            }
                                            if provider_changed
                                                && this.settings.free.mail_providers.is_empty()
                                            {
                                                this.settings
                                                    .free
                                                    .mail_providers
                                                    .push("guerrillamail".to_string());
                                            }
                                            ui.end_row();
                                        });
                                    }
                                    SettingsTab::Config => {
                                        ui.add_space(8.0);
                                        egui::Grid::new("settings_config")
                                            .num_columns(2)
                                            .spacing([20.0, 4.0])
                                            .show(ui, |ui| {
                                            // Language
                                            let language_label = ui.label("Language:");
                                            this.jump_to(ui, "language", ui.cursor().min);
                                            let language_resp = ui.add(
                                                egui::TextEdit::singleline(
                                                    &mut this.settings.language,
                                                )
                                                .desired_width(100.0),
                                            );
                                            language_resp.labelled_by(language_label.id);
                                            ui.end_row();

                                            ui.add_space(8.0);

                                            // Status
                                            default_label(
                                                ui,
                                                this.translator.t("label.status"),
                                                settings_default_value(SettingsTab::Config, "language"),
                                            );
                                            ui.label(this.auth_state_label());
                                            if let Some(u) = this.auth_username.clone() {
                                                ui.label(format!("({u})"));
                                            }
                                            ui.end_row();

                                            // Login credentials
                                            this.jump_to(ui, "bandcamp_login", ui.cursor().min);
                                            ui.add_enabled(
                                                !this.auth_busy(),
                                                egui::TextEdit::singleline(
                                                    &mut this.login_username,
                                                )
                                                .hint_text(this.translator.t("label.username"))
                                                .desired_width(220.0),
                                            );
                                            ui.add_enabled(
                                                !this.auth_busy(),
                                                egui::TextEdit::singleline(
                                                    &mut this.login_password,
                                                )
                                                .password(true)
                                                .hint_text(this.translator.t("label.password"))
                                                .desired_width(220.0),
                                            );
                                            if ui
                                                .add_enabled(
                                                    !this.auth_busy(),
                                                    egui::Button::new("Log in"),
                                                )
                                                .clicked()
                                            {
                                                this.try_start_login();
                                            }
                                            let can_logout =
                                                this.auth_state != worker::AuthState::NotLoggedIn;
                                            if ui
                                                .add_enabled(
                                                    can_logout,
                                                    egui::Button::new("Log out"),
                                                )
                                                .clicked()
                                            {
                                                this.logout();
                                            }
                                            ui.end_row();

                                            if let Some(m) = this.auth_message.clone() {
                                                ui.label(
                                                    RichText::new(m)
                                                        .color(Color32::from_rgb(220, 120, 80)),
                                                );
                                                ui.end_row();
                                            }

                                            if this.auth_state
                                                == worker::AuthState::WaitingEmailConfirmation
                                            {
                                                ui.label(
                                                    this.translator.t("auth.confirm_instructions"),
                                                );
                                                ui.end_row();
                                                ui.horizontal(|ui| {
                                                    ui.add_enabled(
                                                        !this.auth_busy(),
                                                        egui::TextEdit::singleline(
                                                            &mut this.confirm_link_input,
                                                        )
                                                        .desired_width(520.0),
                                                    );
                                                    if ui
                                                        .add_enabled(
                                                            !this.auth_busy(),
                                                            egui::Button::new(
                                                                this.translator
                                                                    .t("auth.confirm_button"),
                                                            ),
                                                        )
                                                        .clicked()
                                                    {
                                                        this.try_confirm_login_link();
                                                    }
                                                });
                                                ui.end_row();
                                            }

                                            ui.label(
                                                RichText::new(
                                                    this.translator.t("auth.manual_identity"),
                                                )
                                                .weak(),
                                            );
                                            ui.end_row();

                                            // Identity
                                            default_label(
                                                ui,
                                                this.translator.t("label.identity"),
                                                settings_default_value(SettingsTab::Config, "language"),
                                            );
                                            this.jump_to(ui, "bandcamp_identity", ui.cursor().min);
                                            ui.add(
                                                egui::TextEdit::singleline(
                                                    &mut this.identity_input,
                                                )
                                                .password(true)
                                                .desired_width(300.0),
                                            );
                                            if ui.button("Save identity").clicked() {
                                                let (storage, _exe) = this.auth_dirs();
                                                let value = this.identity_input.trim().to_string();
                                                let result = if value.is_empty() {
                                                    freecamp_core::auth::clear_identity(&storage);
                                                    Ok(())
                                                } else {
                                                    freecamp_core::auth::save_identity(
                                                        &storage, &value,
                                                    )
                                                };
                                                match result {
                                                    Ok(()) => {
                                                        this.auth_state = if value.is_empty() {
                                                            worker::AuthState::NotLoggedIn
                                                        } else {
                                                            worker::AuthState::LoggedIn
                                                        };
                                                        this.auth_username = None;
                                                        this.push_log(
                                                            LogLevel::Info,
                                                            this.translator
                                                                .t("status.identity_saved"),
                                                        );
                                                        if !value.is_empty() {
                                                            this.maybe_auto_fetch_collection();
                                                        }
                                                    }
                                                    Err(e) => this.push_log(
                                                        LogLevel::Error,
                                                        format!("save identity: {e}"),
                                                    ),
                                                }
                                            }
                                            ui.end_row();

                                            // Location
                                            default_label(
                                                ui,
                                                this.translator.t("label.location"),
                                                settings_default_value(SettingsTab::Config, "config_location"),
                                            );
                                            let mut loc = this.settings.location;
                                            this.jump_to(ui, "config_location", ui.cursor().min);
                                            egui::ComboBox::from_id_salt("config_location")
                                                .selected_text(format!("{loc:?}"))
                                                .show_ui(ui, |ui| {
                                                    use freecamp_core::config::ConfigLocation;
                                                    ui.selectable_value(
                                                        &mut loc,
                                                        ConfigLocation::Portable,
                                                        "Portable",
                                                    );
                                                    ui.selectable_value(
                                                        &mut loc,
                                                        ConfigLocation::User,
                                                        "User",
                                                    );
                                                });
                                            this.settings.location = loc;
                                            ui.end_row();

                                            ui.label(
                                                RichText::new(this.config_path().display().to_string())
                                                    .small()
                                                    .color(ui.visuals().weak_text_color()),
                                            );
                                            ui.end_row();

                                            ui.add_space(10.0);
                                            this.jump_to(ui, "remembered_confirmations", ui.cursor().min);
                                            ui.heading("Remembered confirmations");
                                            ui.end_row();

                                            let confirms = this
                                                .ledger
                                                .as_ref()
                                                .and_then(|l| l.all_confirms().ok())
                                                .unwrap_or_default();
                                            if confirms.is_empty() {
                                                ui.label("None remembered.");
                                                ui.end_row();
                                            } else {
                                                let mut reset_slug: Option<String> = None;
                                                for (slug, choice) in &confirms {
                                                    ui.horizontal(|ui| {
                                                        ui.label(format!(
                                                            "{slug}: {}",
                                                            if *choice { "Yes" } else { "No" }
                                                        ));
                                                        if ui.button("Reset").clicked() {
                                                            reset_slug = Some(slug.clone());
                                                        }
                                                    });
                                                    ui.end_row();
                                                }
                                                if let Some(slug) = reset_slug {
                                                    if let Some(l) = &this.ledger {
                                                        let _ = l.clear_confirm(&slug);
                                                    }
                                                }
                                                if ui.button("Reset all").clicked() {
                                                    if let Some(l) = &this.ledger {
                                                        for (slug, _) in &confirms {
                                                            let _ = l.clear_confirm(slug);
                                                        }
                                                    }
                                                }
                                                ui.end_row();
                                            }
                                        });
                                    }
                                    SettingsTab::Defaults => {
                                        ui.add_space(8.0);
                                        ui.label(
                                            "Reset every setting to its factory default value.                                              This does not remove downloaded files, the download                                              ledger, your collection, credentials, or any other                                              user data — only application settings are reset.",
                                        );
                                        ui.add_space(8.0);
                                        if ui.button("Reset to default").clicked() {
                                            this.settings = freecamp_core::config::Settings::default();
                                            this.dark = crate::theme::theme_is_dark(this.settings.theme);
                                            this.metadata = default_metadata();
                                            this.metadata_focus_sig.clear();
                                            this.link_ratio = this.settings.window.link_ratio;
                                            this.save_settings();
                                            this.push_log(
                                                crate::worker::LogLevel::Info,
                                                "settings reset to factory defaults".to_string(),
                                            );
                                        }
                                    }
                                }
                                }
                            });
                        }
                    });
                });
            });
        });
        // Immediate apply: persist any changes made in this session.
        if this.settings != settings_before {
            this.save_settings();
        }
        if settings_before.tags.field_order != this.settings.tags.field_order {
            this.rebuild_metadata_from_settings();
            this.refresh_metadata_values();
        }
    }
    pub(crate) fn about_ui(&mut self, ctx: &egui::Context) {
        if !self.show_about {
            return;
        }
        let about_viewport_id = egui::ViewportId::from_hash_of("freecamp_about");
        crate::modal_window::modal_begin(about_viewport_id);
        // Separate native top-level window (acceptance corrections
        // §5): fixed size, no maximize, movable anywhere, kept above
        // the owner (see the modality note in `settings_ui`).
        sync_dialog_with_owner(ctx, about_viewport_id, &mut self.about_parent_minimized);
        let this = self;
        let parent = ctx.input(|i| i.viewport().clone());
        let size = crate::layout::dialog_size(parent.monitor_size, egui::vec2(400.0, 500.0), 24.0);
        let pos = crate::layout::dialog_position(parent.outer_rect, size);
        ctx.show_viewport_immediate(
            egui::ViewportId::from_hash_of("freecamp_about"),
            egui::ViewportBuilder::default()
                .with_title("About")
                .with_inner_size([size.x, size.y])
                .with_min_inner_size([size.x, size.y])
                .with_max_inner_size([size.x, size.y])
                .with_resizable(false)
                .with_maximize_button(false)
                .with_minimize_button(true)
                .with_close_button(true)
                .with_taskbar(false)
                .with_always_on_top()
                .with_position(pos),
            |ui, _class| {
                if ui.ctx().input(|i| i.key_pressed(Key::Escape))
                    || ui.ctx().input(|i| i.viewport().close_requested())
                {
                    this.show_about = false;
                    crate::modal_window::modal_end(about_viewport_id);
                    return;
                }
                let this = &mut *this;
                    egui::ScrollArea::vertical()
                        .id_salt("about_scroll")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.add_space(12.0);
                            ui.vertical_centered(|ui| {
                                let logo = freecamp_logo_texture(ui.ctx(), &mut this.icons);
                                let logo_size = logo.resolution();
                                let target =
                                    fit_aspect(logo_size[0] as f32, logo_size[1] as f32, 200.0, 150.0);
                                ui.add(egui::Image::new(&logo).fit_to_exact_size(target));
                                ui.add_space(8.0);
                                ui.heading(format!("Freecamp v{}", freecamp_core::VERSION));
                                ui.add_space(8.0);
                                ui.label(
                                    "A fast, compact, cross-platform Bandcamp downloader in pure Rust.",
                                );
                                ui.add_space(10.0);
                                // Credits mirror README `## Authors`
                                // (ABOUT_CREDITS is verified against it
                                // by a test): the name is the primary
                                // text, the role a secondary line.
                                for (role, name) in ABOUT_CREDITS {
                                    ui.label(RichText::new(*name).size(13.5));
                                    ui.label(
                                        RichText::new(*role)
                                            .small()
                                            .color(ui.visuals().weak_text_color()),
                                    );
                                    ui.add_space(5.0);
                                }
                                ui.separator();
                                ui.add_space(6.0);
                                ui.label(
                                    RichText::new(
                                        "Logo: concept Ideogram; sketch-to-SVG conversion ChatGPT; \
                                                 final design and execution Peter Sølvert (Inkscape). CC BY 4.0.",
                                    )
                                    .small()
                                    .color(ui.visuals().weak_text_color()),
                                );
                                ui.add_space(8.0);
                                ui.label(
                                    RichText::new("Licensed under GNU GPL v3.0 or later.")
                                        .small()
                                        .color(ui.visuals().weak_text_color()),
                                );
                                ui.add_space(12.0);
                            });
                        });
            },
        );
    }
}
