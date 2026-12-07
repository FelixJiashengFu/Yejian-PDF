//! Collapsible Left Sidebar Drawer (`T`) with 3 crisp tabs:
//! 1. 缩略图 (Thumbnails): HiDPI lazy-loaded grid with active frame & bookmark badge
//! 2. 目录 (Outline / TOC): collapsible hierarchical tree jumping straight to target pages
//! 3. 书签与笔记 (Bookmarks & Notes): bookmarks, multi-color highlights, page notes, Markdown export

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Margin, Pos2, Rect, RichText, Sense, Stroke,
    StrokeKind, Ui, Vec2, pos2, vec2,
};
use yejian_core::{OutlineNode, RenderPageRequest, ThemeRenderOptions};

use crate::cache::{CachedTexture, LruCache, ThumbCacheKey, theme_signature};
use crate::icons::{IconKind, paint_icon};
use crate::state::{DocumentTab, OutlineExpandedSet, SidebarTab};
use crate::style::{YEJIAN_SEAL_BG, YejianPalette, hex_to_color32};
use crate::worker::RenderWorkerPool;

/// Actions emitted from the left sidebar back to the root app.
#[derive(Debug, Clone)]
pub enum SidebarAction {
    Close,
    JumpToPage(u32),
    ToggleBookmarkCurrentPage,
    RemoveBookmark(String),
    AddPageNote {
        page: u32,
        content: String,
    },
    UpdatePageNote {
        note_id: String,
        content: String,
    },
    RemovePageNote(String),
    UpdateHighlightNote {
        highlight_id: String,
        note: Option<String>,
    },
    RemoveHighlight(String),
    ExportMarkdownNotes,
}

#[allow(clippy::too_many_arguments)]
pub fn show_sidebar_drawer(
    ui: &mut Ui,
    tab: &mut DocumentTab,
    active_sidebar_tab: &mut SidebarTab,
    thumb_cache: &mut LruCache<ThumbCacheKey, CachedTexture>,
    worker: &mut RenderWorkerPool,
    theme_opts: &ThemeRenderOptions,
    outline_expanded: &mut OutlineExpandedSet,
    palette: &YejianPalette,
) -> Vec<SidebarAction> {
    let mut actions = Vec::new();

    ui.add_space(6.0);
    // Top segmented tab header + close button
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for (st, icon, label) in [
            (SidebarTab::Thumbnails, IconKind::Thumbnails, "缩略图"),
            (SidebarTab::Outline, IconKind::Outline, "目录"),
            (SidebarTab::Bookmarks, IconKind::Bookmark, "笔记"),
        ] {
            let active = *active_sidebar_tab == st;
            let fill = if active {
                palette.card_active
            } else {
                Color32::TRANSPARENT
            };
            let fg = if active {
                palette.text_primary
            } else {
                palette.text_secondary
            };
            let (rect, resp) = ui.allocate_exact_size(vec2(72.0, 28.0), Sense::click());
            if active || resp.hovered() {
                ui.painter().rect_filled(
                    rect,
                    CornerRadius::same(7),
                    if active { fill } else { palette.card_hover },
                );
            }
            paint_icon(
                ui.painter(),
                Rect::from_center_size(
                    pos2(rect.left() + 14.0, rect.center().y),
                    Vec2::splat(13.0),
                ),
                icon,
                fg,
            );
            ui.painter().text(
                pos2(rect.left() + 26.0, rect.center().y),
                Align2::LEFT_CENTER,
                label,
                FontId::proportional(12.0),
                fg,
            );
            if resp.clicked() {
                *active_sidebar_tab = st;
            }
        }

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let (r, resp) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::click());
            if resp.hovered() {
                ui.painter()
                    .rect_filled(r, CornerRadius::same(6), palette.card_hover);
            }
            paint_icon(
                ui.painter(),
                r.shrink(6.0),
                IconKind::Close,
                palette.text_secondary,
            );
            if resp.on_hover_text("收起侧栏 (T)").clicked() {
                actions.push(SidebarAction::Close);
            }
        });
    });

    ui.add_space(6.0);
    let sep = ui.allocate_space(vec2(ui.available_width(), 1.0)).1;
    ui.painter()
        .rect_filled(sep, CornerRadius::ZERO, palette.divider);
    ui.add_space(6.0);

    match *active_sidebar_tab {
        SidebarTab::Thumbnails => {
            show_thumbnails_tab(
                ui,
                tab,
                thumb_cache,
                worker,
                theme_opts,
                palette,
                &mut actions,
            );
        }
        SidebarTab::Outline => {
            show_outline_tab(ui, tab, outline_expanded, palette, &mut actions);
        }
        SidebarTab::Bookmarks => {
            show_bookmarks_and_notes_tab(ui, tab, palette, &mut actions);
        }
    }

    actions
}

fn show_thumbnails_tab(
    ui: &mut Ui,
    tab: &DocumentTab,
    thumb_cache: &mut LruCache<ThumbCacheKey, CachedTexture>,
    worker: &mut RenderWorkerPool,
    theme_opts: &ThemeRenderOptions,
    palette: &YejianPalette,
    actions: &mut Vec<SidebarAction>,
) {
    let total = tab.page_count();
    let ppp = ui.ctx().pixels_per_point();
    let theme_sig = theme_signature(theme_opts);

    let cols = 2usize;
    let gap = 10.0f32;
    let avail_w = (ui.available_width() - 8.0).max(180.0);
    let cell_w = ((avail_w - gap) / cols as f32).max(80.0);
    let phys_thumb_w = (cell_w * ppp).round().clamp(140.0, 420.0) as u32;

    let sample_pt = tab.page_size_pt(1).rotated(tab.rotation);
    let aspect = (sample_pt.height / sample_pt.width.max(1.0)).clamp(0.55, 1.85);
    let thumb_h = (cell_w * aspect).clamp(90.0, 195.0);
    let row_h = thumb_h + 26.0;
    let total_rows = (total as usize).div_ceil(cols);

    egui::ScrollArea::vertical()
        .id_salt(("yejian_thumbs_scroll", tab.id))
        .auto_shrink([false, false])
        .show_rows(ui, row_h, total_rows, |ui, row_range| {
            for row in row_range {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for col in 0..cols {
                        let page = (row * cols + col + 1) as u32;
                        if page > total {
                            break;
                        }
                        let is_active = page == tab.current_page;
                        let is_bookmarked = tab.is_page_bookmarked(page);

                        ui.vertical(|ui| {
                            ui.set_width(cell_w);
                            let (rect, resp) =
                                ui.allocate_exact_size(vec2(cell_w, thumb_h), Sense::click());

                            // Paper backdrop placeholder
                            let pc = theme_opts.paper_ink.paper.rgb;
                            ui.painter().rect_filled(
                                rect,
                                CornerRadius::same(6),
                                Color32::from_rgb(pc.r, pc.g, pc.b),
                            );

                            let key = ThumbCacheKey {
                                doc_id: tab.id,
                                page,
                                phys_width: phys_thumb_w,
                                rotation: tab.rotation,
                                theme_sig,
                            };

                            if let Some(tex) = thumb_cache.get(&key) {
                                // Fit cleanly inside rect preserving aspect ratio
                                let tex_aspect = tex.phys_h as f32 / tex.phys_w.max(1) as f32;
                                let fit_w = rect.width().min(rect.height() / tex_aspect);
                                let fit_h = fit_w * tex_aspect;
                                let img_rect =
                                    Rect::from_center_size(rect.center(), vec2(fit_w, fit_h));
                                ui.painter().image(
                                    tex.handle.id(),
                                    img_rect,
                                    Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                                    Color32::WHITE,
                                );
                            } else {
                                let req = RenderPageRequest::at_width(page, phys_thumb_w)
                                    .with_rotation(tab.rotation)
                                    .with_max_dimension(512);
                                worker.submit_thumbnail(
                                    key,
                                    tab.doc.clone(),
                                    req,
                                    theme_opts.clone(),
                                );
                            }

                            // Active ring or subtle hover border
                            let stroke = if is_active {
                                Stroke::new(2.2, YEJIAN_SEAL_BG)
                            } else if resp.hovered() {
                                Stroke::new(1.3, palette.border_strong)
                            } else {
                                Stroke::new(1.0, palette.border_subtle)
                            };
                            ui.painter().rect_stroke(
                                rect,
                                CornerRadius::same(6),
                                stroke,
                                StrokeKind::Inside,
                            );

                            // Bookmark ribbon indicator on top-right
                            if is_bookmarked {
                                let bm_rect = Rect::from_min_size(
                                    pos2(rect.right() - 18.0, rect.top() + 4.0),
                                    Vec2::splat(14.0),
                                );
                                paint_icon(
                                    ui.painter(),
                                    bm_rect,
                                    IconKind::BookmarkFilled,
                                    YEJIAN_SEAL_BG,
                                );
                            }

                            ui.add_space(3.0);
                            ui.with_layout(egui::Layout::top_down(egui::Align::Center), |ui| {
                                ui.label(RichText::new(format!("{page}")).size(11.0).color(
                                    if is_active {
                                        palette.text_primary
                                    } else {
                                        palette.text_muted
                                    },
                                ));
                            });

                            if resp.clicked() {
                                actions.push(SidebarAction::JumpToPage(page));
                            }
                        });
                    }
                });
                ui.add_space(4.0);
            }
        });
}

fn show_outline_tab(
    ui: &mut Ui,
    tab: &DocumentTab,
    outline_expanded: &mut OutlineExpandedSet,
    palette: &YejianPalette,
    actions: &mut Vec<SidebarAction>,
) {
    if tab.outline.is_empty() {
        ui.add_space(24.0);
        ui.vertical_centered(|ui| {
            ui.label(
                RichText::new("此文档未包含嵌入目录")
                    .size(13.0)
                    .color(palette.text_secondary),
            );
            ui.add_space(4.0);
            ui.label(
                RichText::new(
                    "可切换至「缩略图」快速浏览全部页面，\n或使用 ⌘D 在关键页面添加个人书签。",
                )
                .size(11.5)
                .color(palette.text_muted),
            );
        });
        return;
    }

    egui::ScrollArea::vertical()
        .id_salt(("yejian_outline_scroll", tab.id))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            for (idx, node) in tab.outline.iter().enumerate() {
                let path = format!("{idx}");
                render_outline_node(
                    ui,
                    tab.id,
                    tab.current_page,
                    node,
                    &path,
                    0,
                    outline_expanded,
                    palette,
                    actions,
                );
            }
        });
}

#[allow(clippy::too_many_arguments)]
fn render_outline_node(
    ui: &mut Ui,
    doc_id: u64,
    current_page: u32,
    node: &OutlineNode,
    path: &str,
    depth: usize,
    expanded_set: &mut OutlineExpandedSet,
    palette: &YejianPalette,
    actions: &mut Vec<SidebarAction>,
) {
    let has_children = !node.children.is_empty();
    let key = (doc_id, path.to_string());
    // Auto-expand top-level chapters by default unless user collapsed them
    let is_expanded = if depth == 0 {
        !expanded_set.contains(&key)
    } else {
        expanded_set.contains(&key)
    };
    let is_current = node.page == Some(current_page);

    ui.horizontal(|ui| {
        let indent = (depth as f32 * 13.0).min(52.0);
        if indent > 0.0 {
            ui.add_space(indent);
        }

        if has_children {
            let (cr, cresp) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::click());
            paint_icon(
                ui.painter(),
                cr.shrink(3.5),
                if is_expanded {
                    IconKind::ChevronDown
                } else {
                    IconKind::ChevronRight
                },
                palette.text_muted,
            );
            if cresp.clicked() {
                if expanded_set.contains(&key) {
                    expanded_set.remove(&key);
                } else {
                    expanded_set.insert(key);
                }
            }
        } else {
            ui.add_space(18.0);
        }

        let row_w = (ui.available_width() - 4.0).max(80.0);
        let (rect, resp) = ui.allocate_exact_size(vec2(row_w, 25.0), Sense::click());
        if is_current {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(6), palette.card_active);
        } else if resp.hovered() {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(6), palette.card_hover);
        }

        let page_str = node.page.map(|p| p.to_string()).unwrap_or_default();
        let right_reserve = if page_str.is_empty() { 6.0 } else { 32.0 };
        let title_clip = Rect::from_min_max(
            pos2(rect.left() + 5.0, rect.top()),
            pos2(
                (rect.right() - right_reserve).max(rect.left() + 12.0),
                rect.bottom(),
            ),
        );
        ui.painter().with_clip_rect(title_clip).text(
            pos2(title_clip.left(), rect.center().y),
            Align2::LEFT_CENTER,
            &node.title,
            FontId::proportional(if depth == 0 { 12.5 } else { 12.0 }),
            if is_current {
                palette.text_primary
            } else {
                palette.text_secondary
            },
        );
        if !page_str.is_empty() {
            ui.painter().text(
                pos2(rect.right() - 6.0, rect.center().y),
                Align2::RIGHT_CENTER,
                page_str,
                FontId::proportional(11.0),
                palette.text_muted,
            );
        }

        if resp.on_hover_text(&node.title).clicked()
            && let Some(p) = node.page
        {
            actions.push(SidebarAction::JumpToPage(p));
        }
    });

    if has_children && is_expanded {
        for (i, child) in node.children.iter().enumerate() {
            let cpath = format!("{path}.{i}");
            render_outline_node(
                ui,
                doc_id,
                current_page,
                child,
                &cpath,
                depth + 1,
                expanded_set,
                palette,
                actions,
            );
        }
    }
}

fn show_bookmarks_and_notes_tab(
    ui: &mut Ui,
    tab: &mut DocumentTab,
    palette: &YejianPalette,
    actions: &mut Vec<SidebarAction>,
) {
    let bookmarked_now = tab.is_page_bookmarked(tab.current_page);

    // Quick action bar: Bookmark current page + Export Markdown
    ui.horizontal(|ui| {
        let bm_label = if bookmarked_now {
            format!("取消第 {} 页书签", tab.current_page)
        } else {
            format!("+ 收藏第 {} 页", tab.current_page)
        };
        if ui
            .button(RichText::new(bm_label).size(12.0))
            .on_hover_text("快捷键：⌘D / Ctrl+D")
            .clicked()
        {
            actions.push(SidebarAction::ToggleBookmarkCurrentPage);
        }

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .button(RichText::new("导出 MD").size(12.0))
                .on_hover_text("将所有书签、高亮摘录与笔记导出为 Markdown")
                .clicked()
            {
                actions.push(SidebarAction::ExportMarkdownNotes);
            }
        });
    });

    ui.add_space(8.0);

    // Quick note composer for current page
    egui::Frame::new()
        .fill(palette.card_bg)
        .stroke(Stroke::new(1.0, palette.border_subtle))
        .corner_radius(CornerRadius::same(9))
        .inner_margin(Margin::same(8))
        .show(ui, |ui| {
            ui.label(
                RichText::new(format!("为第 {} 页添加笔记", tab.current_page))
                    .size(11.5)
                    .color(palette.text_secondary),
            );
            ui.add_space(4.0);
            ui.add(
                egui::TextEdit::multiline(&mut tab.new_note_draft)
                    .desired_rows(2)
                    .desired_width(f32::INFINITY)
                    .hint_text("输入阅读批注或要点..."),
            );
            ui.add_space(4.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let can_save = !tab.new_note_draft.trim().is_empty();
                if ui
                    .add_enabled(
                        can_save,
                        egui::Button::new(RichText::new("保存笔记").size(11.5)),
                    )
                    .clicked()
                {
                    let content = tab.new_note_draft.trim().to_string();
                    tab.new_note_draft.clear();
                    actions.push(SidebarAction::AddPageNote {
                        page: tab.current_page,
                        content,
                    });
                }
            });
        });

    ui.add_space(10.0);

    egui::ScrollArea::vertical()
        .id_salt(("yejian_annotations_scroll", tab.id))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_width(ui.available_width());

            // 1. Bookmarks
            ui.label(
                RichText::new(format!("书签 ({})", tab.annotations.bookmarks.len()))
                    .size(12.0)
                    .strong()
                    .color(palette.text_primary),
            );
            ui.add_space(4.0);
            if tab.annotations.bookmarks.is_empty() {
                ui.label(
                    RichText::new("暂无书签，按 ⌘D 可随时收藏当前页。")
                        .size(11.0)
                        .color(palette.text_muted),
                );
            } else {
                for bm in tab.annotations.bookmarks.clone() {
                    egui::Frame::new()
                        .fill(palette.card_bg)
                        .stroke(Stroke::new(1.0, palette.border_subtle))
                        .corner_radius(CornerRadius::same(7))
                        .inner_margin(Margin::symmetric(8, 5))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let (ir, _) =
                                    ui.allocate_exact_size(Vec2::splat(13.0), Sense::hover());
                                paint_icon(
                                    ui.painter(),
                                    ir,
                                    IconKind::BookmarkFilled,
                                    YEJIAN_SEAL_BG,
                                );
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(format!("P.{} · {}", bm.page, bm.title))
                                                .size(12.0)
                                                .color(palette.text_primary),
                                        )
                                        .frame(false),
                                    )
                                    .clicked()
                                {
                                    actions.push(SidebarAction::JumpToPage(bm.page));
                                }
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        let (dr, dresp) = ui
                                            .allocate_exact_size(Vec2::splat(18.0), Sense::click());
                                        paint_icon(
                                            ui.painter(),
                                            dr.shrink(3.0),
                                            IconKind::Trash,
                                            palette.text_muted,
                                        );
                                        if dresp.on_hover_text("删除书签").clicked() {
                                            actions.push(SidebarAction::RemoveBookmark(bm.id));
                                        }
                                    },
                                );
                            });
                        });
                    ui.add_space(3.0);
                }
            }

            ui.add_space(10.0);

            // 2. Highlights
            ui.label(
                RichText::new(format!("高亮摘录 ({})", tab.annotations.highlights.len()))
                    .size(12.0)
                    .strong()
                    .color(palette.text_primary),
            );
            ui.add_space(4.0);
            if tab.annotations.highlights.is_empty() {
                ui.label(
                    RichText::new("在页面正文拖拽划词即可添加多色高亮与批注。")
                        .size(11.0)
                        .color(palette.text_muted),
                );
            } else {
                for hl in tab.annotations.highlights.clone() {
                    let dot_c = hex_to_color32(hl.color.hex());
                    let is_editing = tab.editing_highlight_id.as_deref() == Some(hl.id.as_str());
                    egui::Frame::new()
                        .fill(palette.card_bg)
                        .stroke(Stroke::new(1.0, palette.border_subtle))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::same(8))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let (dr, _) =
                                    ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                                ui.painter().circle_filled(dr.center(), 4.5, dot_c);
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(format!(
                                                "第 {} 页 · {}",
                                                hl.page,
                                                hl.color.label_zh()
                                            ))
                                            .size(11.0)
                                            .color(palette.text_secondary),
                                        )
                                        .frame(false),
                                    )
                                    .clicked()
                                {
                                    actions.push(SidebarAction::JumpToPage(hl.page));
                                }
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        let (tr, tresp) = ui
                                            .allocate_exact_size(Vec2::splat(18.0), Sense::click());
                                        paint_icon(
                                            ui.painter(),
                                            tr.shrink(3.0),
                                            IconKind::Trash,
                                            palette.text_muted,
                                        );
                                        if tresp.on_hover_text("删除高亮").clicked() {
                                            actions.push(SidebarAction::RemoveHighlight(
                                                hl.id.clone(),
                                            ));
                                        }
                                        if ui.small_button("批注").clicked() {
                                            if is_editing {
                                                tab.editing_highlight_id = None;
                                            } else {
                                                tab.editing_highlight_id = Some(hl.id.clone());
                                                tab.editing_highlight_note_draft =
                                                    hl.note.clone().unwrap_or_default();
                                            }
                                        }
                                    },
                                );
                            });
                            ui.add_space(3.0);
                            ui.label(
                                RichText::new(format!("“{}”", hl.quote))
                                    .size(11.5)
                                    .color(palette.text_primary),
                            );
                            if is_editing {
                                ui.add_space(4.0);
                                ui.text_edit_multiline(&mut tab.editing_highlight_note_draft);
                                ui.horizontal(|ui| {
                                    if ui.small_button("保存").clicked() {
                                        let note_opt =
                                            if tab.editing_highlight_note_draft.trim().is_empty() {
                                                None
                                            } else {
                                                Some(
                                                    tab.editing_highlight_note_draft
                                                        .trim()
                                                        .to_string(),
                                                )
                                            };
                                        actions.push(SidebarAction::UpdateHighlightNote {
                                            highlight_id: hl.id.clone(),
                                            note: note_opt,
                                        });
                                        tab.editing_highlight_id = None;
                                    }
                                    if ui.small_button("取消").clicked() {
                                        tab.editing_highlight_id = None;
                                    }
                                });
                            } else if let Some(note) =
                                hl.note.as_deref().filter(|s| !s.trim().is_empty())
                            {
                                ui.add_space(3.0);
                                ui.label(
                                    RichText::new(format!("批注：{note}"))
                                        .size(11.0)
                                        .color(palette.accent_warm),
                                );
                            }
                        });
                    ui.add_space(4.0);
                }
            }

            ui.add_space(10.0);

            // 3. Page Notes
            ui.label(
                RichText::new(format!("页面笔记 ({})", tab.annotations.notes.len()))
                    .size(12.0)
                    .strong()
                    .color(palette.text_primary),
            );
            ui.add_space(4.0);
            if tab.annotations.notes.is_empty() {
                ui.label(
                    RichText::new("尚未添加笔记。")
                        .size(11.0)
                        .color(palette.text_muted),
                );
            } else {
                for note in tab.annotations.notes.clone() {
                    let is_editing = tab.editing_note_id.as_deref() == Some(note.id.as_str());
                    egui::Frame::new()
                        .fill(palette.card_bg)
                        .stroke(Stroke::new(1.0, palette.border_subtle))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::same(8))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(format!("第 {} 页", note.page))
                                                .size(11.0)
                                                .color(palette.accent_warm),
                                        )
                                        .frame(false),
                                    )
                                    .clicked()
                                {
                                    actions.push(SidebarAction::JumpToPage(note.page));
                                }
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        let (tr, tresp) = ui
                                            .allocate_exact_size(Vec2::splat(18.0), Sense::click());
                                        paint_icon(
                                            ui.painter(),
                                            tr.shrink(3.0),
                                            IconKind::Trash,
                                            palette.text_muted,
                                        );
                                        if tresp.on_hover_text("删除笔记").clicked() {
                                            actions.push(SidebarAction::RemovePageNote(
                                                note.id.clone(),
                                            ));
                                        }
                                        if ui.small_button("编辑").clicked() {
                                            if is_editing {
                                                tab.editing_note_id = None;
                                            } else {
                                                tab.editing_note_id = Some(note.id.clone());
                                                tab.editing_note_draft = note.content.clone();
                                            }
                                        }
                                    },
                                );
                            });
                            ui.add_space(3.0);
                            if is_editing {
                                ui.text_edit_multiline(&mut tab.editing_note_draft);
                                ui.horizontal(|ui| {
                                    if ui.small_button("保存").clicked() {
                                        let updated = tab.editing_note_draft.trim().to_string();
                                        if !updated.is_empty() {
                                            actions.push(SidebarAction::UpdatePageNote {
                                                note_id: note.id.clone(),
                                                content: updated,
                                            });
                                        }
                                        tab.editing_note_id = None;
                                    }
                                    if ui.small_button("取消").clicked() {
                                        tab.editing_note_id = None;
                                    }
                                });
                            } else {
                                ui.label(
                                    RichText::new(&note.content)
                                        .size(12.0)
                                        .color(palette.text_primary),
                                );
                            }
                        });
                    ui.add_space(4.0);
                }
            }
        });
}
