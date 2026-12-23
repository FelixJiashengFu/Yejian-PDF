//! Encrypted PDF password modal (never bypasses encryption) and non-blocking toast overlay.

use eframe::egui::{self, Align2, Margin, RichText, Sense, Stroke, Vec2, vec2};

use crate::shared_ui::{PasswordPromptAction, StorageErrorBannerAction};
use crate::state::{
    PasswordModalState, PendingAnnotationUndo, StorageErrorNotice, ToastKind, ToastNotice,
};
use crate::style::{YejianPalette, floating_glass};

pub(crate) fn toast_opacity(kind: ToastKind, elapsed_secs: f32) -> f32 {
    let fade_in = (elapsed_secs / 0.14).clamp(0.0, 1.0);
    match kind {
        ToastKind::Loading => fade_in,
        ToastKind::Info | ToastKind::Error => {
            let fade_out = ((4.0 - elapsed_secs) / 0.22).clamp(0.0, 1.0);
            fade_in.min(fade_out)
        }
    }
}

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
    let name = modal
        .path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| modal.path.display().to_string());

    match crate::shared_ui::show_password_modal(
        ctx,
        egui::Id::unique("yejian_password_modal"),
        &name,
        &mut modal.password_input,
        &mut modal.focus_requested,
        modal.error_message.as_deref(),
        palette,
    ) {
        Some(PasswordPromptAction::Submit) => Some(PasswordModalAction::Submit {
            path: modal.path.clone(),
            password: modal.password_input.clone(),
        }),
        Some(PasswordPromptAction::Cancel) => Some(PasswordModalAction::Cancel),
        None => None,
    }
}

pub fn show_toast_overlay(
    ctx: &egui::Context,
    toast: &ToastNotice,
    right_panel_width: f32,
    palette: &YejianPalette,
) {
    let screen = ctx.content_rect();
    let width = (screen.width() - right_panel_width - 60.0).clamp(200.0, 358.0);
    let right_margin = (right_panel_width + 16.0)
        .min(screen.width() - width - 38.0)
        .max(8.0);
    let elapsed = toast.created_at.elapsed().as_secs_f32();
    let alpha = toast_opacity(toast.kind, elapsed);
    match toast.kind {
        ToastKind::Loading => {
            ctx.request_repaint();
        }
        ToastKind::Info | ToastKind::Error => {
            // A brief arrival and exit. Stay idle for the rest of the four-second lifetime.
            if alpha < 1.0 {
                ctx.request_repaint();
            } else {
                ctx.request_repaint_after(std::time::Duration::from_secs_f32(
                    (3.78 - elapsed).max(0.0),
                ));
            }
        }
    }
    egui::Area::new(egui::Id::unique("yejian_toast_overlay"))
        .anchor(
            Align2::RIGHT_BOTTOM,
            vec2(-right_margin, -84.0 + 6.0 * (1.0 - alpha)),
        )
        .order(egui::Order::Tooltip)
        .interactable(false)
        .show(ctx, |ui| {
            ui.multiply_opacity(alpha);
            floating_glass(ui, palette, 15.0, Margin::symmetric(14, 10), |ui| {
                ui.set_max_width(width);
                ui.horizontal(|ui| {
                    let color = match toast.kind {
                        ToastKind::Error => palette.danger,
                        ToastKind::Info => palette.success,
                        ToastKind::Loading => palette.accent,
                    };
                    let (badge, _) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::hover());
                    let c = badge.center();
                    ui.painter()
                        .circle_filled(c, 12.0, color.gamma_multiply(0.16));
                    match toast.kind {
                        ToastKind::Error => {
                            ui.painter().line_segment(
                                [c - vec2(0.0, 5.0), c + vec2(0.0, 1.0)],
                                Stroke::new(2.0, color),
                            );
                            ui.painter().circle_filled(c + vec2(0.0, 4.5), 1.2, color);
                        }
                        ToastKind::Info => {
                            ui.painter().add(egui::Shape::line(
                                vec![
                                    c + vec2(-5.0, 0.0),
                                    c + vec2(-1.4, 3.6),
                                    c + vec2(5.0, -4.0),
                                ],
                                Stroke::new(1.8, color),
                            ));
                        }
                        ToastKind::Loading => {
                            egui::Spinner::new()
                                .size(14.0)
                                .color(color)
                                .paint_at(ui, egui::Rect::from_center_size(c, Vec2::splat(14.0)));
                        }
                    }
                    ui.add(
                        egui::Label::new(
                            RichText::new(&toast.message)
                                .size(12.5)
                                .color(palette.text_primary),
                        )
                        .wrap(),
                    );
                });
            });
        });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UndoToastAction {
    None,
    Undo,
    Dismiss,
}

/// Interactive floating bottom-right undo toast for deleted sidebar bookmarks, highlights, and notes.
pub fn show_undo_toast(
    ctx: &egui::Context,
    pending: &PendingAnnotationUndo,
    right_panel_width: f32,
    palette: &YejianPalette,
) -> UndoToastAction {
    const LIFETIME_SECS: f32 = 8.0;
    let elapsed = pending.deleted_at.elapsed().as_secs_f32();
    if elapsed >= LIFETIME_SECS {
        return UndoToastAction::Dismiss;
    }
    let alpha = (elapsed / 0.14)
        .min((LIFETIME_SECS - elapsed) / 0.24)
        .clamp(0.0, 1.0);
    if alpha < 1.0 {
        ctx.request_repaint();
    } else {
        ctx.request_repaint_after(std::time::Duration::from_secs_f32(
            (LIFETIME_SECS - 0.24 - elapsed).max(0.05),
        ));
    }

    let screen = ctx.content_rect();
    let width = (screen.width() - right_panel_width - 48.0).clamp(220.0, 310.0);
    let right_margin = (right_panel_width + 16.0)
        .min(screen.width() - width - 24.0)
        .max(12.0);
    let mut action = UndoToastAction::None;

    egui::Area::new(egui::Id::unique("yejian_undo_toast"))
        .anchor(
            Align2::RIGHT_BOTTOM,
            vec2(-right_margin, -24.0 + 6.0 * (1.0 - alpha)),
        )
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            ui.multiply_opacity(alpha);
            floating_glass(ui, palette, 14.0, Margin::symmetric(14, 10), |ui| {
                ui.set_min_width(210.0);
                ui.set_max_width(width);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(pending.item.removed_label())
                            .size(12.5)
                            .color(palette.text_primary),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let undo_btn = ui
                            .add(
                                egui::Button::new(
                                    RichText::new(crate::i18n::tr("撤销", "Undo"))
                                        .size(12.5)
                                        .strong()
                                        .color(palette.accent),
                                )
                                .frame(false),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(crate::i18n::tr(
                                "立即恢复刚才删除的标注",
                                "Restore the removed annotation immediately",
                            ));
                        if undo_btn.clicked() {
                            action = UndoToastAction::Undo;
                        }
                    });
                });
            });
        });

    action
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StorageBannerAction {
    None,
    Retry,
    Dismiss,
}

/// Persistent top-right frosted error notice shown when `AnnotationStore` write/delete fails.
pub fn show_storage_error_banner(
    ctx: &egui::Context,
    notice: &StorageErrorNotice,
    right_panel_width: f32,
    top_bar_h: f32,
    palette: &YejianPalette,
) -> StorageBannerAction {
    let right_margin = (right_panel_width + 18.0).max(16.0);
    let retry_tip = crate::trf!(
        "重试保存 {} 项待写入更改",
        "Retry saving {} pending changes",
        notice.pending_ops.len().max(1)
    );

    match crate::shared_ui::show_storage_error_banner(
        ctx,
        egui::Id::unique("yejian_storage_error_banner"),
        vec2(-right_margin, top_bar_h + 10.0),
        (ctx.content_rect().width() - right_margin - 16.0).max(200.0),
        crate::i18n::tr("无法保存最新更改", "Could not save latest changes"),
        &notice.last_error,
        Some(&retry_tip),
        None,
        palette,
    )
    .0
    {
        StorageErrorBannerAction::Retry => StorageBannerAction::Retry,
        StorageErrorBannerAction::Dismiss => StorageBannerAction::Dismiss,
        StorageErrorBannerAction::None | StorageErrorBannerAction::Secondary => {
            StorageBannerAction::None
        }
    }
}
