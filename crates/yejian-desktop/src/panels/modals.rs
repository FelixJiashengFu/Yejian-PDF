//! Encrypted PDF password modal (never bypasses encryption) and non-blocking toast overlay.

use eframe::egui::{self, Align2, Margin, RichText, Sense, Stroke, Vec2, vec2};

use crate::glass::Surface;
use crate::icons::{IconKind, paint_icon};
use crate::state::{PasswordModalState, PendingAnnotationUndo, StorageErrorNotice, ToastNotice};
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
                            let name = modal
                                .path
                                .file_name()
                                .map(|s| s.to_string_lossy().into_owned())
                                .unwrap_or_else(|| modal.path.display().to_string());
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&name)
                                        .size(12.0)
                                        .color(palette.text_secondary),
                                )
                                .truncate(),
                            )
                            .on_hover_text(name);
                        });
                    });

                    ui.add_space(10.0);
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut modal.password_input)
                            .password(true)
                            .desired_width(f32::INFINITY)
                            .margin(Margin::symmetric(12, 8))
                            .hint_text(crate::i18n::tr("输入打开密码", "Enter the PDF password")),
                    );
                    if modal.focus_requested {
                        resp.request_focus();
                        modal.focus_requested = false;
                    }

                    if let Some(err) = &modal.error_message {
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
                        },
                    );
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
    let width = (screen.width() - right_panel_width - 60.0).clamp(200.0, 358.0);
    let right_margin = (right_panel_width + 16.0)
        .min(screen.width() - width - 38.0)
        .max(8.0);
    let elapsed = toast.created_at.elapsed().as_secs_f32();
    // A brief arrival and exit. Stay idle for the rest of the four-second lifetime.
    let alpha = (elapsed / 0.14).min((4.0 - elapsed) / 0.22).clamp(0.0, 1.0);
    if alpha < 1.0 {
        ctx.request_repaint();
    } else {
        ctx.request_repaint_after(std::time::Duration::from_secs_f32(
            (3.78 - elapsed).max(0.0),
        ));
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
                    let color = if toast.is_error {
                        palette.danger
                    } else {
                        palette.success
                    };
                    let (badge, _) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::hover());
                    let c = badge.center();
                    ui.painter()
                        .circle_filled(c, 12.0, color.gamma_multiply(0.16));
                    if toast.is_error {
                        ui.painter().line_segment(
                            [c - vec2(0.0, 5.0), c + vec2(0.0, 1.0)],
                            Stroke::new(2.0, color),
                        );
                        ui.painter().circle_filled(c + vec2(0.0, 4.5), 1.2, color);
                    } else {
                        ui.painter().add(egui::Shape::line(
                            vec![
                                c + vec2(-5.0, 0.0),
                                c + vec2(-1.4, 3.6),
                                c + vec2(5.0, -4.0),
                            ],
                            Stroke::new(1.8, color),
                        ));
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
    let screen = ctx.content_rect();
    let right_margin = (right_panel_width + 18.0).max(16.0);
    let mut action = StorageBannerAction::None;

    egui::Area::new(egui::Id::unique("yejian_storage_error_banner"))
        .anchor(Align2::RIGHT_TOP, vec2(-right_margin, top_bar_h + 10.0))
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            let inner = floating_glass(ui, palette, 20.0, Margin::symmetric(14, 7), |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(17.0), Sense::hover());
                    paint_icon(ui.painter(), icon_rect, IconKind::Alert, palette.danger);
                    ui.label(
                        RichText::new(crate::i18n::tr(
                            "无法保存最新更改",
                            "Could not save latest changes",
                        ))
                        .size(12.5)
                        .color(palette.text_primary),
                    )
                    .on_hover_text(&notice.last_error);

                    if crate::glass_ui::chip(
                        ui,
                        None,
                        crate::i18n::tr("重试", "Retry"),
                        false,
                        palette,
                        24.0,
                    )
                    .on_hover_text(crate::trf!(
                        "重试保存 {} 项待写入更改",
                        "Retry saving {} pending changes",
                        notice.pending_ops.len().max(1)
                    ))
                    .clicked()
                    {
                        action = StorageBannerAction::Retry;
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
                        action = StorageBannerAction::Dismiss;
                    }
                });
            });
            ui.painter().rect_stroke(
                inner.response.rect,
                egui::CornerRadius::same(20),
                Stroke::new(1.0, palette.danger.gamma_multiply(0.55)),
                egui::StrokeKind::Inside,
            );
        });

    let _ = screen;
    action
}
