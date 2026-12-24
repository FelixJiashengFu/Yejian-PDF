//! Collapsible Left Sidebar Drawer (`T`) with 3 crisp tabs:
//! 1. 缩略图 (Thumbnails): HiDPI lazy-loaded grid with active frame & bookmark badge
//! 2. 目录 (Outline / TOC): collapsible hierarchical tree jumping straight to target pages
//! 3. 书签与笔记 (Bookmarks & Notes): bookmarks, multi-color highlights, page notes, Markdown export

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Margin, Rect, RichText, Sense, Stroke, StrokeKind,
    Ui, Vec2, pos2, vec2,
};
use yejian_core::{OutlineNode, RenderPageRequest, ThemeRenderOptions};

use crate::cache::{CachedTexture, LruCache, ThumbCacheKey, theme_signature};
use crate::glass_ui::{self, Seg};
use crate::i18n::tr;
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

    // A separate header leaves all three tabs readable even in the narrowest drawer.
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(tr("阅读导航", "Navigator"))
                .strong()
                .size(17.0)
                .color(palette.text_primary),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if glass_ui::close_button(ui, tr("收起侧栏 (T)", "Hide sidebar (T)"), palette).clicked()
            {
                actions.push(SidebarAction::Close);
            }
            ui.label(
                RichText::new(format!("{} / {}", tab.current_page, tab.page_count()))
                    .size(11.5)
                    .monospace()
                    .color(palette.text_secondary),
            );
        });
    });
    let (rule, _) = ui.allocate_exact_size(vec2(ui.available_width(), 2.0), Sense::hover());
    let filled = tab.current_page as f32 / tab.page_count() as f32;
    ui.painter().rect_filled(rule, 1, palette.divider);
    ui.painter().rect_filled(
        Rect::from_min_size(rule.min, vec2((rule.width() * filled).max(2.0), 2.0)),
        1,
        palette.accent,
    );

    let tabs = [
        (
            SidebarTab::Thumbnails,
            IconKind::Thumbnails,
            tr("缩略图", "Pages"),
        ),
        (
            SidebarTab::Outline,
            IconKind::Outline,
            tr("目录", "Outline"),
        ),
        (
            SidebarTab::Bookmarks,
            IconKind::Bookmark,
            tr("笔记", "Notes"),
        ),
    ];
    let current = tabs
        .iter()
        .position(|(t, _, _)| *t == *active_sidebar_tab)
        .unwrap_or(0);
    let wide = ui.available_width() >= if crate::i18n::is_en() { 268.0 } else { 238.0 };
    let segs = tabs.map(|(_, icon, label)| {
        if wide {
            Seg::icon(icon, label)
        } else {
            Seg::text(label)
        }
    });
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
            if tab.outline.is_empty() {
                ui.add_space(20.0);
                ui.vertical_centered(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(46.0), Sense::hover());
                    ui.painter().circle_filled(
                        r.center(),
                        22.0,
                        palette.accent.gamma_multiply(0.12),
                    );
                    paint_icon(
                        ui.painter(),
                        r.shrink(11.0),
                        IconKind::Outline,
                        palette.accent,
                    );
                    ui.add_space(5.0);
                    ui.label(
                        RichText::new(tr("此文档没有内嵌目录", "No embedded outline"))
                            .strong()
                            .size(14.0)
                            .color(palette.text_primary),
                    );
                    ui.label(
                        RichText::new(tr(
                            "在重要页面添加书签，即可从「笔记」返回。",
                            "Bookmark a page to find it again in Notes.",
                        ))
                        .size(12.0)
                        .color(palette.text_secondary),
                    );
                    ui.add_space(8.0);
                    if glass_ui::chip(
                        ui,
                        Some(IconKind::Thumbnails),
                        tr("浏览缩略图", "Browse pages"),
                        true,
                        palette,
                        30.0,
                    )
                    .clicked()
                    {
                        *active_sidebar_tab = SidebarTab::Thumbnails;
                    }
                });
            } else {
                show_outline_tab(ui, tab, outline_expanded, palette, &mut actions);
            }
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

    let gap = 8.0;
    let cols = 2;
    let cell_w = ((ui.available_width() - gap - 6.0) * 0.5).floor();
    let paper_w = cell_w - 12.0;
    let phys_thumb_w = (paper_w * ppp).round().clamp(140.0, 420.0) as u32;
    let sample_pt = tab.page_size_pt(1).rotated(tab.rotation);
    let aspect = (sample_pt.height / sample_pt.width.max(1.0)).clamp(0.55, 1.85);
    let thumb_h = (paper_w * aspect).clamp(72.0, 195.0);
    let row_h = thumb_h + 36.0;
    let total_rows = (total as usize).div_ceil(cols);

    // Only follow a page change if it moves the active thumbnail out of view.
    // Never reset the reader's scroll position while they browse other pages.
    let id = ui.make_persistent_id(("yejian_thumb_anchor", tab.id));
    let last = ui.ctx().data(|d| d.get_temp::<(u32, f32)>(id));
    let mut scroll = egui::ScrollArea::vertical()
        .id_salt(("yejian_thumbs_scroll", tab.id))
        .auto_shrink([false, false]);
    if last.is_none_or(|(p, _)| p != tab.current_page) {
        let top = (tab.current_page.saturating_sub(1) as usize / cols) as f32
            * (row_h + ui.spacing().item_spacing.y);
        let offset = last.map_or(0.0, |(_, y)| y);
        let height = ui.available_height();
        if top < offset || top + row_h > offset + height {
            scroll =
                scroll.vertical_scroll_offset((top - (height - row_h).max(0.0) * 0.5).max(0.0));
        }
    }
    let shown = scroll.show_rows(ui, row_h, total_rows, |ui, row_range| {
        for row in row_range {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for col in 0..cols {
                    let page = (row * cols + col + 1) as u32;
                    if page > total {
                        break;
                    }
                    let selected = page == tab.current_page;
                    let (cell, resp) = ui.allocate_exact_size(vec2(cell_w, row_h), Sense::click());
                    resp.widget_info(|| {
                        egui::WidgetInfo::selected(
                            egui::Role::Button,
                            true,
                            selected,
                            crate::trf!("第 {page} 页", "Page {page}"),
                        )
                    });
                    if selected || resp.hovered() || resp.has_focus() {
                        ui.painter().rect_filled(
                            cell,
                            10,
                            if selected {
                                palette.accent.gamma_multiply(0.12)
                            } else {
                                palette.card_hover
                            },
                        );
                    }
                    let pt = tab.page_size_pt(page).rotated(tab.rotation);
                    let scale = (paper_w / pt.width.max(1.0)).min(thumb_h / pt.height.max(1.0));
                    let rect = Rect::from_center_size(
                        pos2(cell.center().x, cell.top() + 6.0 + thumb_h * 0.5),
                        vec2(pt.width * scale, pt.height * scale),
                    );
                    let paper = theme_opts.paper_ink.paper.rgb;
                    ui.painter().add(
                        egui::Shadow {
                            offset: [0, 2],
                            blur: 6,
                            spread: 0,
                            color: palette.page_shadow,
                        }
                        .as_shape(rect, CornerRadius::same(4)),
                    );
                    let key = ThumbCacheKey {
                        doc_id: tab.id,
                        page,
                        phys_width: phys_thumb_w,
                        rotation: tab.rotation,
                        theme_sig,
                    };
                    if let Some(tex) = thumb_cache.get(&key) {
                        egui::Image::from_texture(&tex.handle)
                            .corner_radius(4)
                            .paint_at(ui, rect);
                    } else {
                        ui.painter().rect_filled(
                            rect,
                            4,
                            Color32::from_rgb(paper.r, paper.g, paper.b),
                        );
                        let ink = theme_opts.paper_ink.ink.rgb;
                        ui.painter().text(
                            rect.center(),
                            Align2::CENTER_CENTER,
                            page.to_string(),
                            FontId::monospace(15.0),
                            Color32::from_rgb(ink.r, ink.g, ink.b).gamma_multiply(0.4),
                        );
                        let req = RenderPageRequest::at_width(page, phys_thumb_w)
                            .with_rotation(tab.rotation)
                            .with_max_dimension(512);
                        worker.submit_thumbnail(key, tab.doc.clone(), req, theme_opts.clone());
                    }
                    ui.painter().rect_stroke(
                        rect,
                        4,
                        if selected {
                            Stroke::new(2.0, palette.accent)
                        } else if resp.hovered() || resp.has_focus() {
                            Stroke::new(1.2, palette.border_strong)
                        } else {
                            Stroke::new(1.0, palette.border_subtle)
                        },
                        StrokeKind::Inside,
                    );
                    if tab.is_page_bookmarked(page) {
                        let ribbon = Rect::from_min_size(
                            pos2(rect.right() - 19.0, rect.top() + 1.0),
                            Vec2::splat(16.0),
                        );
                        paint_icon(
                            ui.painter(),
                            ribbon,
                            IconKind::BookmarkFilled,
                            YEJIAN_SEAL_BG,
                        );
                    }
                    let center = pos2(cell.center().x, cell.bottom() - 14.0);
                    if selected {
                        let badge_w = (page.to_string().len() as f32 * 7.0 + 14.0).max(30.0);
                        ui.painter().rect_filled(
                            Rect::from_center_size(center, vec2(badge_w, 19.0)),
                            9,
                            palette.accent,
                        );
                    }
                    ui.painter().text(
                        center,
                        Align2::CENTER_CENTER,
                        page.to_string(),
                        FontId::monospace(11.5),
                        if selected {
                            palette.accent_fg
                        } else {
                            palette.text_secondary
                        },
                    );
                    if resp
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
                        actions.push(SidebarAction::JumpToPage(page));
                    }
                }
            });
        }
    });
    ui.ctx()
        .data_mut(|d| d.insert_temp(id, (tab.current_page, shown.state.clamped_offset().y)));
}

fn show_outline_tab(
    ui: &mut Ui,
    tab: &DocumentTab,
    outline_expanded: &mut OutlineExpandedSet,
    palette: &YejianPalette,
    actions: &mut Vec<SidebarAction>,
) {
    // The chapter being read: the last outline entry starting on or before the current page.
    let reading_page = outline_reading_page(&tab.outline, tab.current_page);
    egui::ScrollArea::vertical()
        .id_salt(("yejian_outline_scroll", tab.id))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            egui::Frame::new()
                .inner_margin(Margin::symmetric(4, 4))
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
        ui.spacing_mut().item_spacing.x = 4.0;
        let indent = (depth as f32 * 12.0).min(48.0);
        if indent > 0.0 {
            ui.add_space(indent);
        }

        if has_children {
            let disclosure_label = if is_expanded {
                crate::trf!("收起「{}」", "Collapse {}", node.title)
            } else {
                crate::trf!("展开「{}」", "Expand {}", node.title)
            };
            if glass_ui::disclosure_button(ui, is_expanded, &disclosure_label, palette)
                .on_hover_text(&disclosure_label)
                .clicked()
            {
                if expanded_set.contains(&key) {
                    expanded_set.remove(&key);
                } else {
                    expanded_set.insert(key);
                }
            }
        } else {
            ui.add_space(glass_ui::DISCLOSURE_SIZE + ui.spacing().item_spacing.x);
        }

        let row_w = (ui.available_width() - 4.0).max(80.0);
        let row_label = match node.page {
            Some(p) => crate::trf!("{}，第 {} 页", "{}, page {}", node.title, p),
            None => node.title.clone(),
        };
        let resp = glass_ui::nav_row(
            ui,
            vec2(row_w, 30.0),
            &row_label,
            is_current,
            palette,
            |ui, rect, _resp| {
                if is_current {
                    ui.painter().rect_filled(
                        Rect::from_center_size(
                            pos2(rect.left() + 2.0, rect.center().y),
                            vec2(3.0, 14.0),
                        ),
                        2,
                        palette.accent,
                    );
                }

                let page_str = node.page.map(|p| p.to_string()).unwrap_or_default();
                let right_reserve = if page_str.is_empty() {
                    6.0
                } else {
                    15.0 + 7.0 * page_str.len() as f32
                };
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
                        FontId::monospace(11.0),
                        if is_current {
                            palette.accent
                        } else {
                            palette.text_secondary
                        },
                    );
                }
            },
        );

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
    let page = tab.current_page;
    let bookmarked = tab.is_page_bookmarked(page);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let bookmark = if bookmarked {
            IconKind::BookmarkFilled
        } else {
            IconKind::Bookmark
        };
        let label = if bookmarked {
            tr("已收藏", "Saved")
        } else {
            tr("加书签", "Bookmark")
        };
        let bm_tip = if bookmarked {
            crate::trf!(
                "移除本页书签 ({})",
                "Remove bookmark ({})",
                crate::i18n::shortcut("D")
            )
        } else {
            crate::trf!(
                "收藏本页 ({})",
                "Bookmark this page ({})",
                crate::i18n::shortcut("D")
            )
        };
        if glass_ui::chip(ui, Some(bookmark), label, bookmarked, palette, 27.0)
            .on_hover_text(bm_tip)
            .clicked()
        {
            actions.push(SidebarAction::ToggleBookmarkCurrentPage);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if glass_ui::chip(ui, None, tr("导出 MD", "Export MD"), false, palette, 27.0)
                .on_hover_text(tr(
                    "将书签、高亮与笔记导出为 Markdown",
                    "Export bookmarks, highlights and notes as Markdown",
                ))
                .clicked()
            {
                actions.push(SidebarAction::ExportMarkdownNotes);
            }
        });
    });

    // Keep the composer in the scroll area. Even a long note can no longer push Save
    // or the rest of the annotations out of reach in a short window.
    egui::ScrollArea::vertical()
        .id_salt(("yejian_annotations_scroll", tab.id))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_width(ui.available_width() - 5.0);
            glass_ui::section(ui, palette, Margin::same(9), |ui| {
                ui.label(RichText::new(crate::trf!("第 {page} 页随记", "Note on page {page}"))
                    .size(12.5).strong().color(palette.text_primary));
                ui.add(egui::TextEdit::multiline(&mut tab.new_note_draft)
                    .desired_rows(2).desired_width(f32::INFINITY).margin(Margin::symmetric(8, 7))
                    .hint_text(tr("记下此刻的想法…", "Write a thought…")));
                ui.allocate_ui_with_layout(vec2(ui.available_width(), 26.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let can_save = !tab.new_note_draft.trim().is_empty();
                    let save = ui.add_enabled_ui(can_save, |ui| {
                        glass_ui::chip(ui, None, tr("保存笔记", "Save note"), true, palette, 26.0)
                    }).inner;
                    if save.clicked() {
                        let content = tab.new_note_draft.trim().to_string();
                        tab.new_note_draft.clear();
                        actions.push(SidebarAction::AddPageNote { page, content });
                    }
                });
            });
            let annotations = &tab.annotations;
            if annotations.bookmarks.is_empty() && annotations.highlights.is_empty() && annotations.notes.is_empty() {
                ui.add_space(14.0);
                ui.vertical_centered(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::hover());
                    paint_icon(ui.painter(), r, IconKind::Bookmark, palette.accent);
                    ui.add_space(4.0);
                    ui.label(RichText::new(tr("还没有书签或笔记", "No annotations yet"))
                        .size(13.5).strong().color(palette.text_primary));
                    ui.label(RichText::new(tr(
                        "添加书签、选中文字高亮，或在上方写下笔记。它们都会保存在这里。",
                        "Save a page, highlight a passage or write a note above. You'll find them here."))
                        .size(12.0).color(palette.text_secondary));
                });
                return;
            }

            if !annotations.bookmarks.is_empty() {
                section_title(ui, tr("书签", "Bookmarks"), annotations.bookmarks.len(), palette);
            }
            for bm in &annotations.bookmarks {
                let title = if bm.title == format!("第 {} 页", bm.page) || bm.title == format!("Page {}", bm.page)
                    || bm.title.trim().is_empty() {
                    crate::trf!("第 {} 页", "Page {}", bm.page)
                } else {
                    format!("{} · {}", bm.page, bm.title)
                };
                let row = annotation_header(ui, palette, bm.page == page, &title, None,
                    tr("删除书签", "Delete bookmark"));
                if row.jump { actions.push(SidebarAction::JumpToPage(bm.page)); }
                if row.delete { actions.push(SidebarAction::RemoveBookmark(bm.id.clone())); }
            }
            if !annotations.highlights.is_empty() {
                section_title(ui, tr("高亮摘录", "Highlights"), annotations.highlights.len(), palette);
            }
            for hl in &annotations.highlights {
                let editing = tab.editing_highlight_id.as_deref() == Some(hl.id.as_str());
                glass_ui::section(ui, palette, Margin::same(8), |ui| {
                    let title = crate::trf!("第 {} 页 · {}", "Page {} · {}", hl.page,
                        crate::i18n::highlight_label(hl.color));
                    let row = annotation_header(ui, palette, hl.page == page, &title,
                        Some((editing, tr("编辑批注", "Edit comment"))), tr("删除高亮", "Delete highlight"));
                    if row.jump { actions.push(SidebarAction::JumpToPage(hl.page)); }
                    if row.delete { actions.push(SidebarAction::RemoveHighlight(hl.id.clone())); }
                    if row.edit {
                        tab.editing_highlight_id = (!editing).then(|| hl.id.clone());
                        tab.editing_highlight_note_draft = hl.note.clone().unwrap_or_default();
                    }
                    let quote = egui::Frame::new().inner_margin(Margin { left: 10, ..Margin::ZERO })
                        .show(ui, |ui| {
                            ui.label(RichText::new(&hl.quote).size(12.5).color(palette.text_primary));
                        }).response.rect;
                    ui.painter().rect_filled(Rect::from_min_size(quote.min, vec2(3.0, quote.height())), 2,
                        hex_to_color32(hl.color.hex()));
                    if editing {
                        if let Some(save) = edit_note(ui, &mut tab.editing_highlight_note_draft, true, palette) {
                            if save {
                                let text = tab.editing_highlight_note_draft.trim();
                                actions.push(SidebarAction::UpdateHighlightNote {
                                    highlight_id: hl.id.clone(),
                                    note: (!text.is_empty()).then(|| text.to_owned()),
                                });
                            }
                            tab.editing_highlight_id = None;
                        }
                    } else if let Some(note) = hl.note.as_deref().filter(|s| !s.trim().is_empty()) {
                        ui.label(RichText::new(note).size(12.0).color(palette.accent));
                    }
                });
            }
            if !annotations.notes.is_empty() {
                section_title(ui, tr("页面笔记", "Page notes"), annotations.notes.len(), palette);
            }
            for note in &annotations.notes {
                let editing = tab.editing_note_id.as_deref() == Some(note.id.as_str());
                glass_ui::section(ui, palette, Margin::same(8), |ui| {
                    let title = crate::trf!("第 {} 页", "Page {}", note.page);
                    let row = annotation_header(ui, palette, note.page == page, &title,
                        Some((editing, tr("编辑笔记", "Edit note"))), tr("删除笔记", "Delete note"));
                    if row.jump { actions.push(SidebarAction::JumpToPage(note.page)); }
                    if row.delete { actions.push(SidebarAction::RemovePageNote(note.id.clone())); }
                    if row.edit {
                        tab.editing_note_id = (!editing).then(|| note.id.clone());
                        tab.editing_note_draft = note.content.clone();
                    }
                    if editing {
                        if let Some(save) = edit_note(ui, &mut tab.editing_note_draft, false, palette) {
                            if save {
                                actions.push(SidebarAction::UpdatePageNote {
                                    note_id: note.id.clone(),
                                    content: tab.editing_note_draft.trim().to_owned(),
                                });
                            }
                            tab.editing_note_id = None;
                        }
                    } else {
                        ui.label(RichText::new(&note.content).size(12.5).color(palette.text_primary));
                    }
                });
            }
        });
}

fn section_title(ui: &mut Ui, title: &str, count: usize, palette: &YejianPalette) {
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(title)
                .size(13.0)
                .strong()
                .color(palette.text_primary),
        );
        ui.label(
            RichText::new(count.to_string())
                .size(11.5)
                .monospace()
                .color(palette.accent),
        );
        glass_ui::hdivider(ui, palette);
    });
}

struct AnnotationAction {
    jump: bool,
    edit: bool,
    delete: bool,
}

fn annotation_header(
    ui: &mut Ui,
    palette: &YejianPalette,
    current: bool,
    title: &str,
    edit: Option<(bool, &str)>,
    delete_tip: &str,
) -> AnnotationAction {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        if edit.is_none() {
            let (r, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
            paint_icon(ui.painter(), r, IconKind::BookmarkFilled, YEJIAN_SEAL_BG);
        }
        let w = ui.available_width() - if edit.is_some() { 64.0 } else { 32.0 };
        let label = egui::Label::new(RichText::new(title).size(12.0).color(if current {
            palette.accent
        } else {
            palette.text_primary
        }))
        .truncate()
        .sense(Sense::click());
        let jump = ui
            .allocate_ui(vec2(w, 26.0), |ui| ui.add(label))
            .inner
            .on_hover_text(title)
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked();
        let edit = edit.is_some_and(|(active, tip)| {
            glass_ui::icon_button(ui, IconKind::Pen, tip, active, palette, 26.0).clicked()
        });
        ui.add_space(4.0);
        let delete =
            glass_ui::icon_button(ui, IconKind::Trash, delete_tip, false, palette, 26.0).clicked();
        AnnotationAction { jump, edit, delete }
    })
    .inner
}

fn edit_note(
    ui: &mut Ui,
    draft: &mut String,
    allow_empty: bool,
    palette: &YejianPalette,
) -> Option<bool> {
    ui.add(
        egui::TextEdit::multiline(draft)
            .desired_width(f32::INFINITY)
            .desired_rows(3),
    );
    ui.horizontal(|ui| {
        if ui
            .add_enabled_ui(allow_empty || !draft.trim().is_empty(), |ui| {
                glass_ui::chip(ui, None, tr("保存", "Save"), true, palette, 26.0)
            })
            .inner
            .clicked()
        {
            Some(true)
        } else if glass_ui::chip(ui, None, tr("取消", "Cancel"), false, palette, 26.0).clicked() {
            Some(false)
        } else {
            None
        }
    })
    .inner
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_frame(
        ctx: &egui::Context,
        viewport: Rect,
        ui_fn: impl FnMut(&mut egui::Ui),
    ) -> egui::FullOutput {
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(viewport),
                ..Default::default()
            },
            ui_fn,
        );
        out.textures_delta.clear();
        out
    }

    #[test]
    fn outline_nodes_use_24px_disclosure_aligned_leaves_and_accessible_nav_rows() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let palette = YejianPalette::for_polarity(false);
        let viewport = Rect::from_min_size(egui::Pos2::ZERO, vec2(320.0, 300.0));
        let nodes = [
            OutlineNode {
                title: "Chapter 1".into(),
                page: Some(1),
                level: 0,
                children: vec![OutlineNode {
                    title: "Section 1.1".into(),
                    page: Some(2),
                    level: 1,
                    children: vec![],
                }],
            },
            OutlineNode {
                title: "Chapter 2".into(),
                page: Some(5),
                level: 0,
                children: vec![],
            },
        ];
        let mut expanded = OutlineExpandedSet::default();
        let mut actions = Vec::new();

        let out = run_frame(&ctx, viewport, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                egui::Frame::new()
                    .inner_margin(Margin::symmetric(4, 4))
                    .show(ui, |ui| {
                        for (idx, node) in nodes.iter().enumerate() {
                            let path = format!("{idx}");
                            render_outline_node(
                                ui,
                                1,
                                1,
                                node,
                                &path,
                                0,
                                &mut expanded,
                                &palette,
                                &mut actions,
                            );
                        }
                    });
            });
        });

        let update = out
            .platform_output
            .accesskit_update
            .as_ref()
            .expect("accesskit update");
        let collapse_label = crate::trf!("收起「{}」", "Collapse {}", "Chapter 1");
        let ch1_label = crate::trf!("{}，第 {} 页", "{}, page {}", "Chapter 1", 1);
        let ch2_label = crate::trf!("{}，第 {} 页", "{}, page {}", "Chapter 2", 5);

        let disclosure_bounds = update
            .nodes
            .iter()
            .find_map(|(_, n)| {
                (n.role() == egui::accesskit::Role::Button
                    && n.label() == Some(collapse_label.as_str())
                    && n.is_expanded() == Some(true))
                .then(|| n.bounds())
                .flatten()
            })
            .expect("desktop outline disclosure button should expose expanded=true");
        assert!(
            disclosure_bounds.width() >= 24.0 && disclosure_bounds.height() >= 24.0,
            "disclosure target must be at least 24x24 px, got {:?}",
            disclosure_bounds
        );

        let ch1_bounds = update
            .nodes
            .iter()
            .find_map(|(_, n)| {
                (n.role() == egui::accesskit::Role::Button
                    && n.label() == Some(ch1_label.as_str())
                    && n.toggled() == Some(egui::accesskit::Toggled::True))
                .then(|| n.bounds())
                .flatten()
            })
            .expect("active outline row should expose Toggled::True");
        let ch2_bounds = update
            .nodes
            .iter()
            .find_map(|(_, n)| {
                (n.role() == egui::accesskit::Role::Button
                    && n.label() == Some(ch2_label.as_str())
                    && n.toggled() == Some(egui::accesskit::Toggled::False))
                .then(|| n.bounds())
                .flatten()
            })
            .expect("leaf outline row should expose Toggled::False");
        assert!(
            (ch1_bounds.x0 - ch2_bounds.x0).abs() < 0.5,
            "leaf outline row ({}) should align horizontally with parent row ({})",
            ch2_bounds.x0,
            ch1_bounds.x0
        );
    }
}
