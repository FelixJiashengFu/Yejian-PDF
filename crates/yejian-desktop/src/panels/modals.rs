//! Encrypted PDF password modal (never bypasses encryption) and non-blocking toast overlay.

use eframe::egui::{self, CornerRadius, Margin, RichText, Sense, Vec2, pos2, vec2};

use crate::icons::{IconKind, paint_icon};
use crate::state::{PasswordModalState, ToastNotice};
use crate::style::{YejianPalette, floating_card_frame};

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

    egui::Window::new("受密码保护的 PDF")
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .fixed_size(vec2(380.0, 175.0))
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                let (ir, _) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
                paint_icon(ui.painter(), ir, IconKind::Lock, palette.accent_warm);
                let name = modal
                    .path
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| modal.path.display().to_string());
                ui.label(
                    RichText::new(format!("请输入「{name}」的打开密码"))
                        .size(13.0)
                        .strong(),
                );
            });

            ui.add_space(8.0);
            let resp = ui.add(
                egui::TextEdit::singleline(&mut modal.password_input)
                    .password(true)
                    .desired_width(f32::INFINITY)
                    .hint_text("输入 PDF 密码..."),
            );
            if modal.focus_requested {
                resp.request_focus();
                modal.focus_requested = false;
            }

            if let Some(err) = &modal.error_message {
                ui.add_space(4.0);
                ui.label(RichText::new(err).size(11.5).color(palette.danger));
            }

            ui.add_space(12.0);
            let submit_enter = resp.lost_focus() && ctx.input(|i| i.key_pressed(egui::Key::Enter));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("解锁打开").clicked() || submit_enter {
                    action = Some(PasswordModalAction::Submit {
                        path: modal.path.clone(),
                        password: modal.password_input.clone(),
                    });
                }
                if ui.button("取消").clicked() {
                    action = Some(PasswordModalAction::Cancel);
                }
            });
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
            floating_card_frame(palette, 10, Margin::symmetric(12, 8)).show(ui, |ui| {
                ui.set_max_width(300.0);
                ui.horizontal(|ui| {
                    let dot_c = if toast.is_error {
                        palette.danger
                    } else {
                        palette.success
                    };
                    let (dr, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                    ui.painter().circle_filled(dr.center(), 4.0, dot_c);
                    ui.label(
                        RichText::new(&toast.message)
                            .size(12.0)
                            .color(palette.text_primary),
                    );
                });
            });
        });
    let _ = CornerRadius::ZERO;
}
