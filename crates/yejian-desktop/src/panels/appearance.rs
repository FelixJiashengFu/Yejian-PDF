//! Right Appearance Studio Drawer (`B`):
//! - 24 Reading Backgrounds (4 groups × 6) with real procedural swatches + custom local image
//!   with real Gaussian blur (0–16px), dim (0–60%), and auto/dark/light UI tone
//! - 15 Paper-Ink Themes in 3-column `Aa` miniature page cards + custom paper/ink pickers & hex
//! - Clarity & Smart Image Controls: Smart Image Preservation (`preserve_images`), Adaptive
//!   Diagram, Contrast (0.7–1.5), Gamma (0.7–1.4), Sharpen (0.0–1.0).

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Margin, Pos2, Rect, RichText, Sense, Stroke,
    StrokeKind, Ui, Vec2, pos2, vec2,
};
use yejian_core::{
    BACKGROUNDS, BackgroundGroup, PAPER_INKS, PaperInkMode, UiTone, recommend_themes,
    resolve_paper_ink,
};

use crate::icons::{IconKind, paint_icon};
use crate::state::{AppearanceState, AppearanceTab, BgGroupFilter, SwatchTextureMap};
use crate::style::{YEJIAN_SEAL_BG, YejianPalette, color32_to_hex, hex_to_color32};

/// Actions emitted from the Appearance drawer when appearance or custom files change.
#[derive(Debug, Clone)]
pub enum AppearanceAction {
    Close,
    BackgroundChanged,
    ThemeChanged,
    PickCustomBgImage,
    ClearCustomBgImage,
    ResetAll,
    ApplyRecommendedPair { bg_id: String, ink_id: String },
}

/// Render the serene Yejian `阅读外观` right drawer.
#[allow(clippy::too_many_arguments)]
pub fn show_appearance_drawer(
    ui: &mut Ui,
    appearance: &mut AppearanceState,
    active_tab: &mut AppearanceTab,
    bg_filter: &mut BgGroupFilter,
    swatches: &SwatchTextureMap,
    palette: &YejianPalette,
    backend_name: &str,
    ppp: f32,
    tiled_active: bool,
    page_phys_px: [u32; 2],
) -> Vec<AppearanceAction> {
    let mut actions = Vec::new();

    // Header matching `mac-paper-options.png` & `win-reading-options.png`
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                let (line_r, _) = ui.allocate_exact_size(vec2(18.0, 10.0), Sense::hover());
                ui.painter().line_segment(
                    [
                        pos2(line_r.left(), line_r.center().y),
                        pos2(line_r.right(), line_r.center().y),
                    ],
                    Stroke::new(1.2, palette.text_muted),
                );
                ui.label(
                    RichText::new("READING STYLE")
                        .size(10.0)
                        .color(palette.text_muted),
                );
            });
            ui.add_space(2.0);
            ui.label(
                RichText::new("阅读外观")
                    .size(20.0)
                    .strong()
                    .color(palette.text_primary),
            );
            ui.label(
                RichText::new("背景与纸墨，各自成景。")
                    .size(11.5)
                    .color(palette.text_secondary),
            );
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
            let (r, resp) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::click());
            if resp.hovered() {
                ui.painter()
                    .rect_filled(r, CornerRadius::same(6), palette.card_hover);
            }
            paint_icon(
                ui.painter(),
                r.shrink(6.0),
                IconKind::Close,
                palette.text_secondary,
            );
            if resp.on_hover_text("关闭外观面板 (B)").clicked() {
                actions.push(AppearanceAction::Close);
            }
        });
    });

    ui.add_space(10.0);

    // Top underline tabs: 背景 24 | 纸墨 15 | 清晰增强
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 16.0;
        draw_underline_tab(
            ui,
            "背景",
            Some("24"),
            *active_tab == AppearanceTab::Backgrounds,
            palette,
            || *active_tab = AppearanceTab::Backgrounds,
        );
        draw_underline_tab(
            ui,
            "纸墨",
            Some("15"),
            *active_tab == AppearanceTab::PaperInks,
            palette,
            || *active_tab = AppearanceTab::PaperInks,
        );
        draw_underline_tab(
            ui,
            "清晰",
            None,
            *active_tab == AppearanceTab::Clarity,
            palette,
            || *active_tab = AppearanceTab::Clarity,
        );
    });

    let sep_rect = ui.allocate_space(vec2(ui.available_width(), 1.0)).1;
    ui.painter()
        .rect_filled(sep_rect, CornerRadius::ZERO, palette.divider);
    ui.add_space(6.0);

    // Scrollable main body reserving space for sticky footer
    let body_h = (ui.available_height() - 44.0).max(160.0);
    egui::ScrollArea::vertical()
        .id_salt("yejian_appearance_scroll")
        .max_height(body_h)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            match *active_tab {
                AppearanceTab::Backgrounds => {
                    show_backgrounds_tab(
                        ui,
                        appearance,
                        bg_filter,
                        swatches,
                        palette,
                        &mut actions,
                    );
                }
                AppearanceTab::PaperInks => {
                    show_paper_inks_tab(ui, appearance, palette, &mut actions);
                }
                AppearanceTab::Clarity => {
                    show_clarity_tab(
                        ui,
                        appearance,
                        palette,
                        backend_name,
                        ppp,
                        tiled_active,
                        page_phys_px,
                        &mut actions,
                    );
                }
            }
            ui.add_space(12.0);
        });

    // Sticky Footer (matches `当前纸墨 · 森林  |  恢复原色`)
    let foot_sep = ui.allocate_space(vec2(ui.available_width(), 1.0)).1;
    ui.painter()
        .rect_filled(foot_sep, CornerRadius::ZERO, palette.divider);
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(format!(
                "当前 · {} / {}",
                appearance.background_display_name(),
                appearance.paper_ink.name_zh
            ))
            .size(11.5)
            .color(palette.text_secondary),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .add(
                    egui::Button::new(
                        RichText::new("恢复默认")
                            .size(11.5)
                            .color(palette.text_primary),
                    )
                    .frame(false),
                )
                .on_hover_text("重置背景、纸墨与清晰度为默认设置")
                .clicked()
            {
                actions.push(AppearanceAction::ResetAll);
            }
        });
    });

    actions
}

fn draw_underline_tab(
    ui: &mut Ui,
    title: &str,
    count: Option<&str>,
    active: bool,
    palette: &YejianPalette,
    on_click: impl FnOnce(),
) {
    let text_color = if active {
        palette.text_primary
    } else {
        palette.text_muted
    };
    let galley =
        ui.painter()
            .layout_no_wrap(title.to_string(), FontId::proportional(13.5), text_color);
    let count_galley = count.map(|c| {
        ui.painter().layout_no_wrap(
            c.to_string(),
            FontId::proportional(10.0),
            palette.text_muted,
        )
    });
    let total_w = galley.size().x + count_galley.as_ref().map_or(0.0, |g| g.size().x + 4.0) + 4.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(total_w, 26.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let base_y = rect.center().y - galley.size().y * 0.5 - 2.0;
        ui.painter()
            .galley(pos2(rect.left(), base_y), galley.clone(), text_color);
        if let Some(cg) = count_galley {
            ui.painter().galley(
                pos2(rect.left() + galley.size().x + 4.0, base_y + 3.0),
                cg,
                palette.text_muted,
            );
        }
        if active {
            ui.painter().line_segment(
                [
                    pos2(rect.left(), rect.bottom() - 1.0),
                    pos2(rect.right(), rect.bottom() - 1.0),
                ],
                Stroke::new(2.0, palette.text_primary),
            );
        }
    }
    if resp.clicked() {
        on_click();
    }
}

fn show_backgrounds_tab(
    ui: &mut Ui,
    appearance: &mut AppearanceState,
    bg_filter: &mut BgGroupFilter,
    swatches: &SwatchTextureMap,
    palette: &YejianPalette,
    actions: &mut Vec<AppearanceAction>,
) {
    // Group filter chips: 全部 / 素色 / 渐变 / 纹理 / 氛围
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(5.0, 5.0);
        for (filter, label) in [
            (BgGroupFilter::All, "全部 24"),
            (BgGroupFilter::Solid, "素色"),
            (BgGroupFilter::Gradient, "渐变"),
            (BgGroupFilter::Texture, "纹理"),
            (BgGroupFilter::Atmosphere, "氛围"),
        ] {
            let active = *bg_filter == filter;
            let btn = egui::Button::new(RichText::new(label).size(11.5).color(if active {
                palette.accent_pill_fg
            } else {
                palette.text_secondary
            }))
            .fill(if active {
                palette.accent_pill_bg
            } else {
                palette.card_bg
            })
            .stroke(Stroke::new(
                1.0,
                if active {
                    Color32::TRANSPARENT
                } else {
                    palette.border_subtle
                },
            ))
            .corner_radius(CornerRadius::same(12));
            if ui.add(btn).clicked() {
                *bg_filter = filter;
            }
        }
    });

    ui.add_space(10.0);

    // Filtered background cards (3 columns)
    let filtered: Vec<_> = BACKGROUNDS
        .iter()
        .filter(|b| match *bg_filter {
            BgGroupFilter::All => true,
            BgGroupFilter::Solid => b.group == BackgroundGroup::Solid,
            BgGroupFilter::Gradient => b.group == BackgroundGroup::Gradient,
            BgGroupFilter::Texture => b.group == BackgroundGroup::Texture,
            BgGroupFilter::Atmosphere => b.group == BackgroundGroup::Atmosphere,
        })
        .collect();

    let cols = 3usize;
    let gap = 8.0f32;
    let card_w = ((ui.available_width() - gap * (cols as f32 - 1.0) - 4.0) / cols as f32).max(72.0);
    let swatch_h = 52.0f32;

    for chunk in filtered.chunks(cols) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for preset in chunk {
                let is_selected = appearance.custom_bg_image.is_none()
                    && appearance.background_id.as_deref() == Some(preset.id);
                ui.vertical(|ui| {
                    ui.set_width(card_w);
                    let (rect, resp) =
                        ui.allocate_exact_size(vec2(card_w, swatch_h), Sense::click());
                    let fallback = hex_to_color32(preset.base_color);
                    ui.painter()
                        .rect_filled(rect, CornerRadius::same(8), fallback);
                    if let Some(tex) = swatches.get(preset.id) {
                        ui.painter().image(
                            tex.id(),
                            rect.shrink(1.0),
                            Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                            Color32::WHITE,
                        );
                    }
                    let stroke = if is_selected {
                        Stroke::new(2.0, palette.border_strong)
                    } else if resp.hovered() {
                        Stroke::new(1.2, palette.text_secondary)
                    } else {
                        Stroke::new(1.0, palette.border_subtle)
                    };
                    ui.painter().rect_stroke(
                        rect,
                        CornerRadius::same(8),
                        stroke,
                        StrokeKind::Inside,
                    );
                    ui.add_space(3.0);
                    ui.label(
                        RichText::new(preset.name_zh)
                            .size(11.5)
                            .color(if is_selected {
                                palette.text_primary
                            } else {
                                palette.text_secondary
                            }),
                    );
                    if resp.on_hover_text(preset.description_zh).clicked() {
                        appearance.custom_bg_image = None;
                        appearance.custom_bg_path = None;
                        appearance.background_id = Some(preset.id.to_string());
                        actions.push(AppearanceAction::BackgroundChanged);
                    }
                });
            }
        });
        ui.add_space(6.0);
    }

    // "无背景" minimal option
    ui.horizontal(|ui| {
        let none_active =
            appearance.custom_bg_image.is_none() && appearance.background_id.is_none();
        if ui
            .selectable_label(none_active, RichText::new("纯素无背景").size(11.5))
            .clicked()
        {
            appearance.custom_bg_image = None;
            appearance.custom_bg_path = None;
            appearance.background_id = None;
            actions.push(AppearanceAction::BackgroundChanged);
        }
    });

    ui.add_space(10.0);
    section_header(ui, "场景推荐搭配", "CURATED", palette);
    ui.add_space(5.0);
    let recs = recommend_themes(None);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        for rec in recs {
            let label = format!("{} + {}", rec.background_name_zh, rec.paper_ink_name_zh);
            let btn =
                egui::Button::new(RichText::new(label).size(11.0).color(palette.text_primary))
                    .fill(palette.card_bg)
                    .stroke(Stroke::new(1.0, palette.border_subtle))
                    .corner_radius(CornerRadius::same(10));
            if ui.add(btn).on_hover_text(rec.reason_zh).clicked() {
                actions.push(AppearanceAction::ApplyRecommendedPair {
                    bg_id: rec.background_id,
                    ink_id: rec.paper_ink_id,
                });
            }
        }
    });

    ui.add_space(12.0);
    section_header(ui, "自定义本地背景", "CUSTOM IMAGE", palette);
    ui.add_space(6.0);

    egui::Frame::new()
        .fill(palette.card_bg)
        .stroke(Stroke::new(1.0, palette.border_subtle))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                if ui.button("选择本地图片...").clicked() {
                    actions.push(AppearanceAction::PickCustomBgImage);
                }
                if appearance.custom_bg_image.is_some() && ui.button("清除图片").clicked() {
                    actions.push(AppearanceAction::ClearCustomBgImage);
                }
            });
            if let Some(p) = &appearance.custom_bg_path {
                let name = p
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| p.display().to_string());
                ui.add_space(3.0);
                ui.label(
                    RichText::new(format!("已载入：{name}"))
                        .size(11.0)
                        .color(palette.text_secondary),
                );
            }

            ui.add_space(8.0);
            // Dimming slider (0 - 60%)
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("背景调暗")
                        .size(12.0)
                        .color(palette.text_secondary),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!("{:.0}%", appearance.dim_percent))
                            .size(11.5)
                            .color(palette.text_muted),
                    );
                });
            });
            if ui
                .add(egui::Slider::new(&mut appearance.dim_percent, 0.0..=60.0).show_value(false))
                .changed()
            {
                actions.push(AppearanceAction::BackgroundChanged);
            }

            ui.add_space(4.0);
            // Gaussian blur slider (0 - 16 px)
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("高斯模糊")
                        .size(12.0)
                        .color(palette.text_secondary),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!("{:.1} px", appearance.blur_px))
                            .size(11.5)
                            .color(palette.text_muted),
                    );
                });
            });
            if ui
                .add(egui::Slider::new(&mut appearance.blur_px, 0.0..=16.0).show_value(false))
                .changed()
            {
                actions.push(AppearanceAction::BackgroundChanged);
            }

            ui.add_space(6.0);
            // UI tone override (Auto / Dark / Light)
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("界面文字")
                        .size(12.0)
                        .color(palette.text_secondary),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    for (tone, label) in [
                        (UiTone::Light, "浅色"),
                        (UiTone::Dark, "深色"),
                        (UiTone::Auto, "自动"),
                    ] {
                        let active = appearance.ui_tone == tone;
                        if ui
                            .selectable_label(active, RichText::new(label).size(11.5))
                            .clicked()
                        {
                            appearance.ui_tone = tone;
                        }
                    }
                });
            });
        });
}

fn show_paper_inks_tab(
    ui: &mut Ui,
    appearance: &mut AppearanceState,
    palette: &YejianPalette,
    actions: &mut Vec<AppearanceAction>,
) {
    // Quick Smart Image Preservation pill right at the top so dark-mode readers see it immediately!
    egui::Frame::new()
        .fill(palette.card_bg)
        .stroke(Stroke::new(1.0, palette.border_subtle))
        .corner_radius(CornerRadius::same(9))
        .inner_margin(Margin::symmetric(10, 7))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let (ir, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                paint_icon(ui.painter(), ir, IconKind::Sparkles, palette.accent_warm);
                if ui
                    .checkbox(
                        &mut appearance.preserve_images,
                        RichText::new("智能保图模式（保护图表与照片原色）")
                            .size(12.0)
                            .color(palette.text_primary),
                    )
                    .changed()
                {
                    actions.push(AppearanceAction::ThemeChanged);
                }
            });
        });

    ui.add_space(10.0);
    section_header(ui, "页面纸墨", "15 PRESETS", palette);
    ui.add_space(6.0);

    // 3×5 Aa miniature page cards faithfully styled like `mac-paper-options.png`
    let cols = 3usize;
    let gap = 8.0f32;
    let card_w = ((ui.available_width() - gap * (cols as f32 - 1.0) - 4.0) / cols as f32).max(74.0);
    let card_h = 54.0f32;

    for chunk in PAPER_INKS.chunks(cols) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for preset in chunk {
                let is_selected =
                    !appearance.paper_ink.is_custom && appearance.paper_ink.id == preset.id;
                let paper_c = hex_to_color32(preset.paper_color);
                let ink_c = hex_to_color32(preset.ink_color);

                ui.vertical(|ui| {
                    ui.set_width(card_w);
                    let (rect, resp) = ui.allocate_exact_size(vec2(card_w, card_h), Sense::click());
                    ui.painter()
                        .rect_filled(rect, CornerRadius::same(8), paper_c);

                    // Miniature Aa + two subtle typography lines
                    ui.painter().text(
                        pos2(rect.left() + 9.0, rect.top() + 9.0),
                        Align2::LEFT_TOP,
                        "Aa",
                        FontId::proportional(14.5),
                        ink_c,
                    );
                    let line_c1 = ink_c.linear_multiply(0.45);
                    let line_c2 = ink_c.linear_multiply(0.28);
                    ui.painter().line_segment(
                        [
                            pos2(rect.left() + 9.0, rect.top() + 34.0),
                            pos2(rect.right() - 12.0, rect.top() + 34.0),
                        ],
                        Stroke::new(1.4, line_c1),
                    );
                    ui.painter().line_segment(
                        [
                            pos2(rect.left() + 9.0, rect.top() + 41.0),
                            pos2(rect.right() - 24.0, rect.top() + 41.0),
                        ],
                        Stroke::new(1.4, line_c2),
                    );

                    // Signature `彩` badge on `night_color`
                    if preset.mode == PaperInkMode::NightColor {
                        let badge_c = pos2(rect.right() - 12.0, rect.top() + 12.0);
                        ui.painter().circle_filled(badge_c, 7.5, YEJIAN_SEAL_BG);
                        ui.painter().text(
                            badge_c,
                            Align2::CENTER_CENTER,
                            "彩",
                            FontId::proportional(9.0),
                            Color32::WHITE,
                        );
                    }

                    let border = if is_selected {
                        Stroke::new(2.0, palette.border_strong)
                    } else if resp.hovered() {
                        Stroke::new(1.2, palette.text_secondary)
                    } else {
                        Stroke::new(1.0, palette.border_subtle)
                    };
                    ui.painter().rect_stroke(
                        rect,
                        CornerRadius::same(8),
                        border,
                        StrokeKind::Inside,
                    );

                    ui.add_space(3.0);
                    ui.label(
                        RichText::new(preset.name_zh)
                            .size(11.5)
                            .color(if is_selected {
                                palette.text_primary
                            } else {
                                palette.text_secondary
                            }),
                    );

                    let tip = match preset.caveat_zh {
                        Some(cav) => format!("{}\n{}", preset.description_zh, cav),
                        None => preset.description_zh.to_string(),
                    };
                    if resp.on_hover_text(tip).clicked()
                        && let Ok(resolved) = resolve_paper_ink(Some(preset.id), None, None)
                    {
                        appearance.paper_ink = resolved;
                        actions.push(AppearanceAction::ThemeChanged);
                    }
                });
            }
        });
        ui.add_space(6.0);
    }

    ui.add_space(10.0);
    section_header(ui, "自定义纸墨", "CUSTOM", palette);
    ui.add_space(6.0);

    // Large custom Aa preview banner (exact Yejian style)
    let mut paper_c = hex_to_color32(&appearance.custom_paper_hex);
    let mut ink_c = hex_to_color32(&appearance.custom_ink_hex);

    let (prev_rect, prev_resp) =
        ui.allocate_exact_size(vec2(ui.available_width() - 4.0, 68.0), Sense::click());
    ui.painter()
        .rect_filled(prev_rect, CornerRadius::same(10), paper_c);
    ui.painter().text(
        pos2(prev_rect.left() + 14.0, prev_rect.top() + 10.0),
        Align2::LEFT_TOP,
        "Aa  静心阅读",
        FontId::proportional(18.0),
        ink_c,
    );
    ui.painter().line_segment(
        [
            pos2(prev_rect.left() + 14.0, prev_rect.bottom() - 22.0),
            pos2(prev_rect.right() - 20.0, prev_rect.bottom() - 22.0),
        ],
        Stroke::new(1.5, ink_c.linear_multiply(0.42)),
    );
    ui.painter().line_segment(
        [
            pos2(prev_rect.left() + 14.0, prev_rect.bottom() - 14.0),
            pos2(prev_rect.right() - 68.0, prev_rect.bottom() - 14.0),
        ],
        Stroke::new(1.5, ink_c.linear_multiply(0.28)),
    );
    ui.painter().rect_stroke(
        prev_rect,
        CornerRadius::same(10),
        Stroke::new(
            if appearance.paper_ink.is_custom {
                2.0
            } else {
                1.0
            },
            if appearance.paper_ink.is_custom {
                palette.border_strong
            } else {
                palette.border_subtle
            },
        ),
        StrokeKind::Inside,
    );

    ui.add_space(6.0);
    let mut custom_changed = prev_resp.clicked();

    ui.horizontal(|ui| {
        ui.label(
            RichText::new("纸张")
                .size(12.0)
                .color(palette.text_secondary),
        );
        if ui.color_edit_button_srgba(&mut paper_c).changed() {
            appearance.custom_paper_hex = color32_to_hex(paper_c);
            custom_changed = true;
        }
        let p_resp = ui.add(
            egui::TextEdit::singleline(&mut appearance.custom_paper_hex)
                .desired_width(66.0)
                .font(egui::TextStyle::Monospace),
        );
        if p_resp.lost_focus() || p_resp.changed() && appearance.custom_paper_hex.trim().len() == 7
        {
            custom_changed = true;
        }

        ui.add_space(6.0);
        ui.label(
            RichText::new("文字")
                .size(12.0)
                .color(palette.text_secondary),
        );
        if ui.color_edit_button_srgba(&mut ink_c).changed() {
            appearance.custom_ink_hex = color32_to_hex(ink_c);
            custom_changed = true;
        }
        let i_resp = ui.add(
            egui::TextEdit::singleline(&mut appearance.custom_ink_hex)
                .desired_width(66.0)
                .font(egui::TextStyle::Monospace),
        );
        if i_resp.lost_focus() || i_resp.changed() && appearance.custom_ink_hex.trim().len() == 7 {
            custom_changed = true;
        }
    });

    if custom_changed
        && let Ok(resolved) = resolve_paper_ink(
            Some("custom"),
            Some(&appearance.custom_paper_hex),
            Some(&appearance.custom_ink_hex),
        )
    {
        appearance.paper_ink = resolved;
        actions.push(AppearanceAction::ThemeChanged);
    }
}

#[allow(clippy::too_many_arguments)]
fn show_clarity_tab(
    ui: &mut Ui,
    appearance: &mut AppearanceState,
    palette: &YejianPalette,
    backend_name: &str,
    ppp: f32,
    tiled_active: bool,
    page_phys_px: [u32; 2],
    actions: &mut Vec<AppearanceAction>,
) {
    section_header(ui, "超清渲染状态", "RETINA PIPELINE", palette);
    ui.add_space(6.0);

    egui::Frame::new()
        .fill(palette.card_bg)
        .stroke(Stroke::new(1.0, palette.border_subtle))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.label(
                RichText::new(format!("渲染引擎：{} · DPR {:.2}×", backend_name, ppp))
                    .size(12.0)
                    .strong()
                    .color(palette.text_primary),
            );
            ui.add_space(2.0);
            let mode_str = if tiled_active {
                "渲染模式 · 1024×1024 分块"
            } else {
                "模式：1:1 物理像素直出（零二次缩放模糊）"
            };
            ui.label(RichText::new(mode_str).size(11.5).color(palette.success));
            if page_phys_px[0] > 0 {
                ui.label(
                    RichText::new(format!(
                        "当前页物理分辨率：{} × {} px",
                        page_phys_px[0], page_phys_px[1]
                    ))
                    .size(11.0)
                    .color(palette.text_secondary),
                );
            }
        });

    ui.add_space(12.0);
    section_header(ui, "智能保图与图表护眼", "SMART IMAGES", palette);
    ui.add_space(6.0);

    egui::Frame::new()
        .fill(palette.card_bg)
        .stroke(Stroke::new(1.0, palette.border_subtle))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            if ui
                .checkbox(
                    &mut appearance.preserve_images,
                    RichText::new("智能保图模式 (Preserve Images)").size(12.5),
                )
                .changed()
            {
                actions.push(AppearanceAction::ThemeChanged);
            }
            ui.label(
                RichText::new("深色或双色主题下，自动检测嵌入插图与照片区域并保留原始色彩，文字与公式保持线性光锐利笔划。")
                    .size(11.0)
                    .color(palette.text_secondary),
            );

            ui.add_space(8.0);
            ui.add_enabled_ui(appearance.preserve_images, |ui| {
                if ui
                    .checkbox(
                        &mut appearance.smart_diagram_adaptive,
                        RichText::new("图表白底柔和融合 (Adaptive Diagram)").size(12.5),
                    )
                    .changed()
                {
                    actions.push(AppearanceAction::ThemeChanged);
                }
                ui.label(
                    RichText::new("柔化论文折线图/柱状图的纯白底色以融入深色纸面，同时完整保留彩色数据线条。")
                        .size(11.0)
                        .color(palette.text_secondary),
                );
            });
        });

    ui.add_space(12.0);
    section_header(ui, "字迹锐度与对比调节", "CLARITY TUNING", palette);
    ui.add_space(6.0);

    egui::Frame::new()
        .fill(palette.card_bg)
        .stroke(Stroke::new(1.0, palette.border_subtle))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            if clarity_slider(
                ui,
                "对比度 (Contrast)",
                &mut appearance.contrast,
                0.70..=1.50,
                palette,
            ) {
                actions.push(AppearanceAction::ThemeChanged);
            }
            ui.add_space(6.0);
            if clarity_slider(
                ui,
                "伽马曲线 (Gamma)",
                &mut appearance.gamma,
                0.70..=1.40,
                palette,
            ) {
                actions.push(AppearanceAction::ThemeChanged);
            }
            ui.add_space(6.0);
            if clarity_slider(
                ui,
                "边缘锐化 (Sharpen)",
                &mut appearance.sharpen,
                0.00..=1.00,
                palette,
            ) {
                actions.push(AppearanceAction::ThemeChanged);
            }

            ui.add_space(8.0);
            if ui.button("重置清晰度参数").clicked() {
                appearance.contrast = 1.0;
                appearance.gamma = 1.0;
                appearance.sharpen = 0.0;
                actions.push(AppearanceAction::ThemeChanged);
            }
        });
}

fn clarity_slider(
    ui: &mut Ui,
    label: &str,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    palette: &YejianPalette,
) -> bool {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(label)
                .size(12.0)
                .color(palette.text_secondary),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                RichText::new(format!("{:.2}", *value))
                    .size(11.5)
                    .monospace()
                    .color(palette.text_primary),
            );
        });
    });
    ui.add(egui::Slider::new(value, range).show_value(false))
        .changed()
}

fn section_header(ui: &mut Ui, zh: &str, en: &str, palette: &YejianPalette) {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(zh)
                .size(12.5)
                .strong()
                .color(palette.text_primary),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new(en).size(9.5).color(palette.text_muted));
        });
    });
}
