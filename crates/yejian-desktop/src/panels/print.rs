//! Shared Liquid Glass print modal UI used by both `yejian-desktop` and `yejian-web`.
//!
//! Deliberately avoids desktop-only dependencies (`worker`, `state`, `rfd`) so the same
//! file compiles cleanly on native desktop and `wasm32-unknown-unknown`.

use eframe::egui::{
    self, Align2, Color32, CornerRadius, Margin, RichText, Sense, Stroke, StrokeKind,
    TextureHandle, TextureOptions, Ui, Vec2, pos2, vec2,
};
use image::RgbaImage;
use yejian_core::{
    PageRotation, PageSizePt, PrintColorMode, PrintOptions, PrintPageRange, PrintScaleMode,
    resolve_print_pages,
};

use crate::glass::Surface;
use crate::glass_ui::{self, Seg};
use crate::i18n::tr;
use crate::icons::{IconKind, paint_icon};
use crate::style::YejianPalette;

/// Page selection tab inside the Print modal.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum PrintRangeKind {
    #[default]
    All,
    Current,
    Custom,
}

/// Cache key identifying what the left-hand live sheet preview currently shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PrintPreviewKey {
    pub doc_instance_id: u64,
    pub page: u32,
    pub color_mode: PrintColorMode,
    pub include_annotations: bool,
    pub rotation: PageRotation,
    pub theme_sig: u64,
}

/// Request emitted when the modal needs a fresh preview bitmap for the first selected page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PrintPreviewRequest {
    pub key: PrintPreviewKey,
    pub page: u32,
    pub color_mode: PrintColorMode,
    pub include_annotations: bool,
    pub rotation: PageRotation,
}

/// Mutable state for the shared Print modal.
pub struct PrintModalState {
    pub open: bool,
    pub range_mode: PrintRangeKind,
    pub custom_range: String,
    pub color_mode: PrintColorMode,
    pub scale_mode: PrintScaleMode,
    pub auto_orientation: bool,
    pub include_annotations: bool,
    /// Copy count (used directly by Linux CUPS backend; Win/macOS dialogs manage copies natively).
    pub copies: u16,
    /// Currently chosen printer name (Linux CUPS).
    pub selected_printer: Option<String>,
    /// Discovered system printers (Linux CUPS).
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub available_printers: Vec<String>,
    pub busy: bool,
    pub progress: Option<(usize, usize)>,
    pub status_message: Option<String>,
    pub error_message: Option<String>,
    pub preview_key: Option<PrintPreviewKey>,
    pub requested_preview_key: Option<PrintPreviewKey>,
    pub preview_tex: Option<TextureHandle>,
    pub preview_size_pt: Option<PageSizePt>,
}

impl Default for PrintModalState {
    fn default() -> Self {
        Self {
            open: false,
            range_mode: PrintRangeKind::All,
            custom_range: String::new(),
            color_mode: PrintColorMode::Original,
            scale_mode: PrintScaleMode::FitToPage,
            auto_orientation: true,
            include_annotations: true,
            copies: 1,
            selected_printer: None,
            available_printers: Vec::new(),
            busy: false,
            progress: None,
            status_message: None,
            error_message: None,
            preview_key: None,
            requested_preview_key: None,
            preview_tex: None,
            preview_size_pt: None,
        }
    }
}

impl PrintModalState {
    /// Open the modal for the active document, seeding the custom range with `current_page`.
    pub fn open_for_document(&mut self, current_page: u32) {
        self.open = true;
        self.error_message = None;
        self.status_message = None;
        if self.custom_range.trim().is_empty() {
            self.custom_range = current_page.max(1).to_string();
        }
        self.requested_preview_key = None;
    }

    /// Clear transient preview state (e.g. when the active document closes or changes).
    pub fn clear_preview(&mut self) {
        self.preview_key = None;
        self.requested_preview_key = None;
        self.preview_tex = None;
        self.preview_size_pt = None;
    }

    /// Upload a freshly rendered preview bitmap into an egui texture.
    pub fn set_preview_image(
        &mut self,
        ctx: &egui::Context,
        key: PrintPreviewKey,
        image: &RgbaImage,
        page_size_pt: PageSizePt,
    ) {
        let size = [image.width() as usize, image.height() as usize];
        let color_img = egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw());
        self.preview_tex = Some(ctx.load_texture(
            "yejian_print_preview",
            color_img,
            TextureOptions::LINEAR,
        ));
        self.preview_key = Some(key);
        self.preview_size_pt = Some(page_size_pt);
    }

    /// Build the [`PrintPageRange`] from the current UI selection.
    pub fn page_range(&self, current_page: u32) -> PrintPageRange {
        match self.range_mode {
            PrintRangeKind::All => PrintPageRange::All,
            PrintRangeKind::Current => PrintPageRange::Current(current_page.max(1)),
            PrintRangeKind::Custom => PrintPageRange::Custom(self.custom_range.clone()),
        }
    }

    /// Build full [`PrintOptions`] for the active document rotation.
    pub fn build_options(&self, current_page: u32, rotation: PageRotation) -> PrintOptions {
        PrintOptions {
            page_range: self.page_range(current_page),
            color_mode: self.color_mode,
            scale_mode: self.scale_mode,
            auto_orientation: self.auto_orientation,
            include_annotations: self.include_annotations,
            rotation,
        }
    }
}

/// Actions returned from [`show_print_modal`] to the desktop or web host.
#[derive(Debug, Clone)]
pub enum PrintModalAction {
    Close,
    PrintNow(PrintOptions),
    SaveAsPdf(PrintOptions),
    CancelJob,
    RefreshPreview(PrintPreviewRequest),
}

/// Document context needed to render the shared print modal without coupling to host structs.
pub struct PrintDocContext<'a> {
    pub doc_instance_id: u64,
    pub title: &'a str,
    pub current_page: u32,
    pub total_pages: u32,
    pub rotation: PageRotation,
    pub theme_sig: u64,
    pub highlight_count: usize,
    pub ink_count: usize,
}

/// Render the Liquid Glass print modal and return any user-triggered actions.
pub fn show_print_modal(
    ctx: &egui::Context,
    modal: &mut PrintModalState,
    doc: &PrintDocContext<'_>,
    palette: &YejianPalette,
) -> Vec<PrintModalAction> {
    let mut actions = Vec::new();
    if !modal.open {
        return actions;
    }

    let resolved_pages = resolve_print_pages(&modal.page_range(doc.current_page), doc.total_pages);
    let (preview_page, selected_count, range_valid) = match &resolved_pages {
        Ok(pages) if !pages.is_empty() => (pages[0], pages.len(), true),
        _ => (doc.current_page.clamp(1, doc.total_pages.max(1)), 0, false),
    };

    let desired_key = PrintPreviewKey {
        doc_instance_id: doc.doc_instance_id,
        page: preview_page,
        color_mode: modal.color_mode,
        include_annotations: modal.include_annotations,
        rotation: doc.rotation,
        theme_sig: if modal.color_mode == PrintColorMode::CurrentTheme {
            doc.theme_sig
        } else {
            0
        },
    };

    if modal.preview_key != Some(desired_key)
        && modal.requested_preview_key != Some(desired_key)
        && doc.total_pages > 0
    {
        modal.requested_preview_key = Some(desired_key);
        actions.push(PrintModalAction::RefreshPreview(PrintPreviewRequest {
            key: desired_key,
            page: preview_page,
            color_mode: modal.color_mode,
            include_annotations: modal.include_annotations,
            rotation: doc.rotation,
        }));
    }

    let mut open_flag = modal.open;
    let shown = egui::Modal::new(egui::Id::unique("yejian_print_modal"))
        .frame(egui::Frame::NONE)
        .backdrop_color(glass_ui::scrim(palette))
        .show(ctx, |ui| {
            glass_ui::card(
                ui,
                palette
                    .glass(Surface::Panel)
                    .radius(28.0)
                    .frost(false)
                    .cover(0.992),
                Margin::same(20),
                |ui| {
                    let screen = ctx.content_rect();
                    let width = (screen.width() - 56.0).clamp(260.0, 680.0);
                    ui.set_width(width);

                    // Header
                    ui.horizontal(|ui| {
                        let (icon_rect, _) =
                            ui.allocate_exact_size(Vec2::splat(34.0), Sense::hover());
                        ui.painter()
                            .rect_filled(icon_rect, 10, palette.accent.gamma_multiply(0.13));
                        paint_icon(
                            ui.painter(),
                            icon_rect.shrink(8.0),
                            IconKind::Print,
                            palette.accent,
                        );
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 1.0;
                            ui.label(
                                RichText::new(tr("打印文档", "Print document"))
                                    .size(19.0)
                                    .strong()
                                    .color(palette.text_primary),
                            );
                            if !doc.title.is_empty() {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(doc.title)
                                            .size(11.5)
                                            .color(palette.text_secondary),
                                    )
                                    .truncate(),
                                );
                            }
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if glass_ui::close_button(
                                ui,
                                tr("关闭打印窗口 (Esc)", "Close print dialog (Esc)"),
                                palette,
                            )
                            .clicked()
                            {
                                open_flag = false;
                            }
                        });
                    });

                    ui.add_space(12.0);

                    let two_col = width >= 540.0;
                    let max_body_h = (screen.height() - 210.0).clamp(180.0, 420.0);
                    egui::ScrollArea::vertical()
                        .id_salt("yejian_print_body")
                        .max_height(max_body_h)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            if two_col {
                                let preview_w = 216.0_f32;
                                let gap = 16.0_f32;
                                let controls_w = (ui.available_width() - preview_w - gap).max(200.0);
                                ui.horizontal_top(|ui| {
                                    ui.spacing_mut().item_spacing.x = gap;
                                    ui.allocate_ui(vec2(preview_w, 0.0), |ui| {
                                        show_preview_card(
                                            ui,
                                            modal,
                                            preview_page,
                                            selected_count,
                                            range_valid,
                                            palette,
                                        );
                                    });
                                    ui.allocate_ui(vec2(controls_w, 0.0), |ui| {
                                        show_settings_panel(
                                            ui,
                                            modal,
                                            doc,
                                            range_valid,
                                            selected_count,
                                            palette,
                                        );
                                    });
                                });
                            } else {
                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing.y = 12.0;
                                    show_preview_card(
                                        ui,
                                        modal,
                                        preview_page,
                                        selected_count,
                                        range_valid,
                                        palette,
                                    );
                                    show_settings_panel(
                                        ui,
                                        modal,
                                        doc,
                                        range_valid,
                                        selected_count,
                                        palette,
                                    );
                                });
                            }
                        });

                    if let Some(err) = &modal.error_message {
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new(err)
                                .size(12.0)
                                .color(palette.danger),
                        );
                    }

                    ui.add_space(14.0);

                    // Footer
                    if modal.busy {
                        ui.horizontal(|ui| {
                            let (cur, total) = modal.progress.unwrap_or((0, 0));
                            let frac = if total > 0 {
                                (cur as f32 / total as f32).clamp(0.0, 1.0)
                            } else {
                                0.0
                            };
                            let bar_w = (ui.available_width() - 96.0).max(80.0);
                            let progress_text = if let Some(msg) = &modal.status_message {
                                msg.clone()
                            } else if total > 0 {
                                crate::trf!(
                                    "正在准备打印… ({cur}/{total})",
                                    "Preparing print… ({cur}/{total})"
                                )
                            } else {
                                tr("正在打开系统打印…", "Opening print dialog…").to_string()
                            };
                            ui.vertical(|ui| {
                                ui.set_width(bar_w);
                                ui.label(
                                    RichText::new(progress_text)
                                        .size(12.0)
                                        .color(palette.text_secondary),
                                );
                                ui.add_space(4.0);
                                let bar = if total > 0 {
                                    egui::ProgressBar::new(frac).desired_height(6.0)
                                } else {
                                    egui::ProgressBar::new(0.0)
                                        .animate(true)
                                        .desired_height(6.0)
                                };
                                ui.add(bar);
                            });
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if pill_cta(
                                        ui,
                                        tr("取消", "Cancel"),
                                        false,
                                        true,
                                        palette,
                                        80.0,
                                        34.0,
                                    )
                                    .clicked()
                                    {
                                        actions.push(PrintModalAction::CancelJob);
                                    }
                                },
                            );
                        });
                    } else {
                        let can_submit = range_valid && doc.total_pages > 0;
                        ui.horizontal(|ui| {
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 8.0;
                                    if pill_cta(
                                        ui,
                                        tr("打印…", "Print…"),
                                        true,
                                        can_submit,
                                        palette,
                                        112.0,
                                        36.0,
                                    )
                                    .clicked()
                                    {
                                        actions.push(PrintModalAction::PrintNow(
                                            modal.build_options(doc.current_page, doc.rotation),
                                        ));
                                    }
                                    if pill_cta(
                                        ui,
                                        tr("另存为打印 PDF…", "Save as PDF…"),
                                        false,
                                        can_submit,
                                        palette,
                                        146.0,
                                        36.0,
                                    )
                                    .clicked()
                                    {
                                        actions.push(PrintModalAction::SaveAsPdf(
                                            modal.build_options(doc.current_page, doc.rotation),
                                        ));
                                    }
                                },
                            );
                        });
                    }
                },
            );
        });

    if shown.should_close() {
        open_flag = false;
    }

    if !open_flag {
        if modal.busy {
            actions.push(PrintModalAction::CancelJob);
        }
        modal.open = false;
        actions.push(PrintModalAction::Close);
    }

    actions
}

fn show_preview_card(
    ui: &mut Ui,
    modal: &PrintModalState,
    preview_page: u32,
    selected_count: usize,
    range_valid: bool,
    palette: &YejianPalette,
) {
    glass_ui::section(ui, palette, Margin::same(12), |ui| {
        ui.set_width(ui.available_width());
        let box_w = ui.available_width();
        let box_h = 248.0_f32;
        let (frame_rect, _) = ui.allocate_exact_size(vec2(box_w, box_h), Sense::hover());

        // Subtle recessed mat behind the sheet preview.
        ui.painter().rect_filled(
            frame_rect,
            CornerRadius::same(12),
            palette.text_primary.gamma_multiply(0.05),
        );

        let inner = frame_rect.shrink(12.0);
        if let Some(tex) = &modal.preview_tex {
            let tex_sz = tex.resolution_vec2();
            if tex_sz.x > 0.0 && tex_sz.y > 0.0 {
                let scale = (inner.width() / tex_sz.x).min(inner.height() / tex_sz.y);
                let draw_sz = tex_sz * scale;
                let sheet_rect = rect_centered(inner, draw_sz);

                // Soft paper drop shadow + crisp border.
                ui.painter().rect_filled(
                    sheet_rect.translate(vec2(0.0, 3.0)),
                    CornerRadius::same(2),
                    Color32::from_black_alpha(38),
                );
                ui.painter().rect_filled(
                    sheet_rect,
                    CornerRadius::same(2),
                    Color32::WHITE,
                );
                ui.painter().image(
                    tex.id(),
                    sheet_rect,
                    egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
                ui.painter().rect_stroke(
                    sheet_rect,
                    CornerRadius::same(2),
                    Stroke::new(0.75, Color32::from_black_alpha(28)),
                    StrokeKind::Outside,
                );
            }
        } else {
            ui.painter().text(
                frame_rect.center(),
                Align2::CENTER_CENTER,
                tr("正在生成预览…", "Loading preview…"),
                egui::FontId::proportional(12.0),
                palette.text_muted,
            );
        }

        ui.add_space(8.0);
        let caption = if range_valid {
            crate::trf!(
                "预览：第 {preview_page} 页 · 共 {selected_count} 页",
                "Preview: Page {preview_page} · {selected_count} pages"
            )
        } else {
            tr("请检查页码范围", "Check page range").to_string()
        };
        ui.vertical_centered(|ui| {
            ui.label(
                RichText::new(caption)
                    .size(11.5)
                    .color(palette.text_secondary),
            );
        });
    });
}

fn rect_centered(bounds: egui::Rect, size: Vec2) -> egui::Rect {
    egui::Rect::from_center_size(bounds.center(), size)
}

fn show_settings_panel(
    ui: &mut Ui,
    modal: &mut PrintModalState,
    doc: &PrintDocContext<'_>,
    range_valid: bool,
    selected_count: usize,
    palette: &YejianPalette,
) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 10.0;

        // 1. Page range
        glass_ui::section(ui, palette, Margin::same(12), |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new(tr("页面范围", "Page range"))
                    .size(13.0)
                    .strong()
                    .color(palette.text_primary),
            );
            ui.add_space(4.0);
            let range_segs = [
                Seg::text(tr("全部", "All")),
                Seg::text(tr("当前页", "Current")),
                Seg::text(tr("自定义", "Custom")),
            ];
            let current_range = match modal.range_mode {
                PrintRangeKind::All => 0,
                PrintRangeKind::Current => 1,
                PrintRangeKind::Custom => 2,
            };
            if let Some(i) = glass_ui::segmented(
                ui,
                "yejian_print_range_seg",
                &range_segs,
                current_range,
                palette,
                32.0,
                true,
            ) {
                modal.range_mode = match i {
                    0 => PrintRangeKind::All,
                    1 => PrintRangeKind::Current,
                    _ => PrintRangeKind::Custom,
                };
            }
            if modal.range_mode == PrintRangeKind::Custom {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut modal.custom_range)
                            .desired_width((ui.available_width() - 96.0).max(110.0))
                            .margin(Margin::symmetric(8, 6))
                            .hint_text("1-3, 5, 8-10"),
                    );
                    if range_valid {
                        ui.label(
                            RichText::new(crate::trf!(
                                "已选 {selected_count} 页",
                                "{selected_count} selected"
                            ))
                            .size(11.5)
                            .color(palette.accent),
                        );
                    } else {
                        ui.label(
                            RichText::new(crate::trf!(
                                "范围 1–{}",
                                "Range 1–{}",
                                doc.total_pages
                            ))
                            .size(11.5)
                            .color(palette.danger),
                        );
                    }
                });
            }
        });

        // 2. Appearance / color mode
        glass_ui::section(ui, palette, Margin::same(12), |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new(tr("色彩模式", "Appearance"))
                    .size(13.0)
                    .strong()
                    .color(palette.text_primary),
            );
            ui.add_space(4.0);
            let color_segs = [
                Seg::text(tr("原色", "Original")),
                Seg::text(tr("黑白", "Grayscale")),
                Seg::text(tr("当前主题", "Current theme")),
            ];
            let current_color = match modal.color_mode {
                PrintColorMode::Original => 0,
                PrintColorMode::Grayscale => 1,
                PrintColorMode::CurrentTheme => 2,
            };
            if let Some(i) = glass_ui::segmented(
                ui,
                "yejian_print_color_seg",
                &color_segs,
                current_color,
                palette,
                32.0,
                true,
            ) {
                modal.color_mode = match i {
                    0 => PrintColorMode::Original,
                    1 => PrintColorMode::Grayscale,
                    _ => PrintColorMode::CurrentTheme,
                };
            }
        });

        // 3. Scaling & annotations
        glass_ui::section(ui, palette, Margin::same(12), |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new(tr("缩放与批注", "Layout & annotations"))
                    .size(13.0)
                    .strong()
                    .color(palette.text_primary),
            );
            ui.add_space(4.0);
            let scale_segs = [
                Seg::text(tr("适应纸张", "Fit to page")),
                Seg::text(tr("实际大小", "Actual size")),
            ];
            let current_scale = match modal.scale_mode {
                PrintScaleMode::FitToPage => 0,
                PrintScaleMode::ActualSize => 1,
            };
            if let Some(i) = glass_ui::segmented(
                ui,
                "yejian_print_scale_seg",
                &scale_segs,
                current_scale,
                palette,
                32.0,
                true,
            ) {
                modal.scale_mode = match i {
                    0 => PrintScaleMode::FitToPage,
                    _ => PrintScaleMode::ActualSize,
                };
            }
            if modal.scale_mode == PrintScaleMode::FitToPage {
                ui.add_space(4.0);
                ui.checkbox(
                    &mut modal.auto_orientation,
                    RichText::new(tr("自动匹配纸张方向", "Auto-rotate to fit"))
                        .size(12.5)
                        .color(palette.text_primary),
                );
            }
            ui.add_space(2.0);
            let ann_total = doc.highlight_count + doc.ink_count;
            let ann_label = if ann_total > 0 {
                crate::trf!(
                    "包含高亮与手写批注（{ann_total} 处）",
                    "Include highlights & ink ({ann_total})"
                )
            } else {
                tr("包含高亮与手写批注", "Include highlights & ink").to_string()
            };
            ui.checkbox(
                &mut modal.include_annotations,
                RichText::new(ann_label)
                    .size(12.5)
                    .color(palette.text_primary),
            );
        });

        // 4. Linux CUPS printer selector & copies stepper
        #[cfg(target_os = "linux")]
        glass_ui::section(ui, palette, Margin::same(12), |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new(tr("打印机与份数", "Printer & copies"))
                    .size(13.0)
                    .strong()
                    .color(palette.text_primary),
            );
            ui.add_space(4.0);
            let selected_label = modal
                .selected_printer
                .as_deref()
                .unwrap_or_else(|| tr("系统默认打印机", "System default printer"));
            egui::ComboBox::from_id_salt("yejian_linux_printer_combo")
                .selected_text(selected_label)
                .width(ui.available_width() - 8.0)
                .show_ui(ui, |ui| {
                    ui.selectable_value(
                        &mut modal.selected_printer,
                        None,
                        tr("系统默认打印机", "System default printer"),
                    );
                    for p in &modal.available_printers {
                        ui.selectable_value(&mut modal.selected_printer, Some(p.clone()), p);
                    }
                });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(tr("份数", "Copies"))
                        .size(12.5)
                        .color(palette.text_primary),
                );
                if ui
                    .add_enabled(modal.copies > 1, egui::Button::new("−"))
                    .clicked()
                {
                    modal.copies = modal.copies.saturating_sub(1).max(1);
                }
                ui.label(
                    RichText::new(modal.copies.to_string())
                        .size(13.0)
                        .strong()
                        .color(palette.text_primary),
                );
                if ui
                    .add_enabled(modal.copies < 99, egui::Button::new("+"))
                    .clicked()
                {
                    modal.copies = (modal.copies + 1).min(99);
                }
            });
        });
    });
}

fn pill_cta(
    ui: &mut Ui,
    label: &str,
    primary: bool,
    enabled: bool,
    palette: &YejianPalette,
    min_width: f32,
    height: f32,
) -> egui::Response {
    let galley = ui.painter().layout_no_wrap(
        label.to_string(),
        egui::FontId::proportional(13.0),
        if primary {
            palette.accent_fg
        } else {
            palette.text_primary
        },
    );
    let width = (galley.size().x + 28.0).max(min_width);
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(vec2(width, height), sense);
    if ui.is_rect_visible(rect) {
        let mut glass = palette
            .glass(Surface::Lens)
            .radius(height * 0.5)
            .elevation(if primary { 0.8 } else { 0.35 })
            .hover(if enabled && resp.hovered() { 1.0 } else { 0.0 });
        if primary {
            glass = glass.tint(palette.accent);
        }
        ui.painter().add(glass.shape(ui.ctx(), rect));
        let fg = if primary {
            palette.accent_fg
        } else {
            palette.text_primary
        }
        .gamma_multiply(if enabled { 1.0 } else { 0.45 });
        ui.painter().galley(
            pos2(
                rect.center().x - galley.size().x * 0.5,
                rect.center().y - galley.size().y * 0.5,
            ),
            galley,
            fg,
        );
    }
    if enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    glass_ui::focus_ring(ui, &resp, rect, height * 0.5, palette);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
    resp
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn print_modal_state_builds_expected_options() {
        let mut state = PrintModalState::default();
        state.open_for_document(4);
        assert!(state.open);
        assert_eq!(state.custom_range, "4");

        state.range_mode = PrintRangeKind::Current;
        let opts = state.build_options(4, PageRotation::Deg90);
        assert_eq!(opts.page_range, PrintPageRange::Current(4));
        assert_eq!(opts.rotation, PageRotation::Deg90);
        assert_eq!(opts.color_mode, PrintColorMode::Original);
        assert_eq!(opts.scale_mode, PrintScaleMode::FitToPage);
        assert!(opts.auto_orientation);
        assert!(opts.include_annotations);
    }
}
