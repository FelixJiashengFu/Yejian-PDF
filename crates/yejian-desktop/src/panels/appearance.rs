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

use crate::glass::{Glass, Surface};
use crate::glass_ui::{self, Seg};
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
    /// Interface language or brand subtitle changed.
    InterfaceChanged,
    ApplyRecommendedPair {
        bg_id: String,
        ink_id: String,
    },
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
                RichText::new(crate::i18n::tr("阅读外观", "Reading appearance"))
                    .size(22.0)
                    .strong()
                    .color(palette.text_primary),
            );
            ui.label(
                RichText::new(crate::i18n::tr(
                    "背景与纸墨，各自成景。",
                    "Background and ink, each its own scene.",
                ))
                .size(11.5)
                .color(palette.text_secondary),
            );
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
            if glass_ui::close_button(
                ui,
                crate::i18n::tr("关闭外观面板 (B)", "Close appearance panel (B)"),
                palette,
            )
            .clicked()
            {
                actions.push(AppearanceAction::Close);
            }
            ui.add_space(4.0);
            crate::icons::github_star_button(ui, palette);
        });
    });

    ui.add_space(10.0);

    // Glass segmented tabs: 背景 24 | 纸墨 15 | 清晰
    let tabs = [
        (
            AppearanceTab::Backgrounds,
            Seg::text(crate::i18n::tr("背景", "Backdrop")).badge("24"),
        ),
        (
            AppearanceTab::PaperInks,
            Seg::text(crate::i18n::tr("纸墨", "Ink")).badge("15"),
        ),
        (
            AppearanceTab::Clarity,
            Seg::text(crate::i18n::tr("清晰", "Clarity")),
        ),
    ];
    let current = tabs
        .iter()
        .position(|(t, _)| *t == *active_tab)
        .unwrap_or(0);
    let segs: Vec<Seg<'_>> = tabs.iter().map(|(_, s)| *s).collect();
    if let Some(i) = glass_ui::segmented(
        ui,
        "yejian_appearance_tabs",
        &segs,
        current,
        palette,
        34.0,
        true,
    ) {
        *active_tab = tabs[i].0;
    }
    ui.add_space(10.0);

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
    glass_ui::hdivider(ui, palette);
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(crate::trf!(
                "当前 · {} / {}",
                "Now · {} / {}",
                appearance.background_display_name(),
                if crate::i18n::is_en() {
                    &appearance.paper_ink.name_en
                } else {
                    &appearance.paper_ink.name_zh
                }
            ))
            .size(11.5)
            .color(palette.text_secondary),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if glass_ui::chip(
                ui,
                None,
                crate::i18n::tr("恢复默认", "Reset"),
                false,
                palette,
                26.0,
            )
            .on_hover_text(crate::i18n::tr(
                "重置背景、纸墨与清晰度为默认设置",
                "Reset backdrop, ink and clarity to defaults",
            ))
            .clicked()
            {
                actions.push(AppearanceAction::ResetAll);
            }
        });
    });

    actions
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
        ui.spacing_mut().item_spacing = vec2(4.0, 6.0);
        for (filter, label) in [
            (BgGroupFilter::All, crate::i18n::tr("全部 24", "All 24")),
            (BgGroupFilter::Solid, crate::i18n::tr("素色", "Solid")),
            (BgGroupFilter::Gradient, crate::i18n::tr("渐变", "Gradient")),
            (BgGroupFilter::Texture, crate::i18n::tr("纹理", "Texture")),
            (
                BgGroupFilter::Atmosphere,
                crate::i18n::tr("氛围", "Ambient"),
            ),
        ] {
            let active = *bg_filter == filter;
            if glass_ui::lens_chip(ui, label, active, palette, 26.0).clicked() {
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
                    paint_card_shadow(ui, rect, palette);
                    ui.painter()
                        .rect_filled(rect, CornerRadius::same(10), fallback);
                    if let Some(tex) = swatches.get(preset.id) {
                        ui.painter().image(
                            tex.id(),
                            rect.shrink(1.0),
                            Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                            Color32::WHITE,
                        );
                    }
                    paint_selection_ring(ui, rect, is_selected, resp.hovered(), palette);
                    ui.add_space(3.0);
                    ui.label(
                        RichText::new(crate::i18n::tr(preset.name_zh, preset.name_en))
                            .size(11.5)
                            .color(if is_selected {
                                palette.text_primary
                            } else {
                                palette.text_secondary
                            }),
                    );
                    if resp
                        .on_hover_text(crate::i18n::tr(
                            preset.description_zh,
                            preset.description_en,
                        ))
                        .clicked()
                    {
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
        if glass_ui::lens_chip(
            ui,
            crate::i18n::tr("纯素无背景", "No backdrop"),
            none_active,
            palette,
            26.0,
        )
        .clicked()
        {
            appearance.custom_bg_image = None;
            appearance.custom_bg_path = None;
            appearance.background_id = None;
            actions.push(AppearanceAction::BackgroundChanged);
        }
    });

    ui.add_space(10.0);
    section_header(
        ui,
        crate::i18n::tr("场景推荐搭配", "Curated pairings"),
        "CURATED",
        palette,
    );
    ui.add_space(5.0);
    let recs = recommend_themes(None);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        for rec in recs {
            let label = format!(
                "{} + {}",
                crate::i18n::background_name(&rec.background_id, &rec.background_name_zh),
                crate::i18n::paper_ink_name(&rec.paper_ink_id, &rec.paper_ink_name_zh)
            );
            let reason = if crate::i18n::is_en() {
                &rec.reason_en
            } else {
                &rec.reason_zh
            };
            if glass_ui::chip(ui, None, &label, false, palette, 26.0)
                .on_hover_text(reason.as_str())
                .clicked()
            {
                actions.push(AppearanceAction::ApplyRecommendedPair {
                    bg_id: rec.background_id,
                    ink_id: rec.paper_ink_id,
                });
            }
        }
    });

    ui.add_space(12.0);
    section_header(
        ui,
        crate::i18n::tr("自定义本地背景", "Custom local backdrop"),
        "CUSTOM IMAGE",
        palette,
    );
    ui.add_space(6.0);

    crate::glass_ui::section(ui, palette, Margin::same(10), |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if glass_ui::button(
                ui,
                crate::i18n::tr("选择本地图片…", "Choose image…"),
                true,
                palette,
            )
            .clicked()
            {
                actions.push(AppearanceAction::PickCustomBgImage);
            }
            if appearance.custom_bg_image.is_some()
                && glass_ui::button(
                    ui,
                    crate::i18n::tr("清除图片", "Clear image"),
                    false,
                    palette,
                )
                .clicked()
            {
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
                RichText::new(crate::trf!("已载入：{name}", "Loaded: {name}"))
                    .size(11.0)
                    .color(palette.text_secondary),
            );
        }

        ui.add_space(8.0);
        // Dimming slider (0 - 60%)
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(crate::i18n::tr("背景调暗", "Dim backdrop"))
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
        if glass_ui::slider(ui, &mut appearance.dim_percent, 0.0..=60.0, palette).changed() {
            actions.push(AppearanceAction::BackgroundChanged);
        }

        ui.add_space(4.0);
        // Gaussian blur slider (0 - 16 px)
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(crate::i18n::tr("高斯模糊", "Gaussian blur"))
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
        if glass_ui::slider(ui, &mut appearance.blur_px, 0.0..=16.0, palette).changed() {
            actions.push(AppearanceAction::BackgroundChanged);
        }

        ui.add_space(6.0);
        // UI tone override (Auto / Dark / Light)
        ui.label(
            RichText::new(crate::i18n::tr("界面色调", "Interface tone"))
                .size(12.0)
                .color(palette.text_secondary),
        );
        ui.add_space(4.0);
        let tones = [
            (UiTone::Auto, crate::i18n::tr("自动", "Auto")),
            (UiTone::Light, crate::i18n::tr("浅色", "Light")),
            (UiTone::Dark, crate::i18n::tr("深色", "Dark")),
        ];
        let current = tones
            .iter()
            .position(|(t, _)| *t == appearance.ui_tone)
            .unwrap_or(0);
        let segs: Vec<Seg<'_>> = tones.iter().map(|(_, l)| Seg::text(l)).collect();
        if let Some(i) =
            glass_ui::segmented(ui, "yejian_ui_tone", &segs, current, palette, 30.0, true)
        {
            appearance.ui_tone = tones[i].0;
        }

        ui.add_space(8.0);
        ui.label(
            RichText::new(crate::i18n::tr("界面语言", "Language"))
                .size(12.0)
                .color(palette.text_secondary),
        );
        ui.add_space(4.0);
        let langs = [
            (crate::i18n::Lang::Zh, "简体中文"),
            (crate::i18n::Lang::En, "English"),
        ];
        let current = langs
            .iter()
            .position(|(l, _)| *l == appearance.language)
            .unwrap_or(0);
        let segs: Vec<Seg<'_>> = langs.iter().map(|(_, l)| Seg::text(l)).collect();
        if let Some(i) =
            glass_ui::segmented(ui, "yejian_ui_lang", &segs, current, palette, 30.0, true)
            && langs[i].0 != appearance.language
        {
            appearance.language = langs[i].0;
            actions.push(AppearanceAction::InterfaceChanged);
        }

        ui.add_space(6.0);
        if glass_ui::switch_row(
            ui,
            &mut appearance.script_subtitle,
            RichText::new(crate::i18n::tr("品牌花体英文", "Script subtitle in brand"))
                .size(12.0)
                .color(palette.text_secondary),
            palette,
        )
        .on_hover_text(crate::i18n::tr(
            "左上角「页间」下方的花体 PDF Reader",
            "The script “PDF Reader” under 页间 in the top-left capsule",
        ))
        .changed()
        {
            actions.push(AppearanceAction::InterfaceChanged);
        }
    });
}

fn show_paper_inks_tab(
    ui: &mut Ui,
    appearance: &mut AppearanceState,
    palette: &YejianPalette,
    actions: &mut Vec<AppearanceAction>,
) {
    // Quick Smart Image Preservation pill right at the top so dark-mode readers see it immediately!
    crate::glass_ui::section(ui, palette, Margin::symmetric(10, 7), |ui| {
        ui.horizontal(|ui| {
            let (ir, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
            paint_icon(ui.painter(), ir, IconKind::Sparkles, palette.accent_warm);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.label(
                    RichText::new(crate::i18n::tr("智能保图", "Smart images"))
                        .size(12.5)
                        .strong()
                        .color(palette.text_primary),
                );
                ui.label(
                    RichText::new(crate::i18n::tr(
                        "保护图表与照片原色",
                        "Keep charts and photos in true color",
                    ))
                    .size(11.0)
                    .color(palette.text_secondary),
                );
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if glass_ui::switch(ui, &mut appearance.preserve_images, palette).changed() {
                    actions.push(AppearanceAction::ThemeChanged);
                }
            });
        });
    });

    ui.add_space(10.0);
    section_header(
        ui,
        crate::i18n::tr("页面纸墨", "Page inks"),
        "15 PRESETS",
        palette,
    );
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
                    paint_card_shadow(ui, rect, palette);
                    ui.painter()
                        .rect_filled(rect, CornerRadius::same(10), paper_c);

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
                        ui.painter().add(
                            Glass::new(Surface::Lens, false)
                                .radius(7.5)
                                .tint(YEJIAN_SEAL_BG)
                                .elevation(0.5)
                                .shape(
                                    ui.ctx(),
                                    Rect::from_center_size(badge_c, Vec2::splat(15.0)),
                                ),
                        );
                        ui.painter().text(
                            badge_c,
                            Align2::CENTER_CENTER,
                            "彩",
                            FontId::proportional(9.0),
                            Color32::WHITE,
                        );
                    }

                    paint_selection_ring(ui, rect, is_selected, resp.hovered(), palette);

                    ui.add_space(3.0);
                    ui.label(
                        RichText::new(crate::i18n::tr(preset.name_zh, preset.name_en))
                            .size(11.5)
                            .color(if is_selected {
                                palette.text_primary
                            } else {
                                palette.text_secondary
                            }),
                    );

                    let (desc, caveat) = if crate::i18n::is_en() {
                        (preset.description_en, preset.caveat_en)
                    } else {
                        (preset.description_zh, preset.caveat_zh)
                    };
                    let tip = match caveat {
                        Some(cav) => format!("{desc}\n{cav}"),
                        None => desc.to_string(),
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
    section_header(
        ui,
        crate::i18n::tr("自定义纸墨", "Custom ink"),
        "CUSTOM",
        palette,
    );
    ui.add_space(6.0);

    // Large custom Aa preview banner (exact Yejian style)
    let mut paper_c = hex_to_color32(&appearance.custom_paper_hex);
    let mut ink_c = hex_to_color32(&appearance.custom_ink_hex);

    let (prev_rect, prev_resp) =
        ui.allocate_exact_size(vec2(ui.available_width() - 4.0, 68.0), Sense::click());
    paint_card_shadow(ui, prev_rect, palette);
    ui.painter()
        .rect_filled(prev_rect, CornerRadius::same(12), paper_c);
    ui.painter().text(
        pos2(prev_rect.left() + 14.0, prev_rect.top() + 10.0),
        Align2::LEFT_TOP,
        crate::i18n::tr("Aa  静心阅读", "Aa  Quiet reading"),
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
    paint_selection_ring(
        ui,
        prev_rect,
        appearance.paper_ink.is_custom,
        prev_resp.hovered(),
        palette,
    );

    ui.add_space(6.0);
    let mut custom_changed = prev_resp.clicked();

    ui.horizontal(|ui| {
        ui.label(
            RichText::new(crate::i18n::tr("纸张", "Paper"))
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
            RichText::new(crate::i18n::tr("文字", "Text"))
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
    section_header(
        ui,
        crate::i18n::tr("超清渲染状态", "High-DPI rendering"),
        "RETINA PIPELINE",
        palette,
    );
    ui.add_space(6.0);

    crate::glass_ui::section(ui, palette, Margin::same(10), |ui| {
        ui.label(
            RichText::new(crate::trf!(
                "渲染引擎：{} · DPR {:.2}×",
                "Engine: {} · DPR {:.2}×",
                backend_name,
                ppp
            ))
            .size(12.0)
            .strong()
            .color(palette.text_primary),
        );
        ui.add_space(2.0);
        let mode_str = if tiled_active {
            crate::i18n::tr("渲染模式 · 1024×1024 分块", "Mode · 1024×1024 tiles")
        } else {
            crate::i18n::tr(
                "模式：1:1 物理像素直出（零二次缩放模糊）",
                "Mode: 1:1 physical pixels (no resampling blur)",
            )
        };
        ui.label(RichText::new(mode_str).size(11.5).color(palette.success));
        if page_phys_px[0] > 0 {
            ui.label(
                RichText::new(crate::trf!(
                    "当前页物理分辨率：{} × {} px",
                    "Current page resolution: {} × {} px",
                    page_phys_px[0],
                    page_phys_px[1]
                ))
                .size(11.0)
                .color(palette.text_secondary),
            );
        }
    });

    ui.add_space(12.0);
    section_header(
        ui,
        crate::i18n::tr("智能保图与图表护眼", "Smart images & gentle charts"),
        "SMART IMAGES",
        palette,
    );
    ui.add_space(6.0);

    crate::glass_ui::section(ui, palette, Margin::same(10), |ui| {
        if glass_ui::switch_row(
            ui,
            &mut appearance.preserve_images,
            RichText::new(crate::i18n::tr(
                "智能保图模式 (Preserve Images)",
                "Preserve images",
            ))
            .size(12.5),
            palette,
        )
        .changed()
        {
            actions.push(AppearanceAction::ThemeChanged);
        }
        ui.label(
                RichText::new(crate::i18n::tr("深色或双色主题下，自动检测嵌入插图与照片区域并保留原始色彩，文字与公式保持线性光锐利笔划。", "On dark or duotone themes, embedded figures and photos are detected and kept in their original colors, while text and formulas stay crisp."))
                    .size(11.0)
                    .color(palette.text_secondary),
            );

        ui.add_space(8.0);
        ui.add_enabled_ui(appearance.preserve_images, |ui| {
            if glass_ui::switch_row(
                ui,
                &mut appearance.smart_diagram_adaptive,
                RichText::new(crate::i18n::tr("图表白底柔和融合 (Adaptive Diagram)", "Adaptive diagrams")).size(12.5),
                palette,
            )
            .changed()
            {
                actions.push(AppearanceAction::ThemeChanged);
            }
            ui.label(
                RichText::new(
                    crate::i18n::tr("柔化论文折线图/柱状图的纯白底色以融入深色纸面，同时完整保留彩色数据线条。", "Softens the white backgrounds of line and bar charts so they blend into dark paper, while keeping colored data lines intact."),
                )
                .size(11.0)
                .color(palette.text_secondary),
            );
        });
    });

    ui.add_space(12.0);
    section_header(
        ui,
        crate::i18n::tr("字迹锐度与对比调节", "Text sharpness & contrast"),
        "CLARITY TUNING",
        palette,
    );
    ui.add_space(6.0);

    crate::glass_ui::section(ui, palette, Margin::same(10), |ui| {
        if clarity_slider(
            ui,
            crate::i18n::tr("对比度 (Contrast)", "Contrast"),
            &mut appearance.contrast,
            0.70..=1.50,
            palette,
        ) {
            actions.push(AppearanceAction::ThemeChanged);
        }
        ui.add_space(6.0);
        if clarity_slider(
            ui,
            crate::i18n::tr("伽马曲线 (Gamma)", "Gamma"),
            &mut appearance.gamma,
            0.70..=1.40,
            palette,
        ) {
            actions.push(AppearanceAction::ThemeChanged);
        }
        ui.add_space(6.0);
        if clarity_slider(
            ui,
            crate::i18n::tr("边缘锐化 (Sharpen)", "Sharpen"),
            &mut appearance.sharpen,
            0.00..=1.00,
            palette,
        ) {
            actions.push(AppearanceAction::ThemeChanged);
        }

        ui.add_space(8.0);
        if glass_ui::button(
            ui,
            crate::i18n::tr("重置清晰度参数", "Reset clarity"),
            false,
            palette,
        )
        .clicked()
        {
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
    glass_ui::slider(ui, value, range, palette).changed()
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

/// Soft lift under a swatch or preview card.
fn paint_card_shadow(ui: &Ui, rect: Rect, palette: &YejianPalette) {
    ui.painter().add(
        egui::Shadow {
            offset: [0, 3],
            blur: 10,
            spread: 0,
            color: Color32::from_black_alpha(if palette.is_dark { 110 } else { 30 }),
        }
        .as_shape(rect, CornerRadius::same(10)),
    );
}

/// Selection ring for swatch cards: an accent ring with a soft halo; a hairline otherwise.
fn paint_selection_ring(
    ui: &Ui,
    rect: Rect,
    selected: bool,
    hovered: bool,
    palette: &YejianPalette,
) {
    if selected {
        ui.painter().rect_stroke(
            rect.expand(3.0),
            CornerRadius::same(13),
            Stroke::new(3.0, palette.accent.gamma_multiply(0.28)),
            StrokeKind::Outside,
        );
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(10),
            Stroke::new(2.0, palette.accent),
            StrokeKind::Inside,
        );
    } else {
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(10),
            Stroke::new(
                1.0,
                if hovered {
                    palette.text_secondary
                } else {
                    palette.border_subtle
                },
            ),
            StrokeKind::Inside,
        );
    }
}
