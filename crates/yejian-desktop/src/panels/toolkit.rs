//! PDF Toolbox Modal (`Ctrl/Cmd+K`) built on `yejian_core::toolkit`:
//! - Extract page ranges
//! - Split PDF (SinglePages / EveryNPages / Custom Ranges)
//! - Merge multiple PDFs (with optional per-file bookmarks)
//! - Rotate pages & save
//! - Export High-DPI themed PNG / WebP / JPEG images
//! - Inspect PDF metadata, SHA-256 checksum, and embedded fonts.

use std::path::PathBuf;

use crate::glass_ui::{self, Seg};
use crate::i18n::tr;
use crate::icons::{IconKind, paint_icon};
use eframe::egui::{self, Margin, RichText, Sense, Ui, Vec2, vec2};
use yejian_core::{ImageOutputFormat, SplitMode};

use crate::glass::Surface;
use crate::state::{AppearanceState, DocumentTab, ToolkitModalState, ToolkitTab};
use crate::style::YejianPalette;
use crate::worker::{ToolkitOutcome, ToolkitProgressStage, ToolkitRequest};

#[derive(Clone)]
#[allow(clippy::large_enum_variant)]
pub enum ToolkitUiAction {
    Close,
    Submit(ToolkitRequest),
    OpenOutput(PathBuf),
    RevealPath(PathBuf),
    CopyPath(PathBuf),
    Cancel,
}

pub fn show_toolkit_modal(
    ctx: &egui::Context,
    modal: &mut ToolkitModalState,
    active_tab: Option<&DocumentTab>,
    appearance: &AppearanceState,
    busy: bool,
    palette: &YejianPalette,
) -> Vec<ToolkitUiAction> {
    let mut actions = Vec::new();
    if !modal.open {
        return actions;
    }

    let mut open_flag = modal.open;
    let shown = egui::Modal::new(egui::Id::unique("yejian_toolkit_modal"))
        .frame(egui::Frame::NONE)
        .backdrop_color(crate::glass_ui::scrim(palette))
        .show(ctx, |ui| {
            crate::glass_ui::card(
                ui,
                palette
                    .glass(Surface::Panel)
                    .radius(28.0)
                    .frost(false)
                    .cover(0.992),
                Margin::same(20),
                |ui| {
                    let screen = ctx.content_rect();
                    let width = (screen.width() - 80.0).clamp(224.0, 622.0);
                    ui.set_width(width);
                    ui.horizontal(|ui| {
                        let (icon, _) = ui.allocate_exact_size(Vec2::splat(34.0), Sense::hover());
                        ui.painter()
                            .rect_filled(icon, 10, palette.accent.gamma_multiply(0.13));
                        paint_icon(
                            ui.painter(),
                            icon.shrink(8.0),
                            IconKind::Toolkit,
                            palette.accent,
                        );
                        ui.label(
                            RichText::new(tr("PDF 工具箱", "PDF toolbox"))
                                .size(20.0)
                                .strong()
                                .color(palette.text_primary),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if glass_ui::close_button(
                                ui,
                                tr("关闭工具箱 (Esc)", "Close toolbox (Esc)"),
                                palette,
                            )
                            .clicked()
                            {
                                open_flag = false;
                            }
                            if width > 410.0 {
                                ui.label(
                                    RichText::new(tr("仅在本机处理", "Processed on this device"))
                                        .size(12.0)
                                        .color(palette.text_secondary),
                                );
                                let (lock, _) =
                                    ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                                paint_icon(ui.painter(), lock, IconKind::Lock, palette.accent);
                            }
                        });
                    });
                    ui.add_space(8.0);
                    let tabs = [
                        (
                            ToolkitTab::ExtractSplit,
                            tr("提取与拆分", "Extract & split"),
                        ),
                        (ToolkitTab::Merge, tr("合并", "Merge")),
                        (ToolkitTab::Rotate, tr("旋转", "Rotate")),
                        (ToolkitTab::ExportImages, tr("导出图片", "Images")),
                        (ToolkitTab::Inspect, tr("文档体检", "Inspect")),
                    ];
                    let current = tabs.iter().position(|(t, _)| *t == modal.tab).unwrap_or(0);
                    if width >= 420.0 {
                        let segs = tabs.map(|(_, label)| Seg::text(label));
                        if let Some(i) = glass_ui::segmented(
                            ui,
                            "yejian_toolkit_tabs",
                            &segs,
                            current,
                            palette,
                            34.0,
                            true,
                        ) {
                            modal.tab = tabs[i].0;
                        }
                    } else {
                        ui.horizontal_wrapped(|ui| {
                            for (tab, label) in tabs {
                                if glass_ui::chip(ui, None, label, modal.tab == tab, palette, 27.0)
                                    .clicked()
                                {
                                    modal.tab = tab;
                                }
                            }
                        });
                    }
                    ui.add_space(8.0);
                    let current_path = active_tab.and_then(|t| t.file_path.clone());
                    let total_pages = active_tab.map(|t| t.page_count()).unwrap_or(0);

                    egui::ScrollArea::vertical()
                        .id_salt(("toolkit-body", modal.tab as u8))
                        .max_height((screen.height() - 280.0).clamp(90.0, 370.0))
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width() - 8.0);
                            match modal.tab {
                                ToolkitTab::ExtractSplit => {
                                    show_extract_split_tab(
                                        ui,
                                        modal,
                                        current_path.as_ref(),
                                        total_pages,
                                        busy,
                                        palette,
                                        &mut actions,
                                    );
                                }
                                ToolkitTab::Merge => {
                                    show_merge_tab(
                                        ui,
                                        modal,
                                        current_path.as_ref(),
                                        busy,
                                        palette,
                                        &mut actions,
                                    );
                                }
                                ToolkitTab::Rotate => {
                                    show_rotate_tab(
                                        ui,
                                        modal,
                                        current_path.as_ref(),
                                        total_pages,
                                        busy,
                                        palette,
                                        &mut actions,
                                    );
                                }
                                ToolkitTab::ExportImages => {
                                    show_export_images_tab(
                                        ui,
                                        modal,
                                        active_tab,
                                        appearance,
                                        busy,
                                        palette,
                                        &mut actions,
                                    );
                                }
                                ToolkitTab::Inspect => {
                                    show_inspect_tab(
                                        ui,
                                        modal,
                                        current_path.as_ref(),
                                        busy,
                                        palette,
                                        &mut actions,
                                    );
                                }
                            }
                        });
                    ui.add_space(4.0);
                    glass_ui::hdivider(ui, palette);
                    if busy {
                        show_busy_footer(ui, modal, palette, &mut actions);
                    } else if let Some(outcome) = &modal.last_outcome {
                        egui::ScrollArea::vertical()
                            .id_salt("toolkit-outcome")
                            .max_height(120.0)
                            .show(ui, |ui| {
                                show_outcome_banner(ui, outcome, palette, &mut actions)
                            });
                    } else if let Some(tab) = active_tab {
                        ui.horizontal(|ui| {
                            let (icon, _) =
                                ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                            paint_icon(ui.painter(), icon, IconKind::SinglePage, palette.accent);
                            let label = crate::trf!(
                                "{total_pages} 页  ·  {}",
                                "{total_pages} pages  ·  {}",
                                tab.doc.file_name()
                            );
                            ui.add(
                                egui::Label::new(
                                    RichText::new(label)
                                        .size(12.0)
                                        .color(palette.text_secondary),
                                )
                                .truncate(),
                            )
                            .on_hover_text(tab.doc.file_name());
                        });
                    } else {
                        ui.label(
                            RichText::new(tr(
                                "可直接添加本地文件进行合并或体检。",
                                "Choose local files to merge or inspect.",
                            ))
                            .size(12.0)
                            .color(palette.text_secondary),
                        );
                    }
                },
            );
        });
    if shown.should_close() {
        open_flag = false;
    }

    if !open_flag {
        modal.open = false;
        actions.push(ToolkitUiAction::Close);
    }

    actions
}

fn show_extract_split_tab(
    ui: &mut Ui,
    modal: &mut ToolkitModalState,
    current_path: Option<&PathBuf>,
    total_pages: u32,
    busy: bool,
    palette: &YejianPalette,
    actions: &mut Vec<ToolkitUiAction>,
) {
    let Some(path) = current_path else {
        empty_tool(
            ui,
            palette,
            IconKind::DualPage,
            tr("提取与拆分", "Extract & split"),
            tr(
                "打开本地文档后，可提取指定页或按范围拆分。",
                "Open a local document to extract pages or split it into files.",
            ),
        );
        return;
    };

    glass_ui::section(ui, palette, Margin::same(14), |ui| {
        ui.set_width(ui.available_width());
        ui.label(
            RichText::new(tr("提取为单个 PDF", "Extract into one PDF"))
                .size(14.0)
                .strong(),
        );
        ui.horizontal_wrapped(|ui| {
            ui.label(tr("页码", "Pages"));
            let range = ui.add(
                egui::TextEdit::singleline(&mut modal.extract_range)
                    .desired_width(175.0)
                    .margin(Margin::symmetric(8, 6))
                    .hint_text("1-3, 5, 8-10"),
            );
            let count = page_count(&modal.extract_range, total_pages);
            if let Some(n) = count {
                ui.label(
                    RichText::new(crate::trf!("已选 {n} 页", "{n} selected"))
                        .size(12.0)
                        .color(palette.accent),
                );
            } else if !range.has_focus() || !modal.extract_range.is_empty() {
                range_hint(ui, palette, total_pages);
            }
            if trailing_button(
                ui,
                palette,
                !busy && count.is_some(),
                tr("提取并另存…", "Extract and save…"),
            ) && let Some(out) = rfd::FileDialog::new()
                .set_title(crate::i18n::tr("保存提取后的 PDF", "Save extracted PDF"))
                .add_filter(crate::i18n::tr("PDF 文档", "PDF document"), &["pdf"])
                .set_file_name("extracted.pdf")
                .save_file()
            {
                actions.push(ToolkitUiAction::Submit(ToolkitRequest::Extract {
                    input: path.clone(),
                    output: out,
                    page_spec: normalized_range(&modal.extract_range),
                }));
            }
        });
    });

    ui.add_space(10.0);

    glass_ui::section(ui, palette, Margin::same(14), |ui| {
        ui.set_width(ui.available_width());
        ui.label(
            RichText::new(tr("拆分为多个 PDF", "Split into separate PDFs"))
                .size(14.0)
                .strong(),
        );
        let modes = [
            tr("逐页拆分", "One per page"),
            tr("固定页数", "Every N pages"),
            tr("自定义范围", "Custom ranges"),
        ];
        if ui.available_width() >= 380.0 {
            if let Some(mode) = glass_ui::segmented(
                ui,
                "split-style",
                &modes.map(Seg::text),
                modal.split_mode_idx,
                palette,
                31.0,
                true,
            ) {
                modal.split_mode_idx = mode;
            }
        } else {
            ui.horizontal_wrapped(|ui| {
                for (i, label) in modes.into_iter().enumerate() {
                    if glass_ui::lens_chip(ui, label, modal.split_mode_idx == i, palette, 28.0)
                        .clicked()
                    {
                        modal.split_mode_idx = i;
                    }
                }
            });
        }
        ui.add_space(3.0);
        let groups = match modal.split_mode_idx {
            0 => Some(total_pages as usize),
            1 => {
                ui.horizontal(|ui| {
                    ui.label(tr("每份页数", "Pages per file"));
                    ui.add(egui::DragValue::new(&mut modal.split_every_n).range(1..=500));
                });
                Some(total_pages.div_ceil(modal.split_every_n.max(1)) as usize)
            }
            _ => {
                ui.horizontal_wrapped(|ui| {
                    ui.label(tr("用分号分隔各组", "Separate groups with ;"));
                    ui.add(
                        egui::TextEdit::singleline(&mut modal.split_ranges_text)
                            .desired_width(190.0)
                            .margin(Margin::symmetric(8, 6))
                            .hint_text("1-2; 3-5; 6-10"),
                    );
                });
                let specs = split_specs(&modal.split_ranges_text);
                (!specs.is_empty()
                    && specs
                        .iter()
                        .all(|spec| page_count(spec, total_pages).is_some()))
                .then_some(specs.len())
            }
        };
        let split = ui
            .horizontal_wrapped(|ui| {
                if let Some(n) = groups {
                    ui.label(
                        RichText::new(crate::trf!("将生成 {n} 份 PDF", "Output files · {n}"))
                            .size(12.0)
                            .color(palette.accent),
                    );
                } else {
                    range_hint(ui, palette, total_pages);
                }
                trailing_button(
                    ui,
                    palette,
                    !busy && groups.is_some(),
                    tr("选择文件夹并拆分…", "Split into folder…"),
                )
            })
            .inner;
        if split
            && let Some(out_dir) = rfd::FileDialog::new()
                .set_title(crate::i18n::tr(
                    "选择拆分文件保存目录",
                    "Choose a folder for the split files",
                ))
                .pick_folder()
        {
            let mode = match modal.split_mode_idx {
                0 => SplitMode::SinglePages,
                1 => SplitMode::EveryNPages(modal.split_every_n.max(1)),
                _ => SplitMode::Ranges(split_specs(&modal.split_ranges_text)),
            };
            actions.push(ToolkitUiAction::Submit(ToolkitRequest::Split {
                input: path.clone(),
                output_dir: out_dir,
                mode,
            }));
        }
    });
}

fn show_merge_tab(
    ui: &mut Ui,
    modal: &mut ToolkitModalState,
    current_path: Option<&PathBuf>,
    busy: bool,
    palette: &YejianPalette,
    actions: &mut Vec<ToolkitUiAction>,
) {
    ui.horizontal_wrapped(|ui| {
        if glass_ui::chip(
            ui,
            Some(IconKind::Plus),
            tr("添加文件…", "Add files…"),
            false,
            palette,
            29.0,
        )
        .clicked()
            && let Some(files) = crate::app::document_dialog()
                .set_title(crate::i18n::tr("选择要合并的文件", "Choose files to merge"))
                .pick_files()
        {
            modal.merge_files.extend(files);
        }
        if let Some(p) = current_path
            && glass_ui::button(ui, tr("加入当前文档", "Add current file"), false, palette)
                .clicked()
        {
            modal.merge_files.push(p.clone());
        }
        if !modal.merge_files.is_empty()
            && glass_ui::lens_chip(ui, tr("清空列表", "Clear list"), false, palette, 28.0).clicked()
        {
            modal.merge_files.clear();
        }
    });

    ui.add_space(8.0);
    if modal.merge_files.is_empty() {
        empty_tool(
            ui,
            palette,
            IconKind::DualPage,
            tr("按顺序合并", "Merge in order"),
            tr(
                "添加至少两份文件，图片、电子书、文稿都可以，保存前可调整顺序。",
                "Add two or more files: PDFs, books, documents or pictures. Reorder them before saving.",
            ),
        );
    } else {
        let mut swap_pair: Option<(usize, usize)> = None;
        let mut remove_idx: Option<usize> = None;
        let len = modal.merge_files.len();

        for (i, path) in modal.merge_files.iter().enumerate() {
            crate::glass_ui::section(ui, palette, Margin::symmetric(8, 5), |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("{}.", i + 1)).monospace());
                    let name = path
                        .file_name()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_else(|| path.display().to_string());
                    let w = (ui.available_width() - 174.0).max(35.0);
                    ui.allocate_ui(vec2(w, 26.0), |ui| {
                        ui.add(egui::Label::new(name).truncate())
                            .on_hover_text(path.display().to_string());
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button(crate::i18n::tr("移除", "Remove")).clicked() {
                            remove_idx = Some(i);
                        }
                        if i + 1 < len && ui.small_button(crate::i18n::tr("下移", "Down")).clicked()
                        {
                            swap_pair = Some((i, i + 1));
                        }
                        if i > 0 && ui.small_button(crate::i18n::tr("上移", "Up")).clicked() {
                            swap_pair = Some((i - 1, i));
                        }
                    });
                });
            });
            ui.add_space(3.0);
        }
        if let Some((a, b)) = swap_pair {
            modal.merge_files.swap(a, b);
        }
        if let Some(idx) = remove_idx {
            modal.merge_files.remove(idx);
        }
    }

    ui.add_space(8.0);
    crate::glass_ui::switch_row(
        ui,
        &mut modal.merge_add_bookmarks,
        tr("为每份文档生成目录书签", "Bookmark each file"),
        palette,
    );
    ui.add_space(8.0);

    let can_merge = !busy && modal.merge_files.len() >= 2;
    if action_button(ui, palette, can_merge, tr("合并并另存…", "Merge and save…"))
        && let Some(out) = rfd::FileDialog::new()
            .set_title(crate::i18n::tr("保存合并后的 PDF", "Save merged PDF"))
            .add_filter(crate::i18n::tr("PDF 文档", "PDF document"), &["pdf"])
            .set_file_name("merged.pdf")
            .save_file()
    {
        actions.push(ToolkitUiAction::Submit(ToolkitRequest::Merge {
            inputs: modal.merge_files.clone(),
            output: out,
            add_bookmarks: modal.merge_add_bookmarks,
        }));
    }
}

fn show_rotate_tab(
    ui: &mut Ui,
    modal: &mut ToolkitModalState,
    current_path: Option<&PathBuf>,
    total_pages: u32,
    busy: bool,
    palette: &YejianPalette,
    actions: &mut Vec<ToolkitUiAction>,
) {
    let Some(path) = current_path else {
        empty_tool(
            ui,
            palette,
            IconKind::RotateCw,
            tr("旋转并另存", "Rotate & save"),
            tr(
                "打开本地文档后，可单独旋转指定页面。",
                "Open a local document to rotate specific pages.",
            ),
        );
        return;
    };
    ui.label(
        RichText::new(tr("目标页面", "Pages to rotate"))
            .strong()
            .size(14.0),
    );
    ui.horizontal_wrapped(|ui| {
        ui.add(
            egui::TextEdit::singleline(&mut modal.rotate_range)
                .desired_width(180.0)
                .margin(Margin::symmetric(8, 6))
                .hint_text(tr("留空旋转全部", "Leave blank for all")),
        );
        if glass_ui::lens_chip(
            ui,
            tr("全部页面", "All pages"),
            modal.rotate_range.trim().is_empty(),
            palette,
            27.0,
        )
        .clicked()
        {
            modal.rotate_range.clear();
        }
    });
    let valid = modal.rotate_range.trim().is_empty()
        || page_count(&modal.rotate_range, total_pages).is_some();
    if !valid {
        range_hint(ui, palette, total_pages);
    }
    ui.add_space(6.0);
    ui.label(RichText::new(tr("旋转角度", "Angle")).strong().size(14.0));
    ui.horizontal_wrapped(|ui| {
        for (degrees, label) in [
            (90, tr("顺时针 90°", "90° clockwise")),
            (180, tr("倒置 180°", "180°")),
            (270, tr("逆时针 90°", "90° counterclockwise")),
        ] {
            if glass_ui::lens_chip(ui, label, modal.rotate_degrees == degrees, palette, 30.0)
                .clicked()
            {
                modal.rotate_degrees = degrees;
            }
        }
    });
    ui.add_space(10.0);
    if action_button(
        ui,
        palette,
        !busy && valid,
        tr("旋转并另存…", "Rotate and save…"),
    ) && let Some(out) = rfd::FileDialog::new()
        .set_title(crate::i18n::tr("保存旋转后的 PDF", "Save rotated PDF"))
        .add_filter(crate::i18n::tr("PDF 文档", "PDF document"), &["pdf"])
        .set_file_name("rotated.pdf")
        .save_file()
    {
        let spec = if modal.rotate_range.trim().is_empty() {
            None
        } else {
            Some(normalized_range(&modal.rotate_range))
        };
        actions.push(ToolkitUiAction::Submit(ToolkitRequest::Rotate {
            input: path.clone(),
            output: out,
            page_spec: spec,
            delta_degrees: modal.rotate_degrees,
        }));
    }
}

fn show_export_images_tab(
    ui: &mut Ui,
    modal: &mut ToolkitModalState,
    active_tab: Option<&DocumentTab>,
    appearance: &AppearanceState,
    busy: bool,
    palette: &YejianPalette,
    actions: &mut Vec<ToolkitUiAction>,
) {
    let Some(tab) = active_tab else {
        ui.label(
            RichText::new(crate::i18n::tr(
                "先打开一份文档，即可导出高清主题页面图片。",
                "Open a document first to export high-resolution themed page images.",
            ))
            .color(palette.text_secondary),
        );
        return;
    };

    ui.label(
        RichText::new(crate::trf!(
            "将使用当前外观（{} · {} · 智能保图：{}）渲染高分辨率页面。", "Pages are rendered at high resolution with the current look ({} · {} · smart images: {}).",
            appearance.background_display_name(),
            if crate::i18n::is_en() { &appearance.paper_ink.name_en } else { &appearance.paper_ink.name_zh },
            if appearance.preserve_images {
                crate::i18n::tr("开", "on")
            } else {
                crate::i18n::tr("关", "off")
            }
        ))
        .size(12.0)
        .color(palette.text_secondary),
    );
    ui.add_space(8.0);

    ui.horizontal_wrapped(|ui| {
        ui.label(tr("导出页码", "Pages"));
        ui.add(
            egui::TextEdit::singleline(&mut modal.export_range)
                .desired_width(152.0)
                .margin(Margin::symmetric(8, 6))
                .hint_text("1-3, 5"),
        );
        if glass_ui::chip(
            ui,
            None,
            tr("仅当前页", "Current page"),
            false,
            palette,
            27.0,
        )
        .clicked()
        {
            modal.export_range = tab.current_page.to_string();
        }
        if glass_ui::chip(ui, None, tr("全部页面", "All pages"), false, palette, 27.0).clicked()
        {
            modal.export_range = format!("1-{}", tab.page_count());
        }
    });
    let count = page_count(&modal.export_range, tab.page_count());
    if count.is_none() {
        range_hint(ui, palette, tab.page_count());
    }
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        ui.label(tr("分辨率", "Resolution"));
        for dpi in [144u32, 216, 288, 360] {
            if glass_ui::lens_chip(
                ui,
                &format!("{dpi} DPI"),
                modal.export_dpi == dpi,
                palette,
                28.0,
            )
            .clicked()
            {
                modal.export_dpi = dpi;
            }
        }
    });
    ui.horizontal_wrapped(|ui| {
        ui.label(tr("图片格式", "Format"));
        for (format, name) in [
            (ImageOutputFormat::Png, tr("PNG 无损", "PNG lossless")),
            (ImageOutputFormat::Webp, "WebP"),
            (ImageOutputFormat::Jpeg, "JPEG (92)"),
        ] {
            if glass_ui::lens_chip(ui, name, modal.export_format == format, palette, 28.0).clicked()
            {
                modal.export_format = format;
            }
        }
    });
    let has_scene = appearance.custom_bg_image.is_none() && appearance.active_preset().is_some();
    ui.add_enabled_ui(has_scene, |ui| {
        let mut enabled = modal.export_include_scene && has_scene;
        if glass_ui::switch_row(
            ui,
            &mut enabled,
            tr("包含背景与阴影", "Include backdrop and shadow"),
            palette,
        )
        .changed()
        {
            modal.export_include_scene = enabled;
        }
    });
    if !has_scene {
        ui.label(
            RichText::new(tr(
                "选择预设背景后可合成场景。",
                "Choose a preset backdrop to include a scene.",
            ))
            .size(12.0)
            .color(palette.text_secondary),
        );
    }
    ui.add_space(6.0);
    if action_button(
        ui,
        palette,
        !busy && count.is_some(),
        tr("选择文件夹并导出…", "Export to folder…"),
    ) && let Some(out_dir) = rfd::FileDialog::new()
        .set_title(crate::i18n::tr(
            "选择导出图片保存目录",
            "Choose a folder for the exported images",
        ))
        .pick_folder()
    {
        let scene_bg = if modal.export_include_scene && has_scene {
            appearance.active_preset()
        } else {
            None
        };
        actions.push(ToolkitUiAction::Submit(ToolkitRequest::ExportImages {
            doc: tab.doc.clone(),
            page_spec: normalized_range(&modal.export_range),
            dpi: modal.export_dpi,
            format: modal.export_format,
            theme: appearance.theme_render_options(),
            include_scene_bg: scene_bg,
            dim_percent: appearance.dim_percent,
            blur_px: appearance.blur_px,
            output_dir: out_dir,
        }));
    }
}

fn show_inspect_tab(
    ui: &mut Ui,
    modal: &mut ToolkitModalState,
    current_path: Option<&PathBuf>,
    busy: bool,
    palette: &YejianPalette,
    actions: &mut Vec<ToolkitUiAction>,
) {
    ui.horizontal_wrapped(|ui| {
        if let Some(p) = current_path
            && action_button(
                ui,
                palette,
                !busy,
                tr("体检当前文档", "Inspect current file"),
            )
        {
            actions.push(ToolkitUiAction::Submit(ToolkitRequest::Inspect {
                input: p.clone(),
            }));
        }
        if ui
            .add_enabled_ui(!busy, |ui| {
                glass_ui::chip(
                    ui,
                    Some(IconKind::OpenFolder),
                    tr("选择文件…", "Choose file…"),
                    current_path.is_none(),
                    palette,
                    30.0,
                )
            })
            .inner
            .clicked()
            && let Some(p) = crate::app::document_dialog().pick_file()
        {
            actions.push(ToolkitUiAction::Submit(ToolkitRequest::Inspect {
                input: p,
            }));
        }
    });

    ui.add_space(10.0);
    if let Some(info) = &modal.inspected_info {
        egui::Grid::new("yejian_inspect_meta")
            .num_columns(2)
            .spacing([12.0, 6.0])
            .max_col_width((ui.available_width() - 140.0).max(108.0))
            .show(ui, |ui| {
                ui.label(
                    RichText::new(crate::i18n::tr("文件名", "File name"))
                        .color(palette.text_secondary),
                );
                ui.label(&info.file_name);
                ui.end_row();

                ui.label(
                    RichText::new(crate::i18n::tr("版本 / 页数", "Version / pages"))
                        .color(palette.text_secondary),
                );
                ui.label(crate::trf!(
                    "PDF {} · {} 页 · {:.2} MB",
                    "PDF {} · {} pages · {:.2} MB",
                    info.pdf_version,
                    info.page_count,
                    info.file_size_bytes as f64 / (1024.0 * 1024.0)
                ));
                ui.end_row();

                ui.label(
                    RichText::new(crate::i18n::tr("加密状态", "Encryption"))
                        .color(palette.text_secondary),
                );
                ui.label(if info.is_encrypted {
                    crate::i18n::tr("已加密", "Encrypted")
                } else {
                    crate::i18n::tr("未加密", "Not encrypted")
                });
                ui.end_row();

                ui.label(RichText::new("SHA-256").color(palette.text_secondary));
                ui.add(egui::Label::new(RichText::new(&info.sha256).monospace().size(11.0)).wrap());
                ui.end_row();

                if let Some(title) = &info.metadata.title {
                    ui.label(
                        RichText::new(crate::i18n::tr("标题", "Title"))
                            .color(palette.text_secondary),
                    );
                    ui.label(title);
                    ui.end_row();
                }
                if let Some(author) = &info.metadata.author {
                    ui.label(
                        RichText::new(crate::i18n::tr("作者", "Author"))
                            .color(palette.text_secondary),
                    );
                    ui.label(author);
                    ui.end_row();
                }
                if let Some(creator) = &info.metadata.creator {
                    ui.label(
                        RichText::new(crate::i18n::tr("创建工具", "Creator"))
                            .color(palette.text_secondary),
                    );
                    ui.label(creator);
                    ui.end_row();
                }
            });

        ui.add_space(10.0);
        ui.label(
            RichText::new(crate::trf!(
                "文档字体列表 ({})",
                "Fonts in document ({})",
                info.fonts.len()
            ))
            .strong()
            .size(12.5),
        );
        ui.add_space(4.0);
        if info.fonts.is_empty() {
            ui.label(
                RichText::new(crate::i18n::tr(
                    "未检测到字体对象。",
                    "No font objects found.",
                ))
                .color(palette.text_muted),
            );
        } else {
            for f in &info.fonts {
                ui.horizontal_wrapped(|ui| {
                    let badge_c = if f.embedded {
                        palette.success
                    } else {
                        palette.accent_warm
                    };
                    ui.label(
                        RichText::new(if f.embedded {
                            crate::i18n::tr("[已嵌入]", "[embedded]")
                        } else {
                            crate::i18n::tr("[外部]", "[external]")
                        })
                        .size(11.0)
                        .color(badge_c),
                    );
                    ui.label(RichText::new(&f.name).monospace().size(11.5));
                    ui.label(
                        RichText::new(format!("({})", f.subtype))
                            .size(11.0)
                            .color(palette.text_muted),
                    );
                });
            }
        }
    } else {
        ui.label(
            RichText::new(
                crate::i18n::tr("点击上方按钮即可查看 PDF 元数据、SHA-256 完整性校验码与全部字体嵌入状态。", "Use the buttons above to see the PDF's metadata, SHA-256 checksum and how every font is embedded."),
            )
            .size(12.0)
            .color(palette.text_muted),
        );
    }
}

fn stage_label(stage: ToolkitProgressStage) -> &'static str {
    match stage {
        ToolkitProgressStage::Extracting => tr("正在提取页面…", "Extracting pages…"),
        ToolkitProgressStage::Splitting => tr("正在拆分 PDF…", "Splitting PDF…"),
        ToolkitProgressStage::Merging => tr("正在合并 PDF…", "Merging PDFs…"),
        ToolkitProgressStage::Rotating => tr("正在旋转页面…", "Rotating pages…"),
        ToolkitProgressStage::Exporting => tr("正在导出图片…", "Exporting images…"),
        ToolkitProgressStage::Inspecting => tr("正在体检文档…", "Inspecting document…"),
    }
}

fn show_busy_footer(
    ui: &mut Ui,
    modal: &ToolkitModalState,
    palette: &YejianPalette,
    actions: &mut Vec<ToolkitUiAction>,
) {
    let status_text = if modal.cancelling {
        tr("正在取消…", "Cancelling…").to_string()
    } else if let Some(progress) = modal.progress {
        let stage = stage_label(progress.stage);
        if progress.total > 0 {
            format!(
                "{stage} ({}/{})",
                progress.completed.min(progress.total),
                progress.total
            )
        } else {
            stage.to_string()
        }
    } else {
        tr("正在后台处理…", "Processing in the background…").to_string()
    };

    ui.vertical(|ui| {
        ui.horizontal_wrapped(|ui| {
            ui.add(egui::Spinner::new().size(15.0).color(palette.accent));
            ui.label(
                RichText::new(status_text)
                    .size(12.0)
                    .color(palette.text_secondary),
            );
            let cancel_label = if modal.cancelling {
                tr("正在取消…", "Cancelling…")
            } else {
                tr("取消", "Cancel")
            };
            if ui
                .add_enabled_ui(!modal.cancelling, |ui| {
                    glass_ui::button(ui, cancel_label, false, palette)
                })
                .inner
                .clicked()
            {
                actions.push(ToolkitUiAction::Cancel);
            }
        });
        ui.add_space(6.0);
        let bar = match modal.progress {
            Some(progress) if progress.total > 0 => {
                let frac = (progress.completed as f32 / progress.total as f32).clamp(0.0, 1.0);
                egui::ProgressBar::new(frac).desired_height(6.0)
            }
            _ => egui::ProgressBar::new(0.0)
                .animate(true)
                .desired_height(6.0),
        };
        ui.add(bar);
    });
}

fn show_outcome_banner(
    ui: &mut Ui,
    outcome: &ToolkitOutcome,
    palette: &YejianPalette,
    actions: &mut Vec<ToolkitUiAction>,
) {
    match outcome {
        ToolkitOutcome::SingleOutput { title, summary } => {
            ui.label(
                RichText::new(format!("✓ {title}"))
                    .color(palette.success)
                    .strong(),
            );
            ui.label(
                RichText::new(crate::trf!(
                    "输出：{} ({} 页, {:.1} KB)",
                    "Output: {} ({} pages, {:.1} KB)",
                    summary.output_path.display(),
                    summary.page_count,
                    summary.size_bytes as f64 / 1024.0
                ))
                .size(11.5)
                .color(palette.text_secondary),
            );
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                if glass_ui::button(
                    ui,
                    tr("在页间中打开", "Open in Yejian"),
                    true,
                    palette,
                )
                .clicked()
                {
                    actions.push(ToolkitUiAction::OpenOutput(summary.output_path.clone()));
                }
                if glass_ui::button(
                    ui,
                    tr("在文件夹中显示", "Reveal in folder"),
                    false,
                    palette,
                )
                .clicked()
                {
                    actions.push(ToolkitUiAction::RevealPath(summary.output_path.clone()));
                }
                if glass_ui::button(ui, tr("复制路径", "Copy path"), false, palette).clicked() {
                    actions.push(ToolkitUiAction::CopyPath(summary.output_path.clone()));
                }
            });
        }
        ToolkitOutcome::MultiOutput { title, summaries } => {
            ui.label(
                RichText::new(format!("✓ {title}"))
                    .color(palette.success)
                    .strong(),
            );
            let output_dir = summaries
                .first()
                .and_then(|first| first.output_path.parent())
                .map(PathBuf::from);
            if let Some(dir) = &output_dir {
                ui.label(
                    RichText::new(crate::trf!(
                        "输出目录：{}",
                        "Output folder: {}",
                        dir.display()
                    ))
                    .size(11.5)
                    .color(palette.text_secondary),
                );
            }
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                if let Some(first) = summaries.first()
                    && glass_ui::button(
                        ui,
                        tr("打开第一个 PDF", "Open first PDF"),
                        true,
                        palette,
                    )
                    .clicked()
                {
                    actions.push(ToolkitUiAction::OpenOutput(first.output_path.clone()));
                }
                if let Some(dir) = &output_dir {
                    if glass_ui::button(ui, tr("打开目录", "Reveal folder"), false, palette)
                        .clicked()
                    {
                        actions.push(ToolkitUiAction::RevealPath(dir.clone()));
                    }
                    if glass_ui::button(
                        ui,
                        tr("复制目录路径", "Copy folder path"),
                        false,
                        palette,
                    )
                    .clicked()
                    {
                        actions.push(ToolkitUiAction::CopyPath(dir.clone()));
                    }
                }
            });
        }
        ToolkitOutcome::ExportedImages {
            output_dir,
            count,
            format,
        } => {
            ui.label(
                RichText::new(crate::trf!(
                    "✓ 已导出 {count} 张高清 {} 图片",
                    "✓ Exported {count} HD {} images",
                    format.as_str().to_uppercase()
                ))
                .color(palette.success)
                .strong(),
            );
            ui.label(
                RichText::new(crate::trf!("目录：{}", "Folder: {}", output_dir.display()))
                    .size(11.5)
                    .color(palette.text_secondary),
            );
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                if glass_ui::button(ui, tr("打开目录", "Reveal folder"), true, palette).clicked() {
                    actions.push(ToolkitUiAction::RevealPath(output_dir.clone()));
                }
                if glass_ui::button(
                    ui,
                    tr("复制目录路径", "Copy folder path"),
                    false,
                    palette,
                )
                .clicked()
                {
                    actions.push(ToolkitUiAction::CopyPath(output_dir.clone()));
                }
            });
        }
        ToolkitOutcome::Inspected(info) => {
            ui.label(
                RichText::new(crate::trf!(
                    "✓ 文档体检完成：{}（{} 页，{} 种字体）",
                    "✓ Inspection complete: {} ({} pages, {} fonts)",
                    info.file_name,
                    info.page_count,
                    info.fonts.len()
                ))
                .color(palette.success),
            );
        }
        ToolkitOutcome::Cancelled {
            completed_count,
            output_dir,
        } => {
            let msg = if *completed_count > 0 {
                crate::trf!(
                    "已取消操作（已写入 {completed_count} 个文件）",
                    "Operation cancelled ({completed_count} files written)"
                )
            } else {
                tr("已取消操作。", "Operation cancelled.").to_string()
            };
            ui.label(
                RichText::new(msg)
                    .color(palette.accent_warm)
                    .size(12.0)
                    .strong(),
            );
            if *completed_count > 0
                && let Some(dir) = output_dir
            {
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    if glass_ui::button(ui, tr("打开目录", "Reveal folder"), false, palette)
                        .clicked()
                    {
                        actions.push(ToolkitUiAction::RevealPath(dir.clone()));
                    }
                    if glass_ui::button(
                        ui,
                        tr("复制目录路径", "Copy folder path"),
                        false,
                        palette,
                    )
                    .clicked()
                    {
                        actions.push(ToolkitUiAction::CopyPath(dir.clone()));
                    }
                });
            }
        }
        ToolkitOutcome::Error(kind) => {
            let msg = crate::i18n::toolkit_error(*kind);
            ui.label(
                RichText::new(crate::trf!("操作失败：{msg}", "Failed: {msg}"))
                    .color(palette.danger)
                    .size(12.0),
            );
        }
    }
}

fn empty_tool(ui: &mut Ui, palette: &YejianPalette, icon: IconKind, title: &str, hint: &str) {
    ui.add_space(20.0);
    ui.vertical_centered(|ui| {
        let (r, _) = ui.allocate_exact_size(Vec2::splat(54.0), Sense::hover());
        ui.painter()
            .circle_filled(r.center(), 26.0, palette.accent.gamma_multiply(0.1));
        paint_icon(ui.painter(), r.shrink(13.0), icon, palette.accent);
        ui.add_space(6.0);
        ui.label(
            RichText::new(title)
                .strong()
                .size(16.0)
                .color(palette.text_primary),
        );
        ui.label(RichText::new(hint).size(13.0).color(palette.text_secondary));
    });
    ui.add_space(20.0);
}

fn trailing_button(ui: &mut Ui, palette: &YejianPalette, enabled: bool, label: &str) -> bool {
    if ui.available_width() > 162.0 {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            action_button(ui, palette, enabled, label)
        })
        .inner
    } else {
        action_button(ui, palette, enabled, label)
    }
}

fn action_button(ui: &mut Ui, palette: &YejianPalette, enabled: bool, label: &str) -> bool {
    ui.add_enabled_ui(enabled, |ui| glass_ui::button(ui, label, true, palette))
        .inner
        .clicked()
}

fn normalized_range(input: &str) -> String {
    input
        .trim()
        .replace(['，', '、'], ",")
        .replace(['–', '—', '－'], "-")
}

fn split_specs(input: &str) -> Vec<String> {
    input
        .split([';', '；'])
        .map(normalized_range)
        .filter(|s| !s.is_empty())
        .collect()
}

fn page_count(input: &str, total: u32) -> Option<usize> {
    yejian_core::parse_page_ranges(&normalized_range(input), total)
        .ok()
        .map(|pages| pages.len())
}

fn range_hint(ui: &mut Ui, palette: &YejianPalette, total: u32) {
    ui.label(
        RichText::new(crate::trf!(
            "请检查页码，范围为 1–{total}。",
            "Check the page range (1–{total})."
        ))
        .size(12.0)
        .color(palette.danger),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn range_preview_and_submission_share_the_same_normalization() {
        assert_eq!(page_count(" 1–3，5、6 ", 6), Some(5));
        assert_eq!(page_count("2-1,1", 3), Some(3));
        assert_eq!(page_count("1，4", 3), None);
        assert_eq!(page_count(" ", 1), None);
        assert_eq!(split_specs("1—3； 5，4; "), ["1-3", "5,4"]);
    }

    #[test]
    fn toolkit_footer_renders_busy_progress_and_outcome_actions_at_min_width() {
        let ctx = egui::Context::default();
        let palette = crate::style::YejianPalette::for_polarity(false);
        let appearance = AppearanceState::default();

        // 1. Busy state with determinate progress at narrow width (304px screen -> 224px modal)
        let mut modal = ToolkitModalState {
            open: true,
            progress: Some(crate::state::ToolkitProgressState {
                completed: 2,
                total: 5,
                stage: ToolkitProgressStage::Exporting,
            }),
            ..ToolkitModalState::default()
        };
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(304.0, 600.0),
            )),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input.clone(), |ui| {
            let _ = show_toolkit_modal(ui.ctx(), &mut modal, None, &appearance, true, &palette);
        });
        out.textures_delta.clear();

        // 2. SingleOutput, MultiOutput, ExportedImages, Cancelled, Error outcomes all render cleanly
        let outcomes = vec![
            ToolkitOutcome::SingleOutput {
                title: "Extracted".to_string(),
                summary: yejian_core::ToolkitOutputSummary {
                    output_path: PathBuf::from("/tmp/out.pdf"),
                    page_count: 2,
                    size_bytes: 2048,
                    sha256: "abc".to_string(),
                },
            },
            ToolkitOutcome::MultiOutput {
                title: "Split".to_string(),
                summaries: vec![yejian_core::ToolkitOutputSummary {
                    output_path: PathBuf::from("/tmp/split/doc_part001.pdf"),
                    page_count: 1,
                    size_bytes: 1024,
                    sha256: "def".to_string(),
                }],
            },
            ToolkitOutcome::ExportedImages {
                output_dir: PathBuf::from("/tmp/images"),
                count: 3,
                format: ImageOutputFormat::Png,
            },
            ToolkitOutcome::Cancelled {
                completed_count: 2,
                output_dir: Some(PathBuf::from("/tmp/images")),
            },
            ToolkitOutcome::Error(crate::i18n::ToolkitErrorKind::InvalidPageRange),
        ];
        for outcome in outcomes {
            modal.last_outcome = Some(outcome);
            let mut out = ctx.run_ui(input.clone(), |ui| {
                let _ =
                    show_toolkit_modal(ui.ctx(), &mut modal, None, &appearance, false, &palette);
            });
            out.textures_delta.clear();
        }
    }
}
