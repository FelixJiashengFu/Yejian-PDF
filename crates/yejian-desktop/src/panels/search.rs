//! Floating full-text search. The input stays put as the count and the list change.

use eframe::egui::{self, Align2, FontId, Margin, Rect, RichText, Ui, pos2, vec2};

use crate::glass_ui;
use crate::i18n::tr;
use crate::icons::IconKind;
use crate::state::SearchState;
use crate::style::{YejianPalette, floating_glass};

#[derive(Debug, Clone)]
pub enum SearchAction {
    RunSearch,
    NextHit,
    PrevHit,
    JumpToHit(usize),
    Close,
}

pub fn show_floating_search_bar(
    ctx: &egui::Context,
    search: &mut SearchState,
    is_busy: bool,
    right_panel_width: f32,
    top_offset: f32,
    palette: &YejianPalette,
) -> Vec<SearchAction> {
    let mut actions = Vec::new();
    if !search.open {
        return actions;
    }

    let screen = ctx.content_rect();
    let available = screen.width() - right_panel_width - 32.0;
    let width = available.clamp(288.0, 456.0).min(screen.width() - 16.0);
    let pos = pos2(
        (screen.right() - right_panel_width - width - 16.0).max(screen.left() + 8.0),
        top_offset + 12.0,
    );

    egui::Area::new(egui::Id::unique("yejian_floating_search"))
        .fixed_pos(pos)
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            floating_glass(ui, palette, 18.0, Margin::symmetric(12, 10), |ui| {
                ui.set_width(width - 24.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let find = glass_ui::icon_button(
                        ui,
                        IconKind::Search,
                        tr("查找 (Enter)", "Find (Enter)"),
                        false,
                        palette,
                        28.0,
                    );
                    let search_label = tr("搜索全文", "Search document");
                    let input = glass_ui::labeled_text_edit(
                        ui,
                        egui::TextEdit::singleline(&mut search.query)
                            .desired_width((ui.available_width() - 116.0).max(56.0))
                            .margin(Margin::symmetric(9, 6))
                            .hint_text(search_label),
                        search_label,
                        palette,
                    );
                    // Single-line edits yield focus on Enter. Reclaim it so repeated
                    // Return / Shift+Return keeps moving through matches.
                    let enter = (input.lost_focus() || input.has_focus())
                        && ctx.input(|i| i.key_pressed(egui::Key::Enter));
                    if search.focus_requested || enter || find.clicked() {
                        input.request_focus();
                        search.focus_requested = false;
                    }

                    let case = glass_ui::chip(ui, None, "Aa", search.case_sensitive, palette, 26.0)
                        .on_hover_text(tr("区分大小写", "Match case"))
                        .clicked();
                    let regex = glass_ui::chip(ui, None, ".*", search.regex, palette, 26.0)
                        .on_hover_text(tr("正则表达式", "Regular expression"))
                        .clicked();
                    search.case_sensitive ^= case;
                    search.regex ^= regex;
                    if glass_ui::close_button(
                        ui,
                        tr("关闭搜索 (Esc)", "Close search (Esc)"),
                        palette,
                    )
                    .clicked()
                    {
                        actions.push(SearchAction::Close);
                    }

                    if input.changed() || case || regex {
                        // Prevent stale snippets / highlights and late replies for edited text.
                        search.request_id = 0;
                        search.result = None;
                        search.error = None;
                        search.flat_hits.clear();
                        search.active_hit_idx = 0;
                    }
                    if !search.query.trim().is_empty() && (enter || find.clicked() || case || regex)
                    {
                        if !search.flat_hits.is_empty()
                            && search.query.trim() == search.last_executed_query
                        {
                            actions.push(if enter && ctx.input(|i| i.modifiers.shift) {
                                SearchAction::PrevHit
                            } else {
                                SearchAction::NextHit
                            });
                        } else {
                            actions.push(SearchAction::RunSearch);
                        }
                    }
                });

                if is_busy && search.request_id != 0 {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(14.0).color(palette.accent));
                        ui.label(
                            RichText::new(tr("正在查找…", "Searching…"))
                                .size(12.0)
                                .color(palette.text_secondary),
                        );
                    });
                } else if let Some(err) = &search.error {
                    ui.add(
                        egui::Label::new(RichText::new(err).size(12.0).color(palette.danger))
                            .truncate(),
                    )
                    .on_hover_text(err);
                } else if !search.flat_hits.is_empty() {
                    show_results(ui, search, palette, &mut actions);
                } else if search.result.is_some() {
                    ui.label(
                        RichText::new(tr(
                            "未找到匹配项，试试更短的关键词。",
                            "No matches. Try a shorter phrase.",
                        ))
                        .size(12.0)
                        .color(palette.text_secondary),
                    );
                }
            });
        });

    actions
}

fn show_results(
    ui: &mut Ui,
    search: &mut SearchState,
    palette: &YejianPalette,
    actions: &mut Vec<SearchAction>,
) {
    let idx = search.active_hit_idx;
    let total = search.flat_hits.len();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        ui.label(
            RichText::new(format!("{} / {total}", idx + 1))
                .monospace()
                .size(12.5)
                .color(palette.accent),
        );
        if ui.available_width() > 210.0
            && let Some(hit) = search.active_hit()
        {
            ui.label(
                RichText::new(crate::trf!("第 {} 页", "Page {}", hit.page))
                    .size(12.0)
                    .color(palette.text_secondary),
            );
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if glass_ui::icon_button(
                ui,
                IconKind::ChevronDown,
                tr("展开或收起匹配列表", "Show or hide matches"),
                search.show_snippets,
                palette,
                28.0,
            )
            .clicked()
            {
                search.show_snippets = !search.show_snippets;
            }
            glass_ui::vdivider(ui, palette, 16.0);
            if glass_ui::icon_button(
                ui,
                IconKind::ChevronRight,
                tr("下一处 (Enter)", "Next match (Enter)"),
                false,
                palette,
                28.0,
            )
            .clicked()
            {
                actions.push(SearchAction::NextHit);
            }
            if glass_ui::icon_button(
                ui,
                IconKind::ChevronLeft,
                tr("上一处 (Shift+Enter)", "Previous match (Shift+Enter)"),
                false,
                palette,
                28.0,
            )
            .clicked()
            {
                actions.push(SearchAction::PrevHit);
            }
        });
    });
    if !search.show_snippets {
        return;
    }

    glass_ui::hdivider(ui, palette);
    // Follow keyboard navigation once. A manual scroll should stay where the reader left it.
    let id = ui.make_persistent_id("yejian_search_cursor");
    let cursor = (search.request_id, idx);
    let follow = ui.ctx().data_mut(|data| {
        let changed = data.get_temp::<(u64, usize)>(id) != Some(cursor);
        data.insert_temp(id, cursor);
        changed
    });
    let height =
        (ui.ctx().content_rect().bottom() - ui.next_widget_position().y - 70.0).clamp(56.0, 248.0);
    egui::ScrollArea::vertical()
        .id_salt(("yejian_search_snippets", search.request_id))
        .max_height(height)
        .show(ui, |ui| {
            egui::Frame::new()
                .inner_margin(Margin::symmetric(4, 4))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    for (i, hit) in search.flat_hits.iter().enumerate() {
                        let active = i == idx;
                        let snippet = &hit.snippet;
                        let row_label =
                            crate::trf!("第 {} 页：{}", "Page {}: {}", hit.page, snippet);
                        let resp = glass_ui::nav_row(
                            ui,
                            vec2((ui.available_width() - 4.0).max(120.0), 36.0),
                            &row_label,
                            active,
                            palette,
                            |ui, r, _resp| {
                                let page = format!("P.{}", hit.page);
                                let page_rect = ui.painter().text(
                                    pos2(r.left() + 9.0, r.center().y),
                                    Align2::LEFT_CENTER,
                                    page,
                                    FontId::monospace(11.5),
                                    if active {
                                        palette.accent
                                    } else {
                                        palette.text_secondary
                                    },
                                );
                                let clip = Rect::from_min_max(
                                    pos2(
                                        (r.left() + 52.0).max(page_rect.right() + 8.0),
                                        r.top(),
                                    ),
                                    pos2(r.right() - 8.0, r.bottom()),
                                );
                                let painter = ui.painter().with_clip_rect(clip);
                                let mut job = egui::text::LayoutJob::default();
                                let style = egui::TextFormat {
                                    font_id: FontId::proportional(12.5),
                                    color: palette.text_primary,
                                    ..Default::default()
                                };
                                // Keep the hit on screen even when the left context is a long CJK phrase.
                                let span = (!search.regex)
                                    .then(|| {
                                        literal_span(
                                            snippet,
                                            search.query.trim(),
                                            search.case_sensitive,
                                        )
                                    })
                                    .flatten();
                                let start = span.as_ref().map_or(0, |s| s.start);
                                let end = span.as_ref().map_or(0, |s| s.end);
                                let prefix = &snippet[..start];
                                let prefix_width = painter
                                    .layout_no_wrap(
                                        prefix.to_owned(),
                                        style.font_id.clone(),
                                        style.color,
                                    )
                                    .size()
                                    .x;
                                job.append(prefix, 0.0, style.clone());
                                if end > start {
                                    job.append(
                                        &snippet[start..end],
                                        0.0,
                                        egui::TextFormat {
                                            background: palette.search_fill,
                                            ..style.clone()
                                        },
                                    );
                                }
                                job.append(&snippet[end..], 0.0, style);
                                let galley = painter.layout_job(job);
                                let offset = (prefix_width - clip.width() * 0.3)
                                    .clamp(0.0, (galley.size().x - clip.width()).max(0.0));
                                painter.galley(
                                    pos2(
                                        clip.left() - offset,
                                        clip.center().y - galley.size().y * 0.5,
                                    ),
                                    galley,
                                    palette.text_primary,
                                );
                            },
                        );
                        if active && follow {
                            resp.scroll_to_me(None);
                        }
                        if resp.on_hover_text(snippet).clicked() {
                            actions.push(SearchAction::JumpToHit(i));
                        }
                    }
                });
        });
}

fn literal_span(
    snippet: &str,
    query: &str,
    case_sensitive: bool,
) -> Option<std::ops::Range<usize>> {
    if query.is_empty() {
        return None;
    }
    // ASCII folding keeps UTF-8 byte offsets intact. If a Unicode case fold changes
    // length, leave the snippet as-is and let the PDF's search rectangles locate it.
    let start = if case_sensitive {
        snippet.find(query)
    } else {
        snippet
            .to_ascii_lowercase()
            .find(&query.to_ascii_lowercase())
    }?;
    Some(start..start + query.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::SearchHitCursor;

    fn run_frame(
        ctx: &egui::Context,
        viewport: Rect,
        time: f64,
        ui_fn: impl FnMut(&mut egui::Ui),
    ) -> egui::FullOutput {
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(viewport),
                time: Some(time),
                ..Default::default()
            },
            ui_fn,
        );
        out.textures_delta.clear();
        out
    }

    fn has_accent_focus_ring(
        shapes: &[egui::epaint::ClippedShape],
        palette: &YejianPalette,
    ) -> bool {
        fn visit(shape: &egui::Shape, accent: egui::Color32) -> bool {
            match shape {
                egui::Shape::Rect(r) => {
                    r.stroke.color == accent && (r.stroke.width - 2.0).abs() < 0.01
                }
                egui::Shape::Vec(v) => v.iter().any(|s| visit(s, accent)),
                _ => false,
            }
        }
        shapes.iter().any(|cs| visit(&cs.shape, palette.accent))
    }

    #[test]
    fn literal_hit_ranges_preserve_multibyte_boundaries() {
        let text = "…云端读 PDF，慢一点。";
        assert_eq!(
            &text[literal_span(text, "读 pdf", false).unwrap()],
            "读 PDF"
        );
        assert!(literal_span(text, "pdf", true).is_none());
        assert!(literal_span(text, "", false).is_none());
    }

    #[test]
    fn floating_search_bar_exposes_labeled_input_and_accessible_snippet_rows() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let palette = YejianPalette::for_polarity(true);
        let viewport = Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 600.0));
        let mut search = SearchState {
            open: true,
            focus_requested: true,
            query: "PDF".into(),
            last_executed_query: "PDF".into(),
            request_id: 1,
            show_snippets: true,
            active_hit_idx: 0,
            flat_hits: vec![
                SearchHitCursor {
                    page: 2,
                    match_index_on_page: 0,
                    snippet: "First PDF match".into(),
                },
                SearchHitCursor {
                    page: 5,
                    match_index_on_page: 0,
                    snippet: "Second PDF match".into(),
                },
            ],
            ..Default::default()
        };

        // Frame 1 settles the new floating Area; Frame 2 requests focus; Frame 3 paints full-opacity focus ring.
        search.focus_requested = false;
        let _ = run_frame(&ctx, viewport, 0.0, |ui| {
            let _ = show_floating_search_bar(ui.ctx(), &mut search, false, 0.0, 48.0, &palette);
        });
        search.focus_requested = true;
        let out = run_frame(&ctx, viewport, 0.5, |ui| {
            let _ = show_floating_search_bar(ui.ctx(), &mut search, false, 0.0, 48.0, &palette);
        });
        let update = out
            .platform_output
            .accesskit_update
            .as_ref()
            .expect("accesskit update");

        let expected_input_label = tr("搜索全文", "Search document");
        assert!(
            update.nodes.iter().any(|(_, n)| {
                n.role() == egui::accesskit::Role::TextInput
                    && n.label() == Some(expected_input_label)
            }),
            "desktop search input should expose localized AccessKit label"
        );

        let active_label = crate::trf!("第 {} 页：{}", "Page {}: {}", 2, "First PDF match");
        let inactive_label = crate::trf!("第 {} 页：{}", "Page {}: {}", 5, "Second PDF match");
        assert!(
            update.nodes.iter().any(|(_, n)| {
                n.role() == egui::accesskit::Role::Button
                    && n.label() == Some(active_label.as_str())
                    && n.toggled() == Some(egui::accesskit::Toggled::True)
            }),
            "active desktop snippet row should expose Button role, localized name, and Toggled::True"
        );
        assert!(
            update.nodes.iter().any(|(_, n)| {
                n.role() == egui::accesskit::Role::Button
                    && n.label() == Some(inactive_label.as_str())
                    && n.toggled() == Some(egui::accesskit::Toggled::False)
            }),
            "inactive desktop snippet row should expose Button role, localized name, and Toggled::False"
        );

        let focused = run_frame(&ctx, viewport, 1.0, |ui| {
            let _ = show_floating_search_bar(ui.ctx(), &mut search, false, 0.0, 48.0, &palette);
        });
        assert!(
            has_accent_focus_ring(&focused.shapes, &palette),
            "focused desktop search input should paint focus ring"
        );
    }
}
