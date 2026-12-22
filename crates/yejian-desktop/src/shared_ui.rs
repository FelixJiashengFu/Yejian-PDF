//! Cross-platform Liquid Glass UI dialogs, alert banners, and small rendering helpers
//! shared between `yejian-desktop` and `yejian-web` via `#[path]`.

use eframe::egui::{
    self, Align2, ColorImage, CornerRadius, Margin, Rect, RichText, Sense, Stroke, StrokeKind,
    TextureHandle, TextureOptions, Vec2, vec2,
};

use crate::glass::Surface;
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
}
