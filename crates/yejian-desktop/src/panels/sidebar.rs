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
use crate::glass::Surface;
use crate::glass_ui::{self, Seg};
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

    // Top segmented glass tabs + close button
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let tabs = [
            (
                SidebarTab::Thumbnails,
                IconKind::Thumbnails,
                crate::i18n::tr("缩略图", "Thumbnails"),
            ),
            (
                SidebarTab::Outline,
                IconKind::Outline,
                crate::i18n::tr("目录", "Contents"),
            ),
            (
                SidebarTab::Bookmarks,
                IconKind::Bookmark,
                crate::i18n::tr("笔记", "Notes"),
            ),
        ];
        let current = tabs
            .iter()
            .position(|(t, _, _)| *t == *active_sidebar_tab)
            .unwrap_or(0);
        let segs: Vec<Seg<'_>> = tabs.iter().map(|(_, i, l)| Seg::icon(*i, l)).collect();
        let seg_w = (ui.available_width() - 40.0).max(150.0);
        ui.allocate_ui(vec2(seg_w, 32.0), |ui| {
            if let Some(i) = glass_ui::segmented(
                ui,
                "yejian_sidebar_tabs",
                &segs,
                current,
                palette,
                32.0,
                true,
            ) {
                *active_sidebar_tab = tabs[i].0;
            }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if glass_ui::close_button(
                ui,
                crate::i18n::tr("收起侧栏 (T)", "Hide sidebar (T)"),
                palette,
            )
            .clicked()
            {
                actions.push(SidebarAction::Close);
            }
        });
    });

    ui.add_space(12.0);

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
                            ui.painter().add(
                                egui::Shadow {
                                    offset: [0, 3],
                                    blur: 10,
                                    spread: 0,
                                    color: Color32::from_black_alpha(if palette.is_dark {
                                        110
                                    } else {
                                        34
                                    }),
                                }
                                .as_shape(rect, CornerRadius::same(8)),
                            );
                            ui.painter().rect_filled(
                                rect,
                                CornerRadius::same(8),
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
                            if is_active {
                                ui.painter().rect_stroke(
                                    rect.expand(3.0),
                                    CornerRadius::same(10),
                                    Stroke::new(3.0, palette.accent.gamma_multiply(0.28)),
                                    StrokeKind::Outside,
                                );
                            }
                            let stroke = if is_active {
                                Stroke::new(2.0, palette.accent)
                            } else if resp.hovered() {
                                Stroke::new(1.3, palette.border_strong)
                            } else {
                                Stroke::new(1.0, palette.border_subtle)
                            };
                            ui.painter().rect_stroke(
                                rect,
                                CornerRadius::same(8),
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
                RichText::new(crate::i18n::tr("此文档未包含嵌入目录", "This document has no embedded table of contents"))
                    .size(13.0)
                    .color(palette.text_secondary),
            );
            ui.add_space(4.0);
            ui.label(
                RichText::new(
                    crate::i18n::tr("可切换至「缩略图」快速浏览全部页面，\n或使用 ⌘D 在关键页面添加个人书签。", "Switch to Thumbnails to browse every page,\nor press ⌘D to bookmark key pages."),
                )
                .size(11.5)
                .color(palette.text_muted),
            );
        });
        return;
    }

    // The chapter being read: the last outline entry starting on or before the current page.
    let reading_page = outline_reading_page(&tab.outline, tab.current_page);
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
                    reading_page,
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

/// Start page of the outline entry that contains `current_page` (0 when none does).
fn outline_reading_page(nodes: &[OutlineNode], current_page: u32) -> u32 {
    fn walk(nodes: &[OutlineNode], current_page: u32, best: &mut u32) {
        for n in nodes {
            if let Some(p) = n.page
                && p <= current_page
                && p >= *best
            {
                *best = p;
            }
            walk(&n.children, current_page, best);
        }
    }
    let mut best = 0;
    walk(nodes, current_page, &mut best);
    best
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
        let (rect, resp) = ui.allocate_exact_size(vec2(row_w, 30.0), Sense::click());
        if is_current {
            ui.painter().add(
                palette
                    .glass(Surface::Lens)
                    .radius(15.0)
                    .elevation(0.55)
                    .shape(ui.ctx(), rect),
            );
        } else if resp.hovered() {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(15), palette.card_hover);
        }

        let page_str = node.page.map(|p| p.to_string()).unwrap_or_default();
        let right_reserve = if page_str.is_empty() { 6.0 } else { 32.0 };
        let title_clip = Rect::from_min_max(
            pos2(rect.left() + 10.0, rect.top()),
            pos2(
                (rect.right() - right_reserve).max(rect.left() + 12.0),
                rect.bottom(),
            ),
        );
        ui.painter().with_clip_rect(title_clip).text(
            pos2(title_clip.left(), rect.center().y),
            Align2::LEFT_CENTER,
            &node.title,
            FontId::proportional(if depth == 0 { 13.0 } else { 12.5 }),
            if is_current {
                palette.text_primary
            } else {
                palette.text_secondary
            },
        );
        if !page_str.is_empty() {
            ui.painter().text(
                pos2(rect.right() - 10.0, rect.center().y),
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
            crate::trf!(
                "取消第 {} 页书签",
                "Remove bookmark on page {}",
                tab.current_page
            )
        } else {
            crate::trf!("+ 收藏第 {} 页", "+ Bookmark page {}", tab.current_page)
        };
        if glass_ui::chip(ui, None, &bm_label, !bookmarked_now, palette, 28.0)
            .on_hover_text(crate::i18n::tr(
                "快捷键：⌘D / Ctrl+D",
                "Shortcut: ⌘D / Ctrl+D",
            ))
            .clicked()
        {
            actions.push(SidebarAction::ToggleBookmarkCurrentPage);
        }

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if glass_ui::chip(
                ui,
                None,
                crate::i18n::tr("导出 MD", "Export MD"),
                false,
                palette,
                28.0,
            )
            .on_hover_text(crate::i18n::tr(
                "将所有书签、高亮摘录与笔记导出为 Markdown",
                "Export all bookmarks, highlights and notes as Markdown",
            ))
            .clicked()
            {
                actions.push(SidebarAction::ExportMarkdownNotes);
            }
        });
    });

    ui.add_space(8.0);

    // Quick note composer for current page
    crate::glass_ui::section(ui, palette, Margin::same(8), |ui| {
        ui.label(
            RichText::new(crate::trf!(
                "为第 {} 页添加笔记",
                "Add a note to page {}",
                tab.current_page
            ))
            .size(11.5)
            .color(palette.text_secondary),
        );
        ui.add_space(4.0);
        ui.add(
            egui::TextEdit::multiline(&mut tab.new_note_draft)
                .desired_rows(2)
                .desired_width(f32::INFINITY)
                .hint_text(crate::i18n::tr(
                    "输入阅读批注或要点...",
                    "Write a note or key point...",
                )),
        );
        ui.add_space(4.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let can_save = !tab.new_note_draft.trim().is_empty();
            if ui
                .add_enabled(
                    can_save,
                    egui::Button::new(
                        RichText::new(crate::i18n::tr("保存笔记", "Save note")).size(11.5),
                    ),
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
                RichText::new(crate::trf!(
                    "书签 ({})",
                    "Bookmarks ({})",
                    tab.annotations.bookmarks.len()
                ))
                .size(12.0)
                .strong()
                .color(palette.text_primary),
            );
            ui.add_space(4.0);
            if tab.annotations.bookmarks.is_empty() {
                ui.label(
                    RichText::new(crate::i18n::tr(
                        "暂无书签，按 ⌘D 可随时收藏当前页。",
                        "No bookmarks yet. Press ⌘D to bookmark the current page.",
                    ))
                    .size(11.0)
                    .color(palette.text_muted),
                );
            } else {
                for bm in tab.annotations.bookmarks.clone() {
                    crate::glass_ui::section(ui, palette, Margin::symmetric(8, 5), |ui| {
                        ui.horizontal(|ui| {
                            let (ir, _) = ui.allocate_exact_size(Vec2::splat(13.0), Sense::hover());
                            paint_icon(ui.painter(), ir, IconKind::BookmarkFilled, YEJIAN_SEAL_BG);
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
                                    let (dr, dresp) =
                                        ui.allocate_exact_size(Vec2::splat(18.0), Sense::click());
                                    paint_icon(
                                        ui.painter(),
                                        dr.shrink(3.0),
                                        IconKind::Trash,
                                        palette.text_muted,
                                    );
                                    if dresp
                                        .on_hover_text(crate::i18n::tr(
                                            "删除书签",
                                            "Delete bookmark",
                                        ))
                                        .clicked()
                                    {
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
                RichText::new(crate::trf!(
                    "高亮摘录 ({})",
                    "Highlights ({})",
                    tab.annotations.highlights.len()
                ))
                .size(12.0)
                .strong()
                .color(palette.text_primary),
            );
            ui.add_space(4.0);
            if tab.annotations.highlights.is_empty() {
                ui.label(
                    RichText::new(crate::i18n::tr(
                        "在页面正文拖拽划词即可添加多色高亮与批注。",
                        "Drag across text on a page to add colored highlights and comments.",
                    ))
                    .size(11.0)
                    .color(palette.text_muted),
                );
            } else {
                for hl in tab.annotations.highlights.clone() {
                    let dot_c = hex_to_color32(hl.color.hex());
                    let is_editing = tab.editing_highlight_id.as_deref() == Some(hl.id.as_str());
                    crate::glass_ui::section(ui, palette, Margin::same(8), |ui| {
                        ui.horizontal(|ui| {
                            let (dr, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                            ui.painter().circle_filled(dr.center(), 4.5, dot_c);
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(crate::trf!(
                                            "第 {} 页 · {}",
                                            "Page {} · {}",
                                            hl.page,
                                            crate::i18n::highlight_label(hl.color)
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
                                    let (tr, tresp) =
                                        ui.allocate_exact_size(Vec2::splat(18.0), Sense::click());
                                    paint_icon(
                                        ui.painter(),
                                        tr.shrink(3.0),
                                        IconKind::Trash,
                                        palette.text_muted,
                                    );
                                    if tresp
                                        .on_hover_text(crate::i18n::tr(
                                            "删除高亮",
                                            "Delete highlight",
                                        ))
                                        .clicked()
                                    {
                                        actions.push(SidebarAction::RemoveHighlight(hl.id.clone()));
                                    }
                                    if ui
                                        .small_button(crate::i18n::tr("批注", "Comment"))
                                        .clicked()
                                    {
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
                                if ui.small_button(crate::i18n::tr("保存", "Save")).clicked() {
                                    let note_opt =
                                        if tab.editing_highlight_note_draft.trim().is_empty() {
                                            None
                                        } else {
                                            Some(
                                                tab.editing_highlight_note_draft.trim().to_string(),
                                            )
                                        };
                                    actions.push(SidebarAction::UpdateHighlightNote {
                                        highlight_id: hl.id.clone(),
                                        note: note_opt,
                                    });
                                    tab.editing_highlight_id = None;
                                }
                                if ui.small_button(crate::i18n::tr("取消", "Cancel")).clicked() {
                                    tab.editing_highlight_id = None;
                                }
                            });
                        } else if let Some(note) =
                            hl.note.as_deref().filter(|s| !s.trim().is_empty())
                        {
                            ui.add_space(3.0);
                            ui.label(
                                RichText::new(crate::trf!("批注：{note}", "Comment: {note}"))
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
                RichText::new(crate::trf!(
                    "页面笔记 ({})",
                    "Page notes ({})",
                    tab.annotations.notes.len()
                ))
                .size(12.0)
                .strong()
                .color(palette.text_primary),
            );
            ui.add_space(4.0);
            if tab.annotations.notes.is_empty() {
                ui.label(
                    RichText::new(crate::i18n::tr("尚未添加笔记。", "No notes yet."))
                        .size(11.0)
                        .color(palette.text_muted),
                );
            } else {
                for note in tab.annotations.notes.clone() {
                    let is_editing = tab.editing_note_id.as_deref() == Some(note.id.as_str());
                    crate::glass_ui::section(ui, palette, Margin::same(8), |ui| {
                        ui.horizontal(|ui| {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(crate::trf!(
                                            "第 {} 页",
                                            "Page {}",
                                            note.page
                                        ))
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
                                    let (tr, tresp) =
                                        ui.allocate_exact_size(Vec2::splat(18.0), Sense::click());
                                    paint_icon(
                                        ui.painter(),
                                        tr.shrink(3.0),
                                        IconKind::Trash,
                                        palette.text_muted,
                                    );
                                    if tresp
                                        .on_hover_text(crate::i18n::tr("删除笔记", "Delete note"))
                                        .clicked()
                                    {
                                        actions
                                            .push(SidebarAction::RemovePageNote(note.id.clone()));
                                    }
                                    if ui.small_button(crate::i18n::tr("编辑", "Edit")).clicked()
                                    {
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
                                if ui.small_button(crate::i18n::tr("保存", "Save")).clicked() {
                                    let updated = tab.editing_note_draft.trim().to_string();
                                    if !updated.is_empty() {
                                        actions.push(SidebarAction::UpdatePageNote {
                                            note_id: note.id.clone(),
                                            content: updated,
                                        });
                                    }
                                    tab.editing_note_id = None;
                                }
                                if ui.small_button(crate::i18n::tr("取消", "Cancel")).clicked() {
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
