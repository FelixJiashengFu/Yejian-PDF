//! Right Appearance Studio Drawer (`B`):
//! - 24 Reading Backgrounds (4 groups × 6) with real procedural swatches + custom local image
//!   with real Gaussian blur (0–16px), dim (0–60%), and auto/dark/light UI tone
//! - 15 Paper-Ink Themes in 3-column `Aa` miniature page cards + custom paper/ink pickers & hex
//! - Clarity & Smart Image Controls: Smart Image Preservation (`preserve_images`), Adaptive
//!   Diagram, Contrast (0.7–1.5), Gamma (0.7–1.4), Sharpen (0.0–1.0).

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Margin, Rect, RichText, Sense, Stroke, StrokeKind,
    Ui, Vec2, pos2, vec2,
};
use yejian_core::{
    BACKGROUNDS, BackgroundGroup, PAPER_INKS, PaperInkMode, UiTone, recommend_themes,
    resolve_paper_ink,
};

use crate::glass_ui::{self, Seg};
use crate::i18n::tr;
use crate::icons::{IconKind, paint_icon};
use crate::state::{
    AppearanceState, AppearanceTab, BgGroupFilter, InterfacePreferences, SwatchTextureMap,
};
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
    interface: &mut InterfacePreferences,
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

    ui.horizontal(|ui| {
        ui.label(
            RichText::new(tr("阅读外观", "Appearance"))
                .size(18.0)
                .strong()
                .color(palette.text_primary),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if glass_ui::close_button(
                ui,
                tr("关闭外观面板 (B)", "Close appearance panel (B)"),
                palette,
            )
            .clicked()
            {
                actions.push(AppearanceAction::Close);
            }
            crate::icons::github_star_button(ui, palette);
        });
    });
    ui.add_space(4.0);

    // Glass segmented tabs: 背景 24 | 纸墨 15 | 清晰 | 界面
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
        (
            AppearanceTab::Interface,
            Seg::text(crate::i18n::tr("界面", "Interface")),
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
        32.0,
        true,
    ) {
        *active_tab = tabs[i].0;
    }
    ui.add_space(10.0);

    // Scrollable main body reserving space for sticky footer
    let body_h = (ui.available_height() - 54.0).max(70.0);
    egui::ScrollArea::vertical()
        .id_salt((
            "yejian_appearance_scroll",
            *active_tab as u8,
            *bg_filter as u8,
        ))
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
                AppearanceTab::Interface => {
                    show_interface_tab(ui, interface, palette, &mut actions);
                }
            }
            ui.add_space(12.0);
        });

    // Sticky summary with a live paper and ink sample.
    glass_ui::hdivider(ui, palette);
    ui.add_space(3.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let (sample, _) = ui.allocate_exact_size(vec2(32.0, 26.0), Sense::hover());
        let paper = &appearance.paper_ink;
        ui.painter()
            .rect_filled(sample, 6, hex_to_color32(&paper.paper.hex));
        ui.painter().rect_stroke(
            sample,
            6,
            Stroke::new(1.0, palette.border_subtle),
            StrokeKind::Inside,
        );
        ui.painter().text(
            sample.center(),
            Align2::CENTER_CENTER,
            "Aa",
            crate::style::kai(15.0),
            hex_to_color32(&paper.ink.hex),
        );
        let summary = format!(
            "{}  /  {}",
            appearance.background_display_name(),
            if crate::i18n::is_en() {
                &paper.name_en
            } else {
                &paper.name_zh
            }
        );
        ui.allocate_ui(vec2(ui.available_width() - 88.0, 26.0), |ui| {
            ui.add(
                egui::Label::new(
                    RichText::new(&summary)
                        .size(12.0)
                        .color(palette.text_primary),
                )
                .truncate(),
            )
            .on_hover_text(summary);
        });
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
    let gap = 10.0f32;
    let card_w = ((ui.available_width() - gap * (cols as f32 - 1.0) - 4.0) / cols as f32).max(72.0);
    let swatch_h = card_w * 0.62;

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
                        egui::Image::from_texture(tex)
                            .corner_radius(9)
                            .paint_at(ui, rect.shrink(0.5));
                    }
                    paint_selection_ring(
                        ui,
                        rect,
                        is_selected,
                        resp.hovered() || resp.has_focus(),
                        palette,
                    );
                    let label = tr(preset.name_zh, preset.name_en);
                    let caption = swatch_caption(ui, label, is_selected, palette);
                    let resp = resp.union(caption);
                    resp.widget_info(|| {
                        egui::WidgetInfo::selected(egui::Role::Button, true, is_selected, label)
                    });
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
    });
}

fn show_interface_tab(
    ui: &mut Ui,
    interface: &mut InterfacePreferences,
    palette: &YejianPalette,
    actions: &mut Vec<AppearanceAction>,
) {
    // 1. Interface tone (Auto / Light / Dark)
    crate::glass_ui::section(ui, palette, Margin::same(12), |ui| {
        ui.label(
            RichText::new(crate::i18n::tr("界面色调", "Interface tone"))
                .size(12.5)
                .strong()
                .color(palette.text_primary),
        );
        ui.add_space(6.0);
        let tones = [
            (UiTone::Auto, crate::i18n::tr("自动", "Auto")),
            (UiTone::Light, crate::i18n::tr("浅色", "Light")),
            (UiTone::Dark, crate::i18n::tr("深色", "Dark")),
        ];
        let current = tones
            .iter()
            .position(|(t, _)| *t == interface.ui_tone)
            .unwrap_or(0);
        let segs: Vec<Seg<'_>> = tones.iter().map(|(_, l)| Seg::text(l)).collect();
        if let Some(i) =
            glass_ui::segmented(ui, "yejian_ui_tone", &segs, current, palette, 30.0, true)
            && tones[i].0 != interface.ui_tone
        {
            interface.ui_tone = tones[i].0;
            actions.push(AppearanceAction::InterfaceChanged);
        }
    });

    ui.add_space(10.0);

    // 2. Language (简体中文 / English)
    crate::glass_ui::section(ui, palette, Margin::same(12), |ui| {
        ui.label(
            RichText::new(crate::i18n::tr("界面语言", "Language"))
                .size(12.5)
                .strong()
                .color(palette.text_primary),
        );
        ui.add_space(6.0);
        let langs = [
            (crate::i18n::Lang::Zh, "简体中文"),
            (crate::i18n::Lang::En, "English"),
        ];
        let current = langs
            .iter()
            .position(|(l, _)| *l == interface.language)
            .unwrap_or(0);
        let segs: Vec<Seg<'_>> = langs.iter().map(|(_, l)| Seg::text(l)).collect();
        if let Some(i) =
            glass_ui::segmented(ui, "yejian_ui_lang", &segs, current, palette, 30.0, true)
            && langs[i].0 != interface.language
        {
            interface.language = langs[i].0;
            actions.push(AppearanceAction::InterfaceChanged);
        }
    });

    ui.add_space(10.0);

    // 3. Interface scale (100% / 125% / 150% / 200%)
    crate::glass_ui::section(ui, palette, Margin::same(12), |ui| {
        ui.label(
            RichText::new(crate::i18n::tr("界面缩放", "Interface scale"))
                .size(12.5)
                .strong()
                .color(palette.text_primary),
        );
        ui.add_space(6.0);
        let scale_cur = crate::state::UI_SCALE_OPTIONS
            .iter()
            .enumerate()
            .min_by(|(_, (a, _)), (_, (b, _))| {
                (interface.ui_scale - a)
                    .abs()
                    .total_cmp(&(interface.ui_scale - b).abs())
            })
            .map(|(i, _)| i)
            .unwrap_or(0);
        let scale_segs: Vec<Seg<'_>> = crate::state::UI_SCALE_OPTIONS
            .iter()
            .map(|(_, l)| Seg::text(l))
            .collect();
        if let Some(i) = glass_ui::segmented(
            ui,
            "yejian_ui_scale",
            &scale_segs,
            scale_cur,
            palette,
            30.0,
            true,
        ) {
            let next = crate::state::clamp_ui_scale(crate::state::UI_SCALE_OPTIONS[i].0);
            if (next - interface.ui_scale).abs() > f32::EPSILON {
                interface.ui_scale = next;
                actions.push(AppearanceAction::InterfaceChanged);
            }
        }
    });

    ui.add_space(10.0);

    // 4. Script subtitle in brand
    crate::glass_ui::section(ui, palette, Margin::same(12), |ui| {
        if glass_ui::switch_row(
            ui,
            &mut interface.script_subtitle,
            RichText::new(crate::i18n::tr("品牌花体英文", "Script subtitle in brand"))
                .size(12.5)
                .color(palette.text_primary),
            palette,
        )
        .on_hover_text(crate::i18n::tr(
            "左上角「页间」旁的花体 Yejian",
            "The script “Yejian” beside 页间 in the top-left capsule",
        ))
        .changed()
        {
            actions.push(AppearanceAction::InterfaceChanged);
        }
    });

    ui.add_space(10.0);

    // 4. Single-key shortcuts (WCAG 2.2 SC 2.1.4)
    crate::glass_ui::section(ui, palette, Margin::same(12), |ui| {
        if glass_ui::switch_row(
            ui,
            &mut interface.single_key_shortcuts,
            RichText::new(crate::i18n::tr("单键快捷键", "Single-key shortcuts"))
                .size(12.5)
                .color(palette.text_primary),
            palette,
        )
        .on_hover_text(crate::i18n::tr(
            "关闭后停用单字符快捷键（P / B / T / D / F / R / G / + / - / 0），改用 Alt+Shift 组合键，避免语音输入误触",
            "When off, bare character shortcuts (P / B / T / D / F / R / G / + / - / 0) are disabled; use Alt+Shift chords instead",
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
                        "Keep original colors",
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
        palette,
    );
    ui.add_space(6.0);

    // Sample the actual page and foreground colors using a miniature title and text.
    let cols = 3usize;
    let gap = 10.0f32;
    let card_w = ((ui.available_width() - gap * (cols as f32 - 1.0) - 4.0) / cols as f32).max(74.0);
    let card_h = (card_w * 0.65).clamp(56.0, 68.0);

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

                    ui.painter().text(
                        pos2(rect.left() + 10.0, rect.top() + 6.0),
                        Align2::LEFT_TOP,
                        "Aa",
                        crate::style::kai(22.0),
                        ink_c,
                    );
                    for (i, length) in [1.0, 0.74, 0.55].iter().enumerate() {
                        let y = rect.bottom() - 20.0 + i as f32 * 5.0;
                        ui.painter().line_segment(
                            [
                                pos2(rect.left() + 10.0, y),
                                pos2(rect.left() + 10.0 + (rect.width() - 22.0) * length, y),
                            ],
                            Stroke::new(1.4, ink_c.linear_multiply(0.45 - i as f32 * 0.09)),
                        );
                    }
                    // "Night Color" keeps color illustrations. Its little seal sits
                    // away from the selection mark and works in either language.
                    if preset.mode == PaperInkMode::NightColor {
                        let badge = Rect::from_center_size(
                            rect.right_bottom() - vec2(13.0, 12.0),
                            Vec2::splat(15.0),
                        );
                        ui.painter().rect_filled(badge, 4, YEJIAN_SEAL_BG);
                        ui.painter().text(
                            badge.center(),
                            Align2::CENTER_CENTER,
                            tr("彩", "C"),
                            FontId::proportional(10.0),
                            Color32::WHITE,
                        );
                    }

                    paint_selection_ring(
                        ui,
                        rect,
                        is_selected,
                        resp.hovered() || resp.has_focus(),
                        palette,
                    );

                    let label = tr(preset.name_zh, preset.name_en);
                    let caption = swatch_caption(ui, label, is_selected, palette);
                    let resp = resp.union(caption);
                    resp.widget_info(|| {
                        egui::WidgetInfo::selected(egui::Role::Button, true, is_selected, label)
                    });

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
        palette,
    );
    ui.add_space(6.0);

    // Never slice raw user input. While editing, preview valid shorthand colors
    // and fall back to the current theme for incomplete hex values.
    let preview = |text: &str, fallback: &str| {
        yejian_core::normalize_hex_color(text)
            .map(|c| hex_to_color32(&c.hex))
            .unwrap_or_else(|_| hex_to_color32(fallback))
    };
    let mut paper_c = preview(
        &appearance.custom_paper_hex,
        &appearance.paper_ink.paper.hex,
    );
    let mut ink_c = preview(&appearance.custom_ink_hex, &appearance.paper_ink.ink.hex);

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

    ui.columns(2, |columns| {
        for (col, label, color, hex) in [
            (
                0,
                tr("纸张", "Paper"),
                &mut paper_c,
                &mut appearance.custom_paper_hex,
            ),
            (
                1,
                tr("文字", "Ink"),
                &mut ink_c,
                &mut appearance.custom_ink_hex,
            ),
        ] {
            let ui = &mut columns[col];
            ui.label(
                RichText::new(label)
                    .size(12.0)
                    .color(palette.text_secondary),
            );
            ui.horizontal(|ui| {
                if ui.color_edit_button_srgba(color).changed() {
                    *hex = color32_to_hex(*color);
                    custom_changed = true;
                }
                let edit = ui.add(
                    egui::TextEdit::singleline(hex)
                        .desired_width(68.0)
                        .font(egui::TextStyle::Monospace),
                );
                if edit.lost_focus()
                    || edit.changed() && hex.trim().trim_start_matches('#').len() == 6
                {
                    custom_changed = true;
                }
            });
        }
    });
    match (
        yejian_core::normalize_hex_color(&appearance.custom_paper_hex),
        yejian_core::normalize_hex_color(&appearance.custom_ink_hex),
    ) {
        (Ok(paper), Ok(ink)) => {
            let contrast = contrast_ratio(hex_to_color32(&paper.hex), hex_to_color32(&ink.hex));
            let hint = if contrast < 4.5 {
                crate::trf!(
                    "对比度 {contrast:.1}∶1，建议拉开纸墨明暗差。",
                    "Contrast {contrast:.1}∶1 · Try a lighter or darker ink."
                )
            } else {
                crate::trf!(
                    "纸墨对比度 {contrast:.1}∶1",
                    "Paper and ink contrast {contrast:.1}∶1"
                )
            };
            ui.label(RichText::new(hint).size(12.0).color(if contrast < 4.5 {
                palette.accent_warm
            } else {
                palette.text_secondary
            }));
            if custom_changed
                && let Ok(resolved) =
                    resolve_paper_ink(Some("custom"), Some(&paper.hex), Some(&ink.hex))
            {
                appearance.paper_ink = resolved;
                actions.push(AppearanceAction::ThemeChanged);
            }
        }
        _ => {
            ui.label(
                RichText::new(tr(
                    "请输入有效的颜色，如 #FAF3E0。",
                    "Use a valid color such as #FAF3E0.",
                ))
                .size(12.0)
                .color(palette.danger),
            );
        }
    }
}

fn contrast_ratio(a: Color32, b: Color32) -> f32 {
    let luminance = |color: Color32| {
        let linear = |v: u8| {
            let c = v as f32 / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(color.r()) + 0.7152 * linear(color.g()) + 0.0722 * linear(color.b())
    };
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn swatch_caption(
    ui: &mut Ui,
    label: &str,
    selected: bool,
    palette: &YejianPalette,
) -> egui::Response {
    ui.vertical_centered(|ui| {
        let text = RichText::new(label).size(11.5).color(if selected {
            palette.accent
        } else {
            palette.text_secondary
        });
        ui.add(egui::Label::new(text).sense(Sense::click()).truncate())
    })
    .inner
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
        crate::i18n::tr("画面清晰度", "Display clarity"),
        palette,
    );
    ui.add_space(6.0);

    crate::glass_ui::section(ui, palette, Margin::same(10), |ui| {
        ui.label(
            RichText::new(crate::i18n::tr("高清晰度本机渲染", "Crisp local rendering"))
                .size(12.0)
                .strong()
                .color(palette.text_primary),
        );
        ui.add_space(2.0);
        let summary = if tiled_active {
            crate::i18n::tr(
                "高倍率放大中，画面按区域清晰加载",
                "Zoomed in closely — rendering crisp regions on demand",
            )
        } else {
            crate::i18n::tr(
                "页面按屏幕原生清晰度本机渲染",
                "Pages render locally at native display sharpness",
            )
        };
        ui.label(RichText::new(summary).size(11.5).color(palette.success));
        ui.add_space(6.0);
        egui::CollapsingHeader::new(
            RichText::new(crate::i18n::tr("技术详情", "Technical details"))
                .size(11.0)
                .color(palette.text_secondary),
        )
        .id_salt("yejian_clarity_technical_details")
        .default_open(false)
        .show(ui, |ui| {
            ui.label(
                RichText::new(crate::trf!(
                    "渲染引擎：{} · 显示缩放 {:.2}×",
                    "Engine: {} · Display scale {:.2}×",
                    backend_name,
                    ppp
                ))
                .size(11.0)
                .color(palette.text_secondary),
            );
            let mode_detail = if tiled_active {
                crate::i18n::tr("渲染模式：1024×1024 分块", "Mode: 1024×1024 tiled")
            } else {
                crate::i18n::tr("渲染模式：1:1 物理像素", "Mode: 1:1 physical pixels")
            };
            ui.label(
                RichText::new(mode_detail)
                    .size(11.0)
                    .color(palette.text_secondary),
            );
            if page_phys_px[0] > 0 {
                ui.label(
                    RichText::new(crate::trf!(
                        "当前页像素尺寸：{} × {} px",
                        "Page dimensions: {} × {} px",
                        page_phys_px[0],
                        page_phys_px[1]
                    ))
                    .size(11.0)
                    .color(palette.text_secondary),
                );
            }
        });
    });

    ui.add_space(12.0);
    section_header(
        ui,
        crate::i18n::tr("智能保图与图表护眼", "Smart images & gentle charts"),
        palette,
    );
    ui.add_space(6.0);

    crate::glass_ui::section(ui, palette, Margin::same(10), |ui| {
        if glass_ui::switch_row(
            ui,
            &mut appearance.preserve_images,
            RichText::new(crate::i18n::tr("保留插图原色", "Preserve images")).size(12.5),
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
                RichText::new(crate::i18n::tr("柔化图表白底", "Adaptive diagrams")).size(12.5),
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
        palette,
    );
    ui.add_space(6.0);

    crate::glass_ui::section(ui, palette, Margin::same(10), |ui| {
        if clarity_slider(
            ui,
            crate::i18n::tr("对比度", "Contrast"),
            &mut appearance.contrast,
            0.70..=1.50,
            palette,
        ) {
            actions.push(AppearanceAction::ThemeChanged);
        }
        ui.add_space(6.0);
        if clarity_slider(
            ui,
            crate::i18n::tr("伽马曲线", "Gamma"),
            &mut appearance.gamma,
            0.70..=1.40,
            palette,
        ) {
            actions.push(AppearanceAction::ThemeChanged);
        }
        ui.add_space(6.0);
        if clarity_slider(
            ui,
            crate::i18n::tr("边缘锐化", "Sharpen"),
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
    let default = if *range.start() == 0.0 { 0.0 } else { 1.0 };
    let slider = glass_ui::slider(ui, value, range, palette)
        .on_hover_text(tr("双击恢复默认值", "Double-click to reset"));
    if slider.double_clicked() {
        *value = default;
        true
    } else {
        slider.changed()
    }
}

fn section_header(ui: &mut Ui, title: &str, palette: &YejianPalette) {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(title)
                .size(12.5)
                .strong()
                .color(palette.text_primary),
        );
        glass_ui::hdivider(ui, palette);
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
        let center = rect.right_top() + vec2(-13.0, 13.0);
        ui.painter().circle_filled(center, 8.0, palette.accent);
        ui.painter().add(egui::Shape::line(
            vec![
                center + vec2(-3.4, 0.0),
                center + vec2(-0.8, 2.5),
                center + vec2(3.8, -2.7),
            ],
            Stroke::new(1.7, palette.accent_fg),
        ));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paper_ink_contrast_is_symmetric_and_bounded() {
        let (white, black) = (Color32::WHITE, Color32::BLACK);
        assert!((contrast_ratio(white, black) - 21.0).abs() < 0.001);
        assert_eq!(contrast_ratio(black, white), contrast_ratio(white, black));
        assert_eq!(contrast_ratio(white, white), 1.0);
    }
}
