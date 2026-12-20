//! Serene Welcome & Recent Books Shelf shown when no document tab is open.

use std::path::PathBuf;

use eframe::egui::{self, Color32, CornerRadius, Margin, RichText, Sense, TextureHandle, Ui, vec2};
use yejian_core::{BookReadingStats, DocumentMemory};

use crate::glass::Surface;
use crate::glass_ui;
use crate::style::YejianPalette;
use crate::style::art::{StartAction, frontispiece};

#[derive(Debug, Clone)]
#[allow(clippy::enum_variant_names)]
pub enum WelcomeAction {
    OpenFileDialog,
    OpenSample,
    OpenFlight,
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
            let content_w = 768.0f32.min((full_rect.width() - 40.0).max(260.0));
            ui.vertical_centered(|ui| {
                ui.add_space(((full_rect.height() - 450.0) * 0.26).clamp(62.0, 160.0));
                ui.allocate_ui_with_layout(vec2(content_w, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                    if let Some(choice) = frontispiece(ui, content_w, palette) {
                        actions.push(match choice {
                            StartAction::Open => WelcomeAction::OpenFileDialog,
                            StartAction::Sample => WelcomeAction::OpenSample,
                            StartAction::Flight => WelcomeAction::OpenFlight,
                        });
                    }
                });
                ui.add_space(8.0);
                ui.label(RichText::new(crate::trf!("拖入 PDF 即可阅读   ·   本地渲染  {backend_name}", "Drop a PDF here   ·   Rendered locally with {backend_name}"))
                   .size(12.0).color(palette.text_secondary));
                ui.add_space(24.0);

                // Recent Books Shelf (merges stats + memory entries with valid local file paths)
                let shelf_items = collect_shelf_items(recent_books, recent_memories);
                if !shelf_items.is_empty() {
                    ui.allocate_ui(vec2(content_w, 0.0), |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(crate::i18n::tr("继续阅读", "Continue reading"))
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

                        let cols = if content_w >= 490.0 { 2 } else { 1 };
                        let gap = 12.0;
                        let card_w = (content_w + gap) / cols as f32 - gap;
                        for chunk in shelf_items.chunks(cols) {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = gap;
                                for item in chunk {
                                    let resp = glass_ui::card(
                                        ui,
                                        palette.glass(Surface::Float).radius(18.0).frost(true),
                                        Margin::same(14),
                                        |ui| {
                                            ui.set_width(card_w - 28.0);
                                            ui.vertical(|ui| {
                                                ui.add(egui::Label::new(
                                                    RichText::new(&item.file_name)
                                                        .size(13.0)
                                                        .strong()
                                                        .color(palette.text_primary)).truncate(),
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
                                                    palette.track,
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
                    RichText::new(crate::i18n::tr("⌘O 打开    B 外观    T 侧栏    D 双页    ⌘F 搜索    G 飞行    R 阅读尺    ⌘K 工具箱    F 全屏", "⌘O Open    B Look    T Sidebar    D Spread    ⌘F Find    G Flight    R Ruler    ⌘K Tools    F Full screen"))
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
