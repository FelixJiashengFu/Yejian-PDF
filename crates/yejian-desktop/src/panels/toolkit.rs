//! PDF Toolbox Modal (`Ctrl/Cmd+K`) built on `yejian_core::toolkit`:
//! - Extract page ranges
//! - Split PDF (SinglePages / EveryNPages / Custom Ranges)
//! - Merge multiple PDFs (with optional per-file bookmarks)
//! - Rotate pages & save
//! - Export High-DPI themed PNG / WebP / JPEG images
//! - Inspect PDF metadata, SHA-256 checksum, and embedded fonts.

use std::path::PathBuf;

use eframe::egui::{self, Color32, Margin, RichText, Ui};
use yejian_core::{ImageOutputFormat, SplitMode};

use crate::glass::Surface;
use crate::state::{AppearanceState, DocumentTab, ToolkitModalState, ToolkitTab};
use crate::style::YejianPalette;
use crate::worker::{ToolkitOutcome, ToolkitRequest};

#[derive(Clone)]
pub enum ToolkitUiAction {
    Close,
    Submit(ToolkitRequest),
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
                    .cover(0.95),
                Margin::same(20),
                |ui| {
                    ui.set_width(620.0);
                    // Header: title + close
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 1.0;
                            ui.label(
                                RichText::new("PDF 工具箱")
                                    .size(19.0)
                                    .strong()
                                    .color(palette.text_primary),
                            );
                            ui.label(
                                RichText::new("YEJIAN TOOLKIT · 全部在本机离线完成")
                                    .size(10.0)
                                    .color(palette.text_muted),
                            );
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                            if crate::glass_ui::close_button(ui, "关闭工具箱 (Esc)", palette)
                                .clicked()
                            {
                                open_flag = false;
                            }
                        });
                    });
                    ui.add_space(12.0);

                    // Segmented navigation tabs
                    let tabs = [
                        (ToolkitTab::ExtractSplit, "提取与拆分"),
                        (ToolkitTab::Merge, "合并 PDF"),
                        (ToolkitTab::Rotate, "旋转保存"),
                        (ToolkitTab::ExportImages, "高清导出"),
                        (ToolkitTab::Inspect, "文档体检"),
                    ];
                    let current = tabs.iter().position(|(t, _)| *t == modal.tab).unwrap_or(0);
                    let segs: Vec<crate::glass_ui::Seg<'_>> = tabs
                        .iter()
                        .map(|(_, l)| crate::glass_ui::Seg::text(l))
                        .collect();
                    if let Some(i) = crate::glass_ui::segmented(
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

                    ui.add_space(14.0);

                    let current_path = active_tab.and_then(|t| t.file_path.clone());
                    let total_pages = active_tab.map(|t| t.page_count()).unwrap_or(0);

                    egui::ScrollArea::vertical()
                        .max_height(310.0)
                        .auto_shrink([false, false])
                        .show(ui, |ui| match modal.tab {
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
                        });

                    ui.add_space(10.0);
                    crate::glass_ui::hdivider(ui, palette);
                    ui.add_space(8.0);

                    // Live status / outcome banner
                    if busy {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(
                                RichText::new("正在后台执行 PDF 操作...")
                                    .color(palette.accent_warm),
                            );
                        });
                    } else if let Some(outcome) = &modal.last_outcome {
                        show_outcome_banner(ui, outcome, palette);
                    } else {
                        ui.label(
                    RichText::new(
                        "所有 PDF 工具均在本地离线执行，由纯 Rust `lopdf` + `PDFium` 驱动。",
                    )
                    .size(11.5)
                    .color(palette.text_muted),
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
        ui.label(
            RichText::new("请先打开一个本地磁盘上的 PDF 文档，即可进行页面提取与拆分。")
                .color(palette.text_secondary),
        );
        return;
    };

    ui.label(
        RichText::new(format!(
            "当前源文件：{}（共 {} 页）",
            path.file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default(),
            total_pages
        ))
        .size(12.0)
        .color(palette.text_secondary),
    );
    ui.add_space(8.0);

    // Card 1: Extract page range
    crate::glass_ui::section(ui, palette, Margin::same(10), |ui| {
        ui.label(RichText::new("1. 按页码范围提取为新 PDF").strong());
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label("页码范围：");
            ui.add(
                egui::TextEdit::singleline(&mut modal.extract_range)
                    .desired_width(220.0)
                    .hint_text("例如 1-3,5,8-10"),
            );
            if ui
                .add_enabled(!busy, egui::Button::new("提取并另存为..."))
                .clicked()
                && let Some(out) = rfd::FileDialog::new()
                    .set_title("保存提取后的 PDF")
                    .add_filter("PDF 文档", &["pdf"])
                    .set_file_name("extracted.pdf")
                    .save_file()
            {
                actions.push(ToolkitUiAction::Submit(ToolkitRequest::Extract {
                    input: path.clone(),
                    output: out,
                    page_spec: modal.extract_range.clone(),
                }));
            }
        });
    });

    ui.add_space(10.0);

    // Card 2: Split PDF
    crate::glass_ui::section(ui, palette, Margin::same(10), |ui| {
        ui.label(RichText::new("2. 批量拆分为多个 PDF 文件").strong());
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.radio_value(&mut modal.split_mode_idx, 0, "每页拆为单独文件");
            ui.radio_value(&mut modal.split_mode_idx, 1, "每 N 页一份");
            ui.radio_value(&mut modal.split_mode_idx, 2, "自定义多段范围");
        });
        ui.add_space(6.0);
        if modal.split_mode_idx == 1 {
            ui.horizontal(|ui| {
                ui.label("每份页数：");
                ui.add(egui::DragValue::new(&mut modal.split_every_n).range(1..=500));
            });
        } else if modal.split_mode_idx == 2 {
            ui.horizontal(|ui| {
                ui.label("范围列表（分号分隔）：");
                ui.add(
                    egui::TextEdit::singleline(&mut modal.split_ranges_text)
                        .desired_width(240.0)
                        .hint_text("1-2; 3-5; 6-10"),
                );
            });
        }
        ui.add_space(6.0);
        if ui
            .add_enabled(!busy, egui::Button::new("选择输出目录并拆分..."))
            .clicked()
            && let Some(out_dir) = rfd::FileDialog::new()
                .set_title("选择拆分文件保存目录")
                .pick_folder()
        {
            let mode = match modal.split_mode_idx {
                0 => SplitMode::SinglePages,
                1 => SplitMode::EveryNPages(modal.split_every_n.max(1)),
                _ => {
                    let specs = modal
                        .split_ranges_text
                        .split(';')
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect();
                    SplitMode::Ranges(specs)
                }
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
    ui.horizontal(|ui| {
        if ui.button("+ 添加 PDF 文件...").clicked()
            && let Some(files) = rfd::FileDialog::new()
                .set_title("选择要合并的 PDF 文件")
                .add_filter("PDF 文档", &["pdf"])
                .pick_files()
        {
            modal.merge_files.extend(files);
        }
        if let Some(p) = current_path
            && ui.button("加入当前打开的文档").clicked()
        {
            modal.merge_files.push(p.clone());
        }
        if !modal.merge_files.is_empty() && ui.button("清空列表").clicked() {
            modal.merge_files.clear();
        }
    });

    ui.add_space(8.0);
    if modal.merge_files.is_empty() {
        ui.label(
            RichText::new("尚未添加待合并的 PDF。请点击上方按钮按顺序添加至少 2 个 PDF 文件。")
                .size(12.0)
                .color(palette.text_muted),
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
                    ui.label(name);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("移除").clicked() {
                            remove_idx = Some(i);
                        }
                        if i + 1 < len && ui.small_button("下移").clicked() {
                            swap_pair = Some((i, i + 1));
                        }
                        if i > 0 && ui.small_button("上移").clicked() {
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
        "为每个输入 PDF 自动生成一级目录书签",
        palette,
    );
    ui.add_space(8.0);

    let can_merge = !busy && modal.merge_files.len() >= 2;
    if ui
        .add_enabled(can_merge, egui::Button::new("合并并保存为新 PDF..."))
        .clicked()
        && let Some(out) = rfd::FileDialog::new()
            .set_title("保存合并后的 PDF")
            .add_filter("PDF 文档", &["pdf"])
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
        ui.label(
            RichText::new("请先打开一个本地磁盘上的 PDF 文档，再执行永久旋转保存。")
                .color(palette.text_secondary),
        );
        return;
    };

    ui.label(
        RichText::new(format!("文档共 {} 页（留空表示旋转全部页面）", total_pages))
            .size(12.0)
            .color(palette.text_secondary),
    );
    ui.add_space(8.0);

    ui.horizontal(|ui| {
        ui.label("目标页码：");
        ui.add(
            egui::TextEdit::singleline(&mut modal.rotate_range)
                .desired_width(200.0)
                .hint_text("留空 = 全部页面，或如 1,3-5"),
        );
    });
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.label("旋转角度：");
        ui.radio_value(&mut modal.rotate_degrees, 90, "顺时针 90°");
        ui.radio_value(&mut modal.rotate_degrees, 180, "倒置 180°");
        ui.radio_value(&mut modal.rotate_degrees, 270, "逆时针 90°");
    });
    ui.add_space(10.0);

    if ui
        .add_enabled(!busy, egui::Button::new("旋转并另存为 PDF..."))
        .clicked()
        && let Some(out) = rfd::FileDialog::new()
            .set_title("保存旋转后的 PDF")
            .add_filter("PDF 文档", &["pdf"])
            .set_file_name("rotated.pdf")
            .save_file()
    {
        let spec = if modal.rotate_range.trim().is_empty() {
            None
        } else {
            Some(modal.rotate_range.trim().to_string())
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
            RichText::new("请先打开一个 PDF 文档即可导出高清主题页面图片。")
                .color(palette.text_secondary),
        );
        return;
    };

    ui.label(
        RichText::new(format!(
            "将使用当前外观（{} · {} · 智能保图：{}）渲染高分辨率页面。",
            appearance.background_display_name(),
            appearance.paper_ink.name_zh,
            if appearance.preserve_images {
                "开"
            } else {
                "关"
            }
        ))
        .size(12.0)
        .color(palette.text_secondary),
    );
    ui.add_space(8.0);

    ui.horizontal(|ui| {
        ui.label("导出页码：");
        ui.add(
            egui::TextEdit::singleline(&mut modal.export_range)
                .desired_width(180.0)
                .hint_text(format!("1-{}", tab.page_count().min(5))),
        );
        if ui.small_button("仅当前页").clicked() {
            modal.export_range = tab.current_page.to_string();
        }
        if ui.small_button("全部页面").clicked() {
            modal.export_range = format!("1-{}", tab.page_count());
        }
    });

    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.label("分辨率 DPI：");
        for dpi in [144u32, 216, 288, 360] {
            ui.radio_value(&mut modal.export_dpi, dpi, format!("{dpi} DPI"));
        }
    });

    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.label("图片格式：");
        ui.radio_value(
            &mut modal.export_format,
            ImageOutputFormat::Png,
            "PNG（无损推荐）",
        );
        ui.radio_value(&mut modal.export_format, ImageOutputFormat::Webp, "WebP");
        ui.radio_value(
            &mut modal.export_format,
            ImageOutputFormat::Jpeg,
            "JPEG (92)",
        );
    });

    ui.add_space(6.0);
    crate::glass_ui::switch_row(
        ui,
        &mut modal.export_include_scene,
        "合成当前阅读场景背景与柔和阴影",
        palette,
    );
    ui.add_space(10.0);

    if ui
        .add_enabled(!busy, egui::Button::new("选择导出目录并生成高清图片..."))
        .clicked()
        && let Some(out_dir) = rfd::FileDialog::new()
            .set_title("选择导出图片保存目录")
            .pick_folder()
    {
        let scene_bg = if modal.export_include_scene {
            appearance.active_preset()
        } else {
            None
        };
        actions.push(ToolkitUiAction::Submit(ToolkitRequest::ExportImages {
            doc: tab.doc.clone(),
            page_spec: modal.export_range.clone(),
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
    ui.horizontal(|ui| {
        if let Some(p) = current_path
            && ui
                .add_enabled(!busy, egui::Button::new("体检当前 PDF 文档"))
                .clicked()
        {
            actions.push(ToolkitUiAction::Submit(ToolkitRequest::Inspect {
                input: p.clone(),
            }));
        }
        if ui
            .add_enabled(!busy, egui::Button::new("选择任意本地 PDF 体检..."))
            .clicked()
            && let Some(p) = rfd::FileDialog::new()
                .add_filter("PDF 文档", &["pdf"])
                .pick_file()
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
            .spacing([12.0, 4.0])
            .show(ui, |ui| {
                ui.label(RichText::new("文件名").color(palette.text_secondary));
                ui.label(&info.file_name);
                ui.end_row();

                ui.label(RichText::new("版本 / 页数").color(palette.text_secondary));
                ui.label(format!(
                    "PDF {} · {} 页 · {:.2} MB",
                    info.pdf_version,
                    info.page_count,
                    info.file_size_bytes as f64 / (1024.0 * 1024.0)
                ));
                ui.end_row();

                ui.label(RichText::new("加密状态").color(palette.text_secondary));
                ui.label(if info.is_encrypted {
                    "已加密"
                } else {
                    "未加密"
                });
                ui.end_row();

                ui.label(RichText::new("SHA-256").color(palette.text_secondary));
                ui.label(RichText::new(&info.sha256).monospace().size(11.0));
                ui.end_row();

                if let Some(title) = &info.metadata.title {
                    ui.label(RichText::new("标题").color(palette.text_secondary));
                    ui.label(title);
                    ui.end_row();
                }
                if let Some(author) = &info.metadata.author {
                    ui.label(RichText::new("作者").color(palette.text_secondary));
                    ui.label(author);
                    ui.end_row();
                }
                if let Some(creator) = &info.metadata.creator {
                    ui.label(RichText::new("创建工具").color(palette.text_secondary));
                    ui.label(creator);
                    ui.end_row();
                }
            });

        ui.add_space(10.0);
        ui.label(
            RichText::new(format!("文档字体列表 ({})", info.fonts.len()))
                .strong()
                .size(12.5),
        );
        ui.add_space(4.0);
        if info.fonts.is_empty() {
            ui.label(RichText::new("未检测到字体对象。").color(palette.text_muted));
        } else {
            for f in &info.fonts {
                ui.horizontal(|ui| {
                    let badge_c = if f.embedded {
                        palette.success
                    } else {
                        palette.accent_warm
                    };
                    ui.label(
                        RichText::new(if f.embedded {
                            "[已嵌入]"
                        } else {
                            "[外部]"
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
                "点击上方按钮即可查看 PDF 元数据、SHA-256 完整性校验码与全部字体嵌入状态。",
            )
            .size(12.0)
            .color(palette.text_muted),
        );
    }
}

fn show_outcome_banner(ui: &mut Ui, outcome: &ToolkitOutcome, palette: &YejianPalette) {
    match outcome {
        ToolkitOutcome::SingleOutput { title, summary } => {
            ui.label(
                RichText::new(format!("✓ {title}"))
                    .color(palette.success)
                    .strong(),
            );
            ui.label(
                RichText::new(format!(
                    "输出：{} ({} 页, {:.1} KB)",
                    summary.output_path.display(),
                    summary.page_count,
                    summary.size_bytes as f64 / 1024.0
                ))
                .size(11.5)
                .color(palette.text_secondary),
            );
        }
        ToolkitOutcome::MultiOutput { title, summaries } => {
            ui.label(
                RichText::new(format!("✓ {title}"))
                    .color(palette.success)
                    .strong(),
            );
            if let Some(first) = summaries.first()
                && let Some(dir) = first.output_path.parent()
            {
                ui.label(
                    RichText::new(format!("输出目录：{}", dir.display()))
                        .size(11.5)
                        .color(palette.text_secondary),
                );
            }
        }
        ToolkitOutcome::ExportedImages {
            output_dir,
            count,
            format,
        } => {
            ui.label(
                RichText::new(format!(
                    "✓ 已导出 {count} 张高清 {} 图片",
                    format.as_str().to_uppercase()
                ))
                .color(palette.success)
                .strong(),
            );
            ui.label(
                RichText::new(format!("目录：{}", output_dir.display()))
                    .size(11.5)
                    .color(palette.text_secondary),
            );
        }
        ToolkitOutcome::Inspected(info) => {
            ui.label(
                RichText::new(format!(
                    "✓ 文档体检完成：{}（{} 页，{} 种字体）",
                    info.file_name,
                    info.page_count,
                    info.fonts.len()
                ))
                .color(palette.success),
            );
        }
        ToolkitOutcome::Error(err) => {
            ui.label(
                RichText::new(format!("操作失败：{err}"))
                    .color(palette.danger)
                    .size(12.0),
            );
        }
    }
    let _ = Color32::TRANSPARENT;
}
