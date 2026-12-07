//! Serene Welcome & Recent Books Shelf shown when no document tab is open.

use std::path::PathBuf;

use eframe::egui::{
    self, Color32, CornerRadius, Margin, RichText, Sense, Stroke, StrokeKind, TextureHandle, Ui,
    Vec2, vec2,
};
use yejian_core::{BookReadingStats, DocumentMemory};

use crate::icons::draw_yejian_seal;
use crate::style::{YEJIAN_SEAL_BG, YejianPalette};
use crate::viewport::paint_scene_background;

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
    paint_scene_background(ui.painter(), full_rect, bg_texture, bg_fallback_color);

    egui::ScrollArea::vertical()
        .id_salt("yejian_welcome_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let content_w = 720.0f32.min((full_rect.width() - 48.0).max(360.0));
            ui.vertical_centered(|ui| {
                ui.add_space(((full_rect.height() - 480.0) * 0.25).clamp(28.0, 92.0));

                // Iconic vermilion seal
                let (seal_rect, _) = ui.allocate_exact_size(Vec2::splat(52.0), Sense::hover());
                draw_yejian_seal(ui.painter(), seal_rect);

                ui.add_space(14.0);
                ui.label(
                    RichText::new("页间 · 静心阅读")
                        .size(26.0)
                        .strong()
                        .color(palette.text_primary),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new("把时间还给文字 — 原生 Rust Retina 超清 PDF 阅读器")
                        .size(13.5)
                        .color(palette.text_secondary),
                );

                ui.add_space(22.0);
                // Primary action buttons
                ui.horizontal(|ui| {
                    let row_w = 340.0;
                    let pad = ((ui.available_width() - row_w) * 0.5).max(0.0);
                    ui.add_space(pad);
                    let open_btn = egui::Button::new(
                        RichText::new("打开本地 PDF (⌘O)")
                            .size(13.5)
                            .color(palette.accent_pill_fg),
                    )
                    .fill(palette.accent_pill_bg)
                    .corner_radius(CornerRadius::same(18))
                    .min_size(vec2(170.0, 38.0));
                    if ui.add(open_btn).clicked() {
                        actions.push(WelcomeAction::OpenFileDialog);
                    }

                    ui.add_space(10.0);
                    let sample_btn = egui::Button::new(
                        RichText::new("打开示例文档")
                            .size(13.5)
                            .color(palette.text_primary),
                    )
                    .fill(palette.pill_bg)
                    .stroke(Stroke::new(1.0, palette.border_subtle))
                    .corner_radius(CornerRadius::same(18))
                    .min_size(vec2(146.0, 38.0));
                    if ui.add(sample_btn).clicked() {
                        actions.push(WelcomeAction::OpenSample);
                    }
                });

                ui.add_space(10.0);
                ui.label(
                    RichText::new(format!(
                        "或将任意 PDF 文件直接拖入窗口 · 当前渲染引擎：{backend_name}"
                    ))
                    .size(11.5)
                    .color(palette.text_muted),
                );

                ui.add_space(30.0);

                // Recent Books Shelf (merges stats + memory entries with valid local file paths)
                let shelf_items = collect_shelf_items(recent_books, recent_memories);
                if !shelf_items.is_empty() {
                    ui.allocate_ui(vec2(content_w, 0.0), |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("最近书架")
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
                                    let frame = egui::Frame::new()
                                        .fill(palette.pill_bg)
                                        .stroke(Stroke::new(1.0, palette.border_subtle))
                                        .corner_radius(CornerRadius::same(12))
                                        .inner_margin(Margin::same(12));
                                    let resp = frame
                                        .show(ui, |ui| {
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
                                                    YEJIAN_SEAL_BG,
                                                );
                                            });
                                        })
                                        .response
                                        .interact(Sense::click());
                                    if resp.hovered() {
                                        ui.painter().rect_stroke(
                                            resp.rect,
                                            CornerRadius::same(12),
                                            Stroke::new(1.3, palette.border_strong),
                                            StrokeKind::Inside,
                                        );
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
                    RichText::new("快捷键：⌘O 打开 · B 外观 · T 侧栏 · D 双页 · ⌘F 搜索 · R 阅读尺 · ⌘K 工具箱 · F 全屏")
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
            subtitle: format!("上次阅读：第 {} / {} 页", mem.last_page, total),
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
            subtitle: format!(
                "已读 {}/{} 页 · 累计 {} 分钟",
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
