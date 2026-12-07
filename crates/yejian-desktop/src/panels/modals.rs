//! Encrypted PDF password modal (never bypasses encryption) and non-blocking toast overlay.

use eframe::egui::{self, Margin, RichText, Sense, Vec2, pos2};

use crate::glass::Surface;
use crate::icons::{IconKind, paint_icon};
use crate::state::{PasswordModalState, ToastNotice};
use crate::style::{YejianPalette, floating_glass};

pub enum PasswordModalAction {
    Submit {
        path: std::path::PathBuf,
        password: String,
    },
    Cancel,
}

pub fn show_password_modal(
    ctx: &egui::Context,
    modal: &mut PasswordModalState,
    palette: &YejianPalette,
) -> Option<PasswordModalAction> {
    let mut action = None;

    egui::Modal::new(egui::Id::unique("yejian_password_modal"))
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
                    ui.set_width(360.0);
                    ui.horizontal(|ui| {
                        let (ir, _) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::hover());
                        ui.painter().add(
                            palette
                                .glass(Surface::Lens)
                                .radius(15.0)
                                .tint(palette.accent)
                                .shape(ui.ctx(), ir),
                        );
                        paint_icon(
                            ui.painter(),
                            ir.shrink(8.0),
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
                            let name = modal
                                .path
                                .file_name()
                                .map(|s| s.to_string_lossy().into_owned())
                                .unwrap_or_else(|| modal.path.display().to_string());
                            ui.label(
                                RichText::new(crate::trf!(
                                    "请输入「{name}」的打开密码",
                                    "Enter the password for “{name}”"
                                ))
                                .size(12.0)
                                .color(palette.text_secondary),
                            );
                        });
                    });

                    ui.add_space(14.0);
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut modal.password_input)
                            .password(true)
                            .desired_width(f32::INFINITY)
                            .margin(Margin::symmetric(12, 8))
                            .hint_text(crate::i18n::tr("输入 PDF 密码...", "PDF password...")),
                    );
                    if modal.focus_requested {
                        resp.request_focus();
                        modal.focus_requested = false;
                    }

                    if let Some(err) = &modal.error_message {
                        ui.add_space(6.0);
                        ui.label(RichText::new(err).size(11.5).color(palette.danger));
                    }

                    ui.add_space(16.0);
                    let submit_enter =
                        resp.lost_focus() && ctx.input(|i| i.key_pressed(egui::Key::Enter));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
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
                            action = Some(PasswordModalAction::Submit {
                                path: modal.path.clone(),
                                password: modal.password_input.clone(),
                            });
                        }
                        if crate::glass_ui::button(
                            ui,
                            crate::i18n::tr("取消", "Cancel"),
                            false,
                            palette,
                        )
                        .clicked()
                        {
                            action = Some(PasswordModalAction::Cancel);
                        }
                    });
                },
            );
        });

    action
}

pub fn show_toast_overlay(
    ctx: &egui::Context,
    toast: &ToastNotice,
    right_panel_width: f32,
    palette: &YejianPalette,
) {
    let screen = ctx.content_rect();
    let pos = pos2(
        (screen.right() - right_panel_width - 320.0).max(16.0),
        (screen.bottom() - 78.0).max(52.0),
    );
    egui::Area::new(egui::Id::unique("yejian_toast_overlay"))
        .fixed_pos(pos)
        .order(egui::Order::Tooltip)
        .show(ctx, |ui| {
            floating_glass(ui, palette, 18.0, Margin::symmetric(14, 9), |ui| {
                ui.set_max_width(320.0);
                ui.horizontal(|ui| {
                    let dot_c = if toast.is_error {
                        palette.danger
                    } else {
                        palette.success
                    };
                    let (dr, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
                    ui.painter()
                        .circle_filled(dr.center(), 6.0, dot_c.gamma_multiply(0.25));
                    ui.painter().circle_filled(dr.center(), 3.6, dot_c);
                    ui.label(
                        RichText::new(&toast.message)
                            .size(12.0)
                            .color(palette.text_primary),
                    );
                });
            });
        });
}
