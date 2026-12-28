//! Cross-platform Liquid Glass UI dialogs, alert banners, and small rendering helpers
//! shared between `yejian-desktop` and `yejian-web` via `#[path]`.

use eframe::egui::{
    self, Align2, ColorImage, CornerRadius, FontId, Margin, Rect, RichText, Sense, Stroke,
    StrokeKind, TextureHandle, TextureOptions, Vec2, pos2, vec2,
};
use yejian_core::OutlineNode;

use crate::glass::Surface;
use crate::glass_ui;
use crate::icons::{IconKind, paint_icon};
use crate::style::{YejianPalette, floating_glass};

/// User response from the encrypted PDF password prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasswordPromptAction {
    Submit,
    Cancel,
}

/// Render the encrypted PDF password modal shared by desktop and browser readers.
pub fn show_password_modal(
    ctx: &egui::Context,
    modal_id: egui::Id,
    doc_name: &str,
    password_input: &mut String,
    focus_requested: &mut bool,
    error_message: Option<&str>,
    palette: &YejianPalette,
) -> Option<PasswordPromptAction> {
    let mut action = None;

    egui::Modal::new(modal_id)
        .frame(egui::Frame::NONE)
        .backdrop_color(crate::glass_ui::scrim(palette))
        .show(ctx, |ui| {
            crate::glass_ui::card(
                ui,
                palette
                    .glass(Surface::Panel)
                    .radius(26.0)
                    .frost(false)
                    .cover(0.95),
                Margin::same(20),
                |ui| {
                    ui.set_width((ctx.content_rect().width() - 72.0).clamp(212.0, 360.0));
                    ui.horizontal(|ui| {
                        let (ir, _) = ui.allocate_exact_size(Vec2::splat(38.0), Sense::hover());
                        ui.painter().add(
                            palette
                                .glass(Surface::Lens)
                                .radius(12.0)
                                .tint(palette.accent)
                                .shape(ui.ctx(), ir),
                        );
                        paint_icon(
                            ui.painter(),
                            ir.shrink(10.0),
                            IconKind::Lock,
                            palette.accent_fg,
                        );
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 1.0;
                            ui.label(
                                RichText::new(crate::i18n::tr(
                                    "受密码保护的 PDF",
                                    "Password-protected PDF",
                                ))
                                .size(15.0)
                                .strong()
                                .color(palette.text_primary),
                            );
                            ui.add(
                                egui::Label::new(
                                    RichText::new(doc_name)
                                        .size(12.0)
                                        .color(palette.text_secondary),
                                )
                                .truncate(),
                            )
                            .on_hover_text(doc_name);
                        });
                    });

                    ui.add_space(10.0);
                    let resp = crate::glass_ui::labeled_text_edit(
                        ui,
                        egui::TextEdit::singleline(password_input)
                            .password(true)
                            .desired_width(f32::INFINITY)
                            .margin(Margin::symmetric(12, 8))
                            .hint_text(crate::i18n::tr("输入打开密码", "Enter the PDF password")),
                        crate::i18n::tr("PDF 打开密码", "PDF password"),
                        palette,
                    );
                    if *focus_requested {
                        resp.request_focus();
                        *focus_requested = false;
                    }

                    if let Some(err) = error_message {
                        ui.add_space(6.0);
                        ui.add(
                            egui::Label::new(RichText::new(err).size(12.0).color(palette.danger))
                                .wrap(),
                        );
                    }

                    ui.add_space(10.0);
                    let submit_enter =
                        resp.lost_focus() && ctx.input(|i| i.key_pressed(egui::Key::Enter));
                    ui.allocate_ui_with_layout(
                        vec2(ui.available_width(), 30.0),
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 10.0;
                            if crate::glass_ui::button(
                                ui,
                                crate::i18n::tr("解锁打开", "Unlock"),
                                true,
                                palette,
                            )
                            .clicked()
                                || submit_enter
                            {
                                action = Some(PasswordPromptAction::Submit);
                            }
                            if crate::glass_ui::button(
                                ui,
                                crate::i18n::tr("取消", "Cancel"),
                                false,
                                palette,
                            )
                            .clicked()
                            {
                                action = Some(PasswordPromptAction::Cancel);
                            }
                        },
                    );
                },
            );
        });

    action
}

/// User response from the persistent top-right storage error banner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StorageErrorBannerAction {
    None,
    Retry,
    Secondary,
    Dismiss,
}

/// Persistent top-right frosted alert banner shown when saving annotations or ink fails.
#[allow(clippy::too_many_arguments)]
pub fn show_storage_error_banner(
    ctx: &egui::Context,
    area_id: egui::Id,
    anchor_offset: Vec2,
    max_width: f32,
    message: &str,
    hover_detail: &str,
    retry_tooltip: Option<&str>,
    secondary_action_label: Option<&str>,
    palette: &YejianPalette,
) -> (StorageErrorBannerAction, Rect) {
    let mut action = StorageErrorBannerAction::None;

    let area = egui::Area::new(area_id)
        .anchor(Align2::RIGHT_TOP, anchor_offset)
        .order(egui::Order::Foreground)
        .constrain_to(ctx.content_rect())
        .show(ctx, |ui| {
            let inner = floating_glass(ui, palette, 20.0, Margin::symmetric(14, 7), |ui| {
                ui.set_max_width((max_width - 28.0).max(92.0));
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                    let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(17.0), Sense::hover());
                    paint_icon(ui.painter(), icon_rect, IconKind::Alert, palette.danger);
                    ui.label(
                        RichText::new(message)
                            .size(12.5)
                            .color(palette.text_primary),
                    )
                    .on_hover_text(hover_detail);

                    let retry_resp = crate::glass_ui::chip(
                        ui,
                        None,
                        crate::i18n::tr("重试", "Retry"),
                        false,
                        palette,
                        24.0,
                    );
                    let retry_resp = if let Some(tip) = retry_tooltip {
                        retry_resp.on_hover_text(tip)
                    } else {
                        retry_resp
                    };
                    if retry_resp.clicked() {
                        action = StorageErrorBannerAction::Retry;
                    }

                    if let Some(sec_label) = secondary_action_label
                        && crate::glass_ui::chip(ui, None, sec_label, true, palette, 24.0).clicked()
                    {
                        action = StorageErrorBannerAction::Secondary;
                    }

                    if crate::glass_ui::icon_button(
                        ui,
                        IconKind::Close,
                        crate::i18n::tr("忽略提示", "Dismiss"),
                        false,
                        palette,
                        22.0,
                    )
                    .clicked()
                    {
                        action = StorageErrorBannerAction::Dismiss;
                    }
                });
            });
            ui.painter().rect_stroke(
                inner.response.rect,
                CornerRadius::same(20),
                Stroke::new(1.0, palette.danger.gamma_multiply(0.55)),
                StrokeKind::Inside,
            );
        });

    (action, area.response.rect)
}

/// Upload an `RgbaImage` into an egui GPU texture.
pub fn upload_rgba_texture(
    ctx: &egui::Context,
    name: impl Into<String>,
    img: &image::RgbaImage,
    options: TextureOptions,
) -> TextureHandle {
    let size = [img.width() as usize, img.height() as usize];
    let color_image = ColorImage::from_rgba_unmultiplied(size, img.as_raw());
    ctx.load_texture(name, color_image, options)
}

/// Truncate a Unicode label to at most `max_chars` characters, appending an ellipsis if truncated.
pub fn truncate_label(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        s.to_string()
    } else {
        let head: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        format!("{head}…")
    }
}

/// Start page of the outline entry that contains `current_page` (0 when none does).
pub fn outline_reading_page(nodes: &[OutlineNode], current_page: u32) -> u32 {
    fn walk(nodes: &[OutlineNode], current_page: u32, best: &mut u32) {
        for n in nodes {
            if let Some(p) = n.page
                && p <= current_page
                && p >= *best
            {
                *best = p;
            }
            walk(&n.children, current_page, best);
        }
    }
    let mut best = 0;
    walk(nodes, current_page, &mut best);
    best
}

/// User interactions returned from rendering an outline tree.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct OutlineTreeResponse {
    /// Page number clicked by the user, if any.
    pub jump_page: Option<u32>,
    /// Tree path whose expand/collapse chevron was clicked, if any.
    pub toggle_path: Option<String>,
}

/// Render a collapsible outline tree shared by desktop and browser readers.
///
/// `is_toggled` reports whether the given node path is in the caller's toggled set
/// (depth 0 nodes default to expanded unless toggled; deeper nodes default to collapsed
/// unless toggled). `active_page` highlights matching nodes when `Some`.
pub fn render_outline_tree(
    ui: &mut egui::Ui,
    nodes: &[OutlineNode],
    active_page: Option<u32>,
    palette: &YejianPalette,
    is_toggled: &impl Fn(&str) -> bool,
) -> OutlineTreeResponse {
    let mut response = OutlineTreeResponse::default();
    for (idx, node) in nodes.iter().enumerate() {
        let path = format!("{idx}");
        render_outline_node(
            ui,
            active_page,
            node,
            &path,
            0,
            is_toggled,
            palette,
            &mut response,
        );
    }
    response
}

#[allow(clippy::too_many_arguments)]
fn render_outline_node(
    ui: &mut egui::Ui,
    active_page: Option<u32>,
    node: &OutlineNode,
    path: &str,
    depth: usize,
    is_toggled: &impl Fn(&str) -> bool,
    palette: &YejianPalette,
    response: &mut OutlineTreeResponse,
) {
    let has_children = !node.children.is_empty();
    // Auto-expand top-level chapters by default unless user collapsed them.
    let toggled = is_toggled(path);
    let is_expanded = if depth == 0 { !toggled } else { toggled };
    let is_current = matches!((node.page, active_page), (Some(p), Some(a)) if p == a);

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let indent = (depth as f32 * 12.0).min(48.0);
        if indent > 0.0 {
            ui.add_space(indent);
        }

        if has_children {
            let disclosure_label = if is_expanded {
                crate::trf!("收起「{}」", "Collapse {}", node.title)
            } else {
                crate::trf!("展开「{}」", "Expand {}", node.title)
            };
            if glass_ui::disclosure_button(ui, is_expanded, &disclosure_label, palette)
                .on_hover_text(&disclosure_label)
                .clicked()
            {
                response.toggle_path = Some(path.to_owned());
            }
        } else {
            ui.add_space(glass_ui::DISCLOSURE_SIZE + ui.spacing().item_spacing.x);
        }

        let row_w = (ui.available_width() - 4.0).max(80.0);
        let row_label = match node.page {
            Some(p) => crate::trf!("{}，第 {} 页", "{}, page {}", node.title, p),
            None => node.title.clone(),
        };
        let resp = glass_ui::nav_row(
            ui,
            vec2(row_w, 30.0),
            &row_label,
            is_current,
            palette,
            |ui, rect, _resp| {
                if is_current {
                    ui.painter().rect_filled(
                        Rect::from_center_size(
                            pos2(rect.left() + 2.0, rect.center().y),
                            vec2(3.0, 14.0),
                        ),
                        2,
                        palette.accent,
                    );
                }

                let page_str = node.page.map(|p| p.to_string()).unwrap_or_default();
                let right_reserve = if page_str.is_empty() {
                    6.0
                } else {
                    15.0 + 7.0 * page_str.len() as f32
                };
                let title_clip = Rect::from_min_max(
                    pos2(rect.left() + 10.0, rect.top()),
                    pos2(
                        (rect.right() - right_reserve).max(rect.left() + 12.0),
                        rect.bottom(),
                    ),
                );
                ui.painter().with_clip_rect(title_clip).text(
                    pos2(title_clip.left(), rect.center().y),
                    Align2::LEFT_CENTER,
                    &node.title,
                    FontId::proportional(if depth == 0 { 13.0 } else { 12.5 }),
                    if is_current {
                        palette.text_primary
                    } else {
                        palette.text_secondary
                    },
                );
                if !page_str.is_empty() {
                    ui.painter().text(
                        pos2(rect.right() - 10.0, rect.center().y),
                        Align2::RIGHT_CENTER,
                        page_str,
                        FontId::monospace(11.0),
                        if is_current {
                            palette.accent
                        } else {
                            palette.text_secondary
                        },
                    );
                }
            },
        );

        if resp.on_hover_text(&node.title).clicked()
            && let Some(p) = node.page
        {
            response.jump_page = Some(p);
        }
    });

    if has_children && is_expanded {
        for (i, child) in node.children.iter().enumerate() {
            let cpath = format!("{path}.{i}");
            render_outline_node(
                ui,
                active_page,
                    child,
                &cpath,
                depth + 1,
                is_toggled,
                palette,
                response,
            );
        }
    }
}

/// Build only the visible rows. Move the list when navigating, but leave it
/// alone when a reader scrolls through results or a later batch arrives.
pub fn search_results(
    ui: &mut egui::Ui,
    hits: &[yejian_core::search::ReaderHit],
    selected: usize,
    request: u64,
    palette: &YejianPalette,
) -> Option<usize> {
    const HEIGHT: f32 = 36.;
    const GAP: f32 = 3.;
    let cursor = (request, selected);
    let id = ui.make_persistent_id("yejian_search_cursor");
    let follow = ui.ctx().data_mut(|data| {
        let changed = data.get_temp::<(u64, usize)>(id) != Some(cursor);
        data.insert_temp(id, cursor);
        changed
    });
    // A floating Area inherits its previous frame's size. If the first batch
    // contained two hits the next one must still be able to grow to six rows.
    let room = ui.ctx().content_rect().bottom() - ui.next_widget_position().y - 82.;
    let count = (((room + GAP) / (HEIGHT + GAP)).floor() as usize)
        .clamp(1, 6)
        .min(hits.len().max(1));
    let max_h = count as f32 * (HEIGHT + GAP) - GAP;
    let mut area = egui::ScrollArea::vertical()
        .id_salt(("yejian_search_snippets", request))
        .min_scrolled_height(max_h)
        .max_height(max_h);
    if follow {
        let top = selected.saturating_sub(count / 2).min(hits.len().saturating_sub(count));
        area = area.vertical_scroll_offset(top as f32 * (HEIGHT + GAP));
    }
    let mut clicked = None;
    egui::Frame::new().inner_margin(Margin::same(4)).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = GAP;
        ui.set_height(max_h);
        area.show_rows(ui, HEIGHT, hits.len(), |ui, rows| {
            for i in rows {
                let hit = &hits[i];
                let active = i == selected;
                let label = crate::trf!("第 {} 页：{}", "Page {}: {}", hit.page, hit.snippet);
                let size = vec2((ui.available_width() - 6.).max(48.), HEIGHT);
                let response = glass_ui::nav_row(ui, size, &label, active, palette, |ui, rect, _| {
                    if active {
                        ui.painter().rect_filled(
                            Rect::from_center_size(pos2(rect.left() + 2., rect.center().y), vec2(3., 16.)),
                            2., palette.accent);
                    }
                    let badge = ui.painter().text(
                        pos2(rect.left() + 10., rect.center().y),
                        Align2::LEFT_CENTER, format!("P.{}", hit.page), FontId::monospace(11.5),
                        if active { palette.accent } else { palette.text_secondary },
                    );
                    let clip = Rect::from_min_max(
                        pos2((rect.left() + 53.).max(badge.right() + 9.), rect.top()),
                        pos2(rect.right() - 8., rect.bottom()),
                    );
                    if !clip.is_positive() { return; }
                    let painter = ui.painter().with_clip_rect(clip);
                    let mut job = egui::text::LayoutJob::default();
                    let style = egui::TextFormat {
                        font_id: FontId::proportional(12.5),
                        color: palette.text_primary,
                        ..Default::default()
                    };
                    let prefix = &hit.snippet[..hit.span.start];
                    job.append(prefix, 0., style.clone());
                    job.append(&hit.snippet[hit.span.clone()], 0., egui::TextFormat {
                        background: if active { palette.search_active_fill } else { palette.search_fill },
                        ..style.clone()
                    });
                    job.append(&hit.snippet[hit.span.end..], 0., style);
                    let galley = painter.layout_job(job);
                    let start = galley.pos_from_cursor(egui::text::CCursor::end_of_str(prefix)).left();
                    let offset = (start - clip.width() * 0.3)
                        .clamp(0., (galley.size().x - clip.width()).max(0.));
                    painter.galley(pos2(clip.left() - offset, clip.center().y - galley.size().y * 0.5),
                        galley, palette.text_primary);
                });
                if response.on_hover_text(&hit.snippet).clicked() {
                    clicked = Some(i);
                }
            }
        });
    });
    clicked
}

/// Match a character shortcut: bare key when `single_key_shortcuts` is enabled, or `Alt+Shift+<key>`
/// regardless of the bare-key toggle (WCAG 2.2 SC 2.1.4 G217).
pub fn shortcut_pressed(
    modifiers: egui::Modifiers,
    key_pressed: bool,
    single_key_shortcuts: bool,
) -> bool {
    if !key_pressed || modifiers.command || modifiers.ctrl {
        return false;
    }
    let bare = single_key_shortcuts && !modifiers.alt && !modifiers.shift;
    let alt_shift = modifiers.alt && modifiers.shift;
    bare || alt_shift
}

/// Variant of [`shortcut_pressed`] for keys that may require `Shift` on standard keyboard layouts
/// (such as `+` via `Shift+=`): bare or `Shift+<key>` when `single_key_shortcuts` is enabled,
/// or `Alt+Shift+<key>` regardless of the bare-key toggle.
pub fn shortcut_pressed_allow_shift(
    modifiers: egui::Modifiers,
    key_pressed: bool,
    single_key_shortcuts: bool,
) -> bool {
    if !key_pressed || modifiers.command || modifiers.ctrl {
        return false;
    }
    let bare = single_key_shortcuts && !modifiers.alt;
    let alt_shift = modifiers.alt && modifiers.shift;
    bare || alt_shift
}

/// Zoom shortcut flags evaluated from the current keyboard input state.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ZoomShortcuts {
    pub zoom_in: bool,
    pub zoom_out: bool,
    pub zoom_reset: bool,
}

/// Evaluate zoom in (`+`/`=`), zoom out (`-`), and zoom reset (`0`) shortcuts from `egui::InputState`.
pub fn match_zoom_shortcuts(i: &egui::InputState, allow_single_key: bool) -> ZoomShortcuts {
    let cmd = i.modifiers.command || i.modifiers.ctrl;
    let no_alt = !i.modifiers.alt;
    let zoom_in =
        (cmd && no_alt && (i.key_pressed(egui::Key::Plus) || i.key_pressed(egui::Key::Equals)))
            || shortcut_pressed(
                i.modifiers,
                i.key_pressed(egui::Key::Equals),
                allow_single_key,
            )
            || shortcut_pressed_allow_shift(
                i.modifiers,
                i.key_pressed(egui::Key::Plus),
                allow_single_key,
            );
    let zoom_out = (cmd && no_alt && i.key_pressed(egui::Key::Minus))
        || shortcut_pressed(
            i.modifiers,
            i.key_pressed(egui::Key::Minus),
            allow_single_key,
        );
    let zoom_reset = (cmd && no_alt && !i.modifiers.shift && i.key_pressed(egui::Key::Num0))
        || shortcut_pressed(
            i.modifiers,
            i.key_pressed(egui::Key::Num0),
            allow_single_key,
        );
    ZoomShortcuts {
        zoom_in,
        zoom_out,
        zoom_reset,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncate_label_preserves_short_and_truncates_unicode() {
        assert_eq!(truncate_label("notes.pdf", 18), "notes.pdf");
        assert_eq!(truncate_label("exact", 5), "exact");
        assert_eq!(truncate_label("abcdef", 5), "abcd…");
        assert_eq!(truncate_label("页间阅读器文档.pdf", 5), "页间阅读…");
        assert_eq!(truncate_label("abc", 0), "…");
    }

    #[test]
    fn shared_password_modal_renders_and_clears_focus_flag() {
        let ctx = egui::Context::default();
        let palette = YejianPalette::for_polarity(true);
        let mut password = String::new();
        let mut focus_requested = true;
        let mut action = None;

        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            action = show_password_modal(
                ui.ctx(),
                egui::Id::unique("test_shared_password_modal"),
                "encrypted.pdf",
                &mut password,
                &mut focus_requested,
                Some("Wrong password"),
                &palette,
            );
        });
        output.textures_delta.clear();

        assert_eq!(action, None);
        assert!(!focus_requested);
    }

    #[test]
    fn shared_storage_error_banner_renders_with_and_without_secondary() {
        let ctx = egui::Context::default();
        let palette = YejianPalette::for_polarity(false);
        let mut desktop_action = StorageErrorBannerAction::Dismiss;
        let mut web_action = StorageErrorBannerAction::Dismiss;

        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            desktop_action = show_storage_error_banner(
                ui.ctx(),
                egui::Id::unique("test_desktop_banner"),
                vec2(-18.0, 62.0),
                600.0,
                "Could not save latest changes",
                "disk full",
                Some("Retry saving 2 pending changes"),
                None,
                &palette,
            )
            .0;
            web_action = show_storage_error_banner(
                ui.ctx(),
                egui::Id::unique("test_web_banner"),
                vec2(-16.0, 62.0),
                600.0,
                "Browser storage unavailable — export a backup",
                "quota exceeded",
                None,
                Some("Export backup"),
                &palette,
            )
            .0;
        });
        output.textures_delta.clear();

        assert_eq!(desktop_action, StorageErrorBannerAction::None);
        assert_eq!(web_action, StorageErrorBannerAction::None);
    }

    #[test]
    fn streaming_results_grow_from_two_complete_rows_to_six() {
        let ctx = egui::Context::default();
        let palette = YejianPalette::for_polarity(false);
        let hits: Vec<_> = (1..=200)
            .map(|page| yejian_core::search::ReaderHit {
                page,
                page_matches: 1,
                snippet: "A match".into(),
                span: 2..7,
                highlights: Vec::new(),
            })
            .collect();
        let frame = |len: usize, selected: usize| {
            let mut height = 0.;
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(840., 650.))),
                    ..Default::default()
                },
                |ui| {
                    let area = egui::Area::new(egui::Id::unique("streamed_matches"))
                        .fixed_pos(pos2(100., 90.))
                        .show(ui.ctx(), |ui| {
                            ui.set_width(420.);
                            search_results(ui, &hits[..len], selected, 7, &palette);
                        });
                    height = area.response.rect.height();
                },
            );
            output.textures_delta.clear();
            height
        };
        frame(2, 0);
        let small = frame(2, 0);
        frame(200, 0);
        let large = frame(200, 0);
        assert!((large - small - 4. * 39.).abs() <= 1., "{small} -> {large}");
        assert_eq!(frame(200, 199), large);
    }

    #[test]
    fn exact_hit_ranges_preserve_multibyte_boundaries() {
        let ctx = egui::Context::default();
        let palette = YejianPalette::for_polarity(false);
        let text = "…云端读 PDF，慢一点。读 PDF";
        let offset = text.rfind("读 PDF").unwrap();
        let hit = yejian_core::search::ReaderHit {
            page: 1, snippet: text.into(), span: offset..offset + "读 PDF".len(),
            page_matches: 2, highlights: Vec::new(),
        };
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            assert_eq!(search_results(ui, std::slice::from_ref(&hit), 0, 5, &palette), None);
        });
        assert!(!output.shapes.is_empty());
        output.textures_delta.clear();
    }

    #[test]
    fn shortcut_pressed_respects_single_key_setting_and_alt_shift_fallback() {
        let none = egui::Modifiers::NONE;
        let alt_shift = egui::Modifiers {
            alt: true,
            shift: true,
            ..egui::Modifiers::NONE
        };
        let alt_only = egui::Modifiers {
            alt: true,
            ..egui::Modifiers::NONE
        };
        let shift_only = egui::Modifiers {
            shift: true,
            ..egui::Modifiers::NONE
        };
        let ctrl_only = egui::Modifiers {
            ctrl: true,
            ..egui::Modifiers::NONE
        };

        // Bare shortcuts enabled
        assert!(shortcut_pressed(none, true, true));
        assert!(shortcut_pressed(alt_shift, true, true));
        assert!(!shortcut_pressed(alt_only, true, true));
        assert!(!shortcut_pressed(shift_only, true, true));
        assert!(!shortcut_pressed(ctrl_only, true, true));
        assert!(!shortcut_pressed(none, false, true));

        // Bare shortcuts disabled: bare keys are ignored, Alt+Shift still works
        assert!(!shortcut_pressed(none, true, false));
        assert!(shortcut_pressed(alt_shift, true, false));
        assert!(!shortcut_pressed(alt_only, true, false));
        assert!(!shortcut_pressed(shift_only, true, false));
        assert!(!shortcut_pressed(ctrl_only, true, false));
    }

    #[test]
    fn shortcut_pressed_allow_shift_handles_plus_and_alt_shift_fallback() {
        let none = egui::Modifiers::NONE;
        let shift = egui::Modifiers {
            shift: true,
            ..Default::default()
        };
        let alt_shift = egui::Modifiers {
            alt: true,
            shift: true,
            ..Default::default()
        };
        let ctrl = egui::Modifiers {
            ctrl: true,
            ..Default::default()
        };

        assert!(shortcut_pressed_allow_shift(none, true, true));
        assert!(shortcut_pressed_allow_shift(shift, true, true));
        assert!(shortcut_pressed_allow_shift(alt_shift, true, true));
        assert!(!shortcut_pressed_allow_shift(ctrl, true, true));

        assert!(!shortcut_pressed_allow_shift(none, true, false));
        assert!(!shortcut_pressed_allow_shift(shift, true, false));
        assert!(shortcut_pressed_allow_shift(alt_shift, true, false));
    }

    #[test]
    fn outline_reading_page_finds_latest_preceding_entry() {
        let nodes = vec![
            OutlineNode {
                title: "Chapter 1".into(),
                page: Some(2),
                level: 0,
                children: vec![OutlineNode {
                    title: "Section 1.1".into(),
                    page: Some(4),
                    level: 1,
                    children: vec![],
                }],
            },
            OutlineNode {
                title: "Chapter 2".into(),
                page: Some(10),
                level: 0,
                children: vec![],
            },
        ];
        assert_eq!(outline_reading_page(&nodes, 1), 0);
        assert_eq!(outline_reading_page(&nodes, 3), 2);
        assert_eq!(outline_reading_page(&nodes, 7), 4);
        assert_eq!(outline_reading_page(&nodes, 10), 10);
    }

    #[test]
    fn match_zoom_shortcuts_handles_cmd_bare_shift_plus_and_alt_shift() {
        let eval = |key: egui::Key, modifiers: egui::Modifiers, allow_single_key: bool| {
            let ctx = egui::Context::default();
            let mut raw = egui::RawInput::default();
            raw.events.push(egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            });
            let mut matched = ZoomShortcuts::default();
            let mut out = ctx.run_ui(raw, |ui| {
                ui.ctx().input_mut(|i| i.modifiers = modifiers);
                matched = ui
                    .ctx()
                    .input(|i| match_zoom_shortcuts(i, allow_single_key));
            });
            out.textures_delta.clear();
            matched
        };

        let none = egui::Modifiers::NONE;
        let shift = egui::Modifiers {
            shift: true,
            ..Default::default()
        };
        let ctrl = egui::Modifiers {
            ctrl: true,
            ..Default::default()
        };
        let alt_shift = egui::Modifiers {
            alt: true,
            shift: true,
            ..Default::default()
        };

        assert_eq!(
            eval(egui::Key::Plus, shift, true),
            ZoomShortcuts {
                zoom_in: true,
                zoom_out: false,
                zoom_reset: false,
            }
        );
        assert_eq!(
            eval(egui::Key::Plus, shift, false),
            ZoomShortcuts::default()
        );
        assert_eq!(
            eval(egui::Key::Equals, ctrl, false),
            ZoomShortcuts {
                zoom_in: true,
                zoom_out: false,
                zoom_reset: false,
            }
        );
        assert_eq!(
            eval(egui::Key::Minus, alt_shift, false),
            ZoomShortcuts {
                zoom_in: false,
                zoom_out: true,
                zoom_reset: false,
            }
        );
        assert_eq!(
            eval(egui::Key::Num0, none, true),
            ZoomShortcuts {
                zoom_in: false,
                zoom_out: false,
                zoom_reset: true,
            }
        );
    }
}
