//! Local illustrations are decoded lazily, then kept as GPU textures in the egui context.
//! The web reader shares these bytes. No network request or user file access is needed.
use super::{YejianPalette, kai};
use crate::{
    glass::Surface,
    glass_ui,
    i18n::tr,
    icons::{IconKind, draw_yejian_seal},
};
use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Margin, Rect, Sense, TextureHandle, Ui, pos2, vec2,
};

pub enum Panorama {
    Lake,
    Dawn,
    Aurora,
    WindowDay,
    WindowNight,
}

impl Panorama {
    pub fn paint(&self, ui: &Ui, rect: Rect, corners: CornerRadius, tint: Color32) {
        if !ui.is_rect_visible(rect) || !rect.is_positive() {
            return;
        }
        let (name, bytes): (&str, &[u8]) = match self {
            Self::Lake => ("yejian-lake", include_bytes!("../../assets/art/lake.webp")),
            Self::WindowDay => ("wing-day", include_bytes!("../../assets/art/wing-day.webp")),
            Self::WindowNight => (
                "wing-night",
                include_bytes!("../../assets/art/wing-night.webp"),
            ),
            Self::Dawn => ("yejian-dawn", include_bytes!("../../assets/art/dawn.webp")),
            Self::Aurora => (
                "yejian-aurora",
                include_bytes!("../../assets/art/aurora.webp"),
            ),
        };
        let ctx = ui.ctx();
        let id = egui::Id::unique(name);
        let cached = ctx.data_mut(|d| d.get_temp::<TextureHandle>(id));
        let texture = cached.unwrap_or_else(|| {
            let rgba = image::load_from_memory(bytes)
                .expect("bundled panorama")
                .to_rgba8();
            let pixels = egui::ColorImage::from_rgba_unmultiplied(
                [rgba.width() as usize, rgba.height() as usize],
                rgba.as_raw(),
            );
            let t = ctx.load_texture(name, pixels, egui::TextureOptions::LINEAR);
            ctx.data_mut(|d| d.insert_temp(id, t.clone()));
            t
        });
        let ratio = rect.aspect_ratio() / texture.aspect_ratio();
        let crop = vec2(ratio.min(1.0), (1.0 / ratio).min(1.0));
        let uv = Rect::from_center_size(pos2(0.5, 0.48 + 0.02 * crop.y), crop);
        egui::Image::new(&texture)
            .uv(uv)
            .tint(tint)
            .corner_radius(corners)
            .paint_at(ui, rect);
    }
}

#[derive(PartialEq, Eq)]
pub enum StartAction {
    Open,
    Sample,
    Pet,
    Flight,
}

/// Frontispiece and commands shared by the desktop shelf and the browser start screen.
pub fn frontispiece(ui: &mut Ui, width: f32, palette: &YejianPalette) -> Option<StartAction> {
    let mut action = None;
    let narrow = width < 486.0;
    let pad = if narrow { 10 } else { 16 };
    glass_ui::card(
        ui,
        palette.glass(Surface::Panel).radius(25.0).cover(0.92),
        Margin::same(pad),
        |ui| {
            let w = width - 2.0 * pad as f32;
            ui.set_width(w);
            let (rect, hero_resp) =
                ui.allocate_exact_size(vec2(w, (w / 3.0).max(104.0)), Sense::hover());
            let tint = if palette.is_dark {
                Color32::from_rgb(64, 94, 117)
            } else {
                Color32::WHITE
            };
            Panorama::Lake.paint(ui, rect, CornerRadius::same(14), tint);
            let ink = if palette.is_dark {
                Color32::from_rgb(255, 243, 216)
            } else {
                Color32::from_rgb(24, 58, 59)
            };
            let k = (w / 720.0).clamp(0.39, 1.15);
            let left = rect.left() + 44.0 * k;
            let mid = rect.center().y;
            let p = ui.painter();
            p.text(
                pos2(left, mid - 55.0 * k),
                Align2::LEFT_CENTER,
                "Y E J I A N    P D F",
                FontId::proportional((11.0 * k).max(8.0)),
                ink,
            );
            let title = p.text(
                pos2(left - 3.0 * k, mid),
                Align2::LEFT_CENTER,
                "页间",
                kai(62.0 * k),
                ink,
            );
            draw_yejian_seal(
                p,
                Rect::from_min_size(
                    pos2(title.right() + 10.0 * k, mid - 5.0 * k),
                    vec2(24.0, 24.0) * k,
                ),
            );
            let tagline = tr("把时间还给文字", "Time for the written word");
            p.text(
                pos2(left, mid + 53.0 * k),
                Align2::LEFT_CENTER,
                tagline,
                kai((18.0 * k).max(10.0)),
                ink,
            );
            let heading = tr(
                "页间 PDF — 把时间还给文字",
                "Yejian PDF — Time for the written word",
            );
            hero_resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Heading, true, heading));
            ui.ctx().accesskit_node_builder(hero_resp.id, |b| {
                b.set_level(1);
            });
            ui.add_space(if narrow { 4.0 } else { 10.0 });
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = if narrow { 5.0 } else { 10.0 };
                let h = if narrow { 33.0 } else { 39.0 };
                if glass_ui::chip(
                    ui,
                    Some(IconKind::OpenFolder),
                    tr("打开文件", "Open file"),
                    true,
                    palette,
                    h,
                )
                .on_hover_text(crate::i18n::shortcut("O"))
                .clicked()
                {
                    action = Some(StartAction::Open);
                }
                if glass_ui::chip(
                    ui,
                    (!narrow).then_some(IconKind::DualPage),
                    tr("阅读示例", "Sample"),
                    false,
                    palette,
                    h,
                )
                .clicked()
                {
                    action = Some(StartAction::Sample);
                }
                if glass_ui::chip(
                    ui,
                    (!narrow).then_some(IconKind::Sparkles),
                    tr("宠物花园", "Pet garden"),
                    false,
                    palette,
                    h,
                )
                .clicked()
                {
                    action = Some(StartAction::Pet);
                }
                let mut flight = |ui: &mut Ui| {
                    if glass_ui::chip(
                        ui,
                        Some(IconKind::Airplane),
                        tr("专注飞行", "Focus Flight"),
                        false,
                        palette,
                        h,
                    )
                    .on_hover_text(tr("规划一段阅读航程 (G)", "Plan a reading session (G)"))
                    .clicked()
                    {
                        action = Some(StartAction::Flight);
                    }
                };
                if width < 650.0 {
                    flight(ui);
                } else {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), flight);
                }
            });
        },
    );
    action
}
