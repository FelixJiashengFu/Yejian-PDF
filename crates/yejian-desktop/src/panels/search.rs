//! Floating Full-Text Search Bar (`Ctrl/Cmd+F`) with literal/case-sensitive/regex toggles,
//! match counter, next/prev navigation (`Enter`/`Shift+Enter`), and clickable snippets.

use eframe::egui::{
    self, Align2, Color32, CornerRadius, Margin, RichText, Sense, Stroke, Vec2, pos2, vec2,
};

use crate::icons::{IconKind, paint_icon};
use crate::state::SearchState;
use crate::style::{YejianPalette, floating_card_frame};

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
    let bar_w = 430.0f32.min((screen.width() - right_panel_width - 32.0).max(280.0));
    let pos = pos2(
        (screen.right() - right_panel_width - bar_w - 18.0).max(16.0),
        top_offset + 12.0,
    );

    egui::Area::new(egui::Id::unique("yejian_floating_search"))
        .fixed_pos(pos)
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            floating_card_frame(palette, 12, Margin::symmetric(12, 8)).show(ui, |ui| {
                ui.set_width(bar_w - 24.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    let (sr, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                    paint_icon(ui.painter(), sr, IconKind::Search, palette.text_secondary);

                    let input_w = (bar_w - 246.0).max(110.0);
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut search.query)
                            .desired_width(input_w)
                            .hint_text("搜索全文内容 (Enter 查找)..."),
                    );
                    if search.focus_requested {
                        resp.request_focus();
                        search.focus_requested = false;
                    }

                    // Enter / Shift+Enter inside search box
                    if resp.has_focus() {
                        let (enter, shift) =
                            ctx.input(|i| (i.key_pressed(egui::Key::Enter), i.modifiers.shift));
                        if enter {
                            if search.query != search.last_executed_query || search.result.is_none()
                            {
                                actions.push(SearchAction::RunSearch);
                            } else if shift {
                                actions.push(SearchAction::PrevHit);
                            } else {
                                actions.push(SearchAction::NextHit);
                            }
                        }
                    }

                    // Case-sensitive toggle (Aa)
                    let aa_btn =
                        toggle_chip(ui, "Aa", search.case_sensitive, "区分大小写", palette);
                    if aa_btn.clicked() {
                        search.case_sensitive = !search.case_sensitive;
                        if !search.query.trim().is_empty() {
                            actions.push(SearchAction::RunSearch);
                        }
                    }

                    // Regex toggle (.*)
                    let re_btn = toggle_chip(ui, ".*", search.regex, "正则表达式搜索", palette);
                    if re_btn.clicked() {
                        search.regex = !search.regex;
                        if !search.query.trim().is_empty() {
                            actions.push(SearchAction::RunSearch);
                        }
                    }

                    // Match counter
                    let count_str = if is_busy {
                        "...".to_string()
                    } else if search.flat_hits.is_empty() {
                        if search.result.is_some() {
                            "0 / 0".to_string()
                        } else {
                            String::new()
                        }
                    } else {
                        format!("{} / {}", search.active_hit_idx + 1, search.flat_hits.len())
                    };
                    if !count_str.is_empty() {
                        ui.label(
                            RichText::new(count_str)
                                .size(11.0)
                                .monospace()
                                .color(palette.text_secondary),
                        );
                    }

                    // Prev / Next buttons
                    let (pr, presp) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::click());
                    if presp.hovered() {
                        ui.painter()
                            .rect_filled(pr, CornerRadius::same(5), palette.card_hover);
                    }
                    paint_icon(
                        ui.painter(),
                        pr.shrink(4.0),
                        IconKind::ChevronLeft,
                        palette.text_primary,
                    );
                    if presp.on_hover_text("上一处 (Shift+Enter)").clicked() {
                        actions.push(SearchAction::PrevHit);
                    }

                    let (nr, nresp) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::click());
                    if nresp.hovered() {
                        ui.painter()
                            .rect_filled(nr, CornerRadius::same(5), palette.card_hover);
                    }
                    paint_icon(
                        ui.painter(),
                        nr.shrink(4.0),
                        IconKind::ChevronRight,
                        palette.text_primary,
                    );
                    if nresp.on_hover_text("下一处 (Enter)").clicked() {
                        actions.push(SearchAction::NextHit);
                    }

                    // Toggle snippet list
                    if !search.flat_hits.is_empty() {
                        let (lr, lresp) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::click());
                        if lresp.hovered() || search.show_snippets {
                            ui.painter()
                                .rect_filled(lr, CornerRadius::same(5), palette.card_hover);
                        }
                        paint_icon(
                            ui.painter(),
                            lr.shrink(4.0),
                            IconKind::ChevronDown,
                            palette.text_secondary,
                        );
                        if lresp.on_hover_text("展开/收起匹配列表").clicked() {
                            search.show_snippets = !search.show_snippets;
                        }
                    }

                    // Close search
                    let (cr, cresp) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::click());
                    if cresp.hovered() {
                        ui.painter()
                            .rect_filled(cr, CornerRadius::same(5), palette.card_hover);
                    }
                    paint_icon(
                        ui.painter(),
                        cr.shrink(4.5),
                        IconKind::Close,
                        palette.text_secondary,
                    );
                    if cresp.on_hover_text("关闭搜索 (Esc)").clicked() {
                        actions.push(SearchAction::Close);
                    }
                });

                if let Some(err) = &search.error {
                    ui.add_space(4.0);
                    ui.label(RichText::new(err).size(11.0).color(palette.danger));
                }

                // Expandable clickable snippet results
                if search.show_snippets && !search.flat_hits.is_empty() {
                    ui.add_space(6.0);
                    let sep = ui.allocate_space(vec2(ui.available_width(), 1.0)).1;
                    ui.painter()
                        .rect_filled(sep, CornerRadius::ZERO, palette.divider);
                    ui.add_space(4.0);

                    egui::ScrollArea::vertical()
                        .id_salt("yejian_search_snippets")
                        .max_height(210.0)
                        .show(ui, |ui| {
                            for (idx, hit) in search.flat_hits.iter().enumerate() {
                                let active = idx == search.active_hit_idx;
                                let (r, resp) = ui.allocate_exact_size(
                                    vec2(ui.available_width(), 28.0),
                                    Sense::click(),
                                );
                                if active {
                                    ui.painter().rect_filled(
                                        r,
                                        CornerRadius::same(6),
                                        palette.card_active,
                                    );
                                } else if resp.hovered() {
                                    ui.painter().rect_filled(
                                        r,
                                        CornerRadius::same(6),
                                        palette.card_hover,
                                    );
                                }
                                ui.painter().text(
                                    pos2(r.left() + 6.0, r.center().y),
                                    Align2::LEFT_CENTER,
                                    format!("P.{}", hit.page),
                                    egui::FontId::monospace(10.5),
                                    palette.accent_warm,
                                );
                                let clip = egui::Rect::from_min_max(
                                    pos2(r.left() + 40.0, r.top()),
                                    pos2(r.right() - 6.0, r.bottom()),
                                );
                                ui.painter().with_clip_rect(clip).text(
                                    pos2(clip.left(), r.center().y),
                                    Align2::LEFT_CENTER,
                                    &hit.snippet,
                                    egui::FontId::proportional(11.5),
                                    if active {
                                        palette.text_primary
                                    } else {
                                        palette.text_secondary
                                    },
                                );
                                if resp.clicked() {
                                    actions.push(SearchAction::JumpToHit(idx));
                                }
                            }
                        });
                }
            });
        });

    actions
}

fn toggle_chip(
    ui: &mut egui::Ui,
    label: &str,
    active: bool,
    tooltip: &str,
    palette: &YejianPalette,
) -> egui::Response {
    let btn = egui::Button::new(
        RichText::new(label)
            .size(11.0)
            .monospace()
            .color(if active {
                palette.accent_pill_fg
            } else {
                palette.text_secondary
            }),
    )
    .fill(if active {
        palette.accent_pill_bg
    } else {
        Color32::TRANSPARENT
    })
    .stroke(Stroke::new(1.0, palette.border_subtle))
    .corner_radius(CornerRadius::same(5));
    ui.add_sized(vec2(26.0, 22.0), btn).on_hover_text(tooltip)
}
