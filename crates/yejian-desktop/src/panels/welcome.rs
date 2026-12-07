//! Serene Welcome & Recent Books Shelf shown when no document tab is open.

use std::path::PathBuf;

use eframe::egui::{
    self, Color32, CornerRadius, Margin, RichText, Sense, TextureHandle, Ui, Vec2, vec2,
};
use yejian_core::{BookReadingStats, DocumentMemory};

use crate::glass::Surface;
use crate::glass_ui;
use crate::icons::{IconKind, draw_yejian_seal};
use crate::style::YejianPalette;

#[derive(Debug, Clone)]
pub enum WelcomeAction {
    OpenFileDialog,
    OpenSample,
    OpenRecentPath(PathBuf),
}

#[allow(clippy::too_many_arguments)]
pub fn show_welcome_shelf(
    ui: &mut Ui,
    recent_books: &[BookReadingStats],
    recent_memories: &[DocumentMemory],
    bg_texture: Option<&TextureHandle>,
    bg_fallback_color: Color32,
    palette: &YejianPalette,
    backend_name: &str,
) -> Vec<WelcomeAction> {
    let mut actions = Vec::new();
    let full_rect = ui.available_rect_before_wrap();
    // The window-wide backdrop is already painted behind the shelf.
    let _ = (bg_texture, bg_fallback_color);

    egui::ScrollArea::vertical()
        .id_salt("yejian_welcome_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let content_w = 720.0f32.min((full_rect.width() - 48.0).max(360.0));
            ui.vertical_centered(|ui| {
                ui.add_space(((full_rect.height() - 480.0) * 0.25).clamp(28.0, 92.0));

                // Hero: a frosted glass card holding the seal, title and primary actions.
                let hero_w = 460.0f32.min(content_w);
                let pad_x = ((ui.available_width() - hero_w) * 0.5).max(0.0);
                ui.horizontal(|ui| {
                ui.add_space(pad_x);
                glass_ui::card(
                    ui,
                    palette.glass(Surface::Panel).radius(30.0),
                    Margin::symmetric(28, 26),
                    |ui| {
                ui.set_width(hero_w - 56.0);
                ui.vertical_centered(|ui| {
                // Iconic vermilion seal
                let (seal_rect, _) = ui.allocate_exact_size(Vec2::splat(58.0), Sense::hover());
                draw_yejian_seal(ui.painter(), seal_rect);

                ui.add_space(16.0);
                ui.label(
                    RichText::new(crate::i18n::tr("页间 · 静心阅读", "Yejian · quiet reading"))
                        .size(26.0)
                        .strong()
                        .color(palette.text_primary),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new(crate::i18n::tr("把时间还给文字 — 原生 Rust Retina 超清 PDF 阅读器", "Give your time back to the words — a native Rust high-DPI PDF reader"))
                        .size(13.5)
                        .color(palette.text_secondary),
                );

                ui.add_space(22.0);
                // Primary action buttons
                ui.horizontal(|ui| {
                    let row_w = 300.0;
                    let pad = ((ui.available_width() - row_w) * 0.5).max(0.0);
                    ui.add_space(pad);
                    ui.spacing_mut().item_spacing.x = 12.0;
                    if glass_ui::chip(
                        ui,
                        Some(IconKind::OpenFolder),
                        crate::i18n::tr("打开本地 PDF", "Open a PDF"),
                        true,
                        palette,
                        40.0,
                    )
                    .on_hover_text("⌘O / Ctrl+O")
                    .clicked()
                    {
                        actions.push(WelcomeAction::OpenFileDialog);
                    }
                    if glass_ui::chip(ui, None, crate::i18n::tr("打开示例文档", "Open sample"), false, palette, 40.0).clicked() {
                        actions.push(WelcomeAction::OpenSample);
                    }
                });

                ui.add_space(14.0);
                ui.label(
                    RichText::new(crate::trf!(
                        "或将任意 PDF 文件直接拖入窗口 · 当前渲染引擎：{backend_name}", "Or drop any PDF into the window · engine: {backend_name}"
                    ))
                    .size(11.5)
                    .color(palette.text_muted),
                );
                });
                    },
                );
                });

                ui.add_space(30.0);

                // Recent Books Shelf (merges stats + memory entries with valid local file paths)
                let shelf_items = collect_shelf_items(recent_books, recent_memories);
                if !shelf_items.is_empty() {
                    ui.allocate_ui(vec2(content_w, 0.0), |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(crate::i18n::tr("最近书架", "Recent shelf"))
                                    .size(14.0)
                                    .strong()
                                    .color(palette.text_primary),
                            );
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.label(
                                    RichText::new("RECENTLY READ")
                                        .size(10.0)
                                        .color(palette.text_muted),
                                );
                            });
                        });
                        ui.add_space(8.0);

                        let cols = 2usize;
                        let gap = 12.0;
                        let card_w = ((content_w - gap) / cols as f32).max(200.0);
                        for chunk in shelf_items.chunks(cols) {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = gap;
                                for item in chunk {
                                    let resp = glass_ui::card(
                                        ui,
                                        palette.glass(Surface::Float).radius(18.0).frost(true),
                                        Margin::same(14),
                                        |ui| {
                                            ui.set_width(card_w - 24.0);
                                            ui.vertical(|ui| {
                                                ui.label(
                                                    RichText::new(&item.file_name)
                                                        .size(13.0)
                                                        .strong()
                                                        .color(palette.text_primary),
                                                );
                                                ui.add_space(3.0);
                                                ui.label(
                                                    RichText::new(&item.subtitle)
                                                        .size(11.5)
                                                        .color(palette.text_secondary),
                                                );
                                                ui.add_space(8.0);
                                                // Progress bar
                                                let (bar_r, _) = ui.allocate_exact_size(
                                                    vec2(ui.available_width(), 4.0),
                                                    Sense::hover(),
                                                );
                                                ui.painter().rect_filled(
                                                    bar_r,
                                                    CornerRadius::same(2),
                                                    palette.card_hover,
                                                );
                                                let fill_w =
                                                    (bar_r.width() * item.progress.clamp(0.0, 1.0))
                                                        .max(4.0);
                                                let fill_r = egui::Rect::from_min_size(
                                                    bar_r.min,
                                                    vec2(fill_w, bar_r.height()),
                                                );
                                                ui.painter().rect_filled(
                                                    fill_r,
                                                    CornerRadius::same(2),
                                                    palette.accent,
                                                );
                                            });
                                        },
                                    )
                                    .response
                                    .interact(Sense::click());
                                    if resp.hovered() {
                                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                    }
                                    if resp
                                        .on_hover_text(item.path.display().to_string())
                                        .clicked()
                                    {
                                        actions.push(WelcomeAction::OpenRecentPath(
                                            item.path.clone(),
                                        ));
                                    }
                                }
                            });
                            ui.add_space(10.0);
                        }
                    });
                }

                ui.add_space(28.0);
                ui.label(
                    RichText::new(crate::i18n::tr("快捷键：⌘O 打开 · B 外观 · T 侧栏 · D 双页 · ⌘F 搜索 · R 阅读尺 · ⌘K 工具箱 · F 全屏", "Shortcuts: ⌘O open · B look · T sidebar · D spread · ⌘F search · R ruler · ⌘K toolbox · F full screen"))
                        .size(11.0)
                        .color(palette.text_muted),
                );
                ui.add_space(28.0);
            });
        });

    actions
}

struct ShelfBookItem {
    file_name: String,
    path: PathBuf,
    subtitle: String,
    progress: f32,
}

fn collect_shelf_items(
    books: &[BookReadingStats],
    memories: &[DocumentMemory],
) -> Vec<ShelfBookItem> {
    let mut out = Vec::new();
    let mut seen_paths = std::collections::HashSet::new();

    for mem in memories {
        let Some(p_str) = mem.file_path.as_deref() else {
            continue;
        };
        let path = PathBuf::from(p_str);
        if !path.is_file() || !seen_paths.insert(path.clone()) {
            continue;
        }
        let total = mem.total_pages.unwrap_or(1).max(1);
        let progress = (mem.last_page as f32 / total as f32).clamp(0.0, 1.0);
        out.push(ShelfBookItem {
            file_name: mem.file_name.clone(),
            path,
            subtitle: crate::trf!(
                "上次阅读：第 {} / {} 页",
                "Last read: page {} / {}",
                mem.last_page,
                total
            ),
            progress,
        });
        if out.len() >= 6 {
            return out;
        }
    }

    for book in books {
        let Some(p_str) = book.file_path.as_deref() else {
            continue;
        };
        let path = PathBuf::from(p_str);
        if !path.is_file() || !seen_paths.insert(path.clone()) {
            continue;
        }
        let mins = (book.total_duration_secs / 60).max(1);
        out.push(ShelfBookItem {
            file_name: book.file_name.clone(),
            path,
            subtitle: crate::trf!(
                "已读 {}/{} 页 · 累计 {} 分钟",
                "Read {}/{} pages · {} min total",
                book.pages_visited.len(),
                book.total_pages.max(1),
                mins
            ),
            progress: book.progress_ratio(),
        });
        if out.len() >= 6 {
            break;
        }
    }

    out
}
