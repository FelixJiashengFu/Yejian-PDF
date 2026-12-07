//! Minimalist Yejian Top Chrome (brand seal, multi-tab strip, crisp vector toolbar & `外观` pill),
//! Floating Bottom Pill (`< 01 / 10 > | - 100% + ↔` + layout/rotation), Subtle Progress Hairline,
//! and Focus Timer / Pomodoro & Session Stats HUD.

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Margin, Rect, RichText, Sense, Stroke, StrokeKind,
    Ui, Vec2, pos2, vec2,
};

use crate::cli::LayoutMode;
use crate::icons::{IconKind, draw_yejian_seal, icon_button, paint_icon, pill_button};
use crate::state::{DocumentTab, FocusTimerState, PointerTool, ZoomMode};
use crate::style::{YEJIAN_SEAL_BG, YejianPalette, floating_card_frame};

#[derive(Debug, Clone)]
pub enum ChromeAction {
    OpenFileDialog,
    SelectTab(usize),
    CloseTab(usize),
    ToggleSidebar,
    ToggleSearch,
    ToggleDualSpread,
    ToggleCoverPage,
    SetLayout(LayoutMode),
    TogglePointerTool,
    ToggleFocusRuler,
    ToggleFocusTimer,
    ToggleToolkit,
    ToggleAppearance,
    ToggleFullscreen,
    PrevPage,
    NextPage,
    JumpToPage(u32),
    ZoomIn,
    ZoomOut,
    SetZoomMode(ZoomMode),
    RotateCw,
    ToggleBookmark,
}

/// Top serene bar modeled after `media/mac-reading.png` and `media/win-reading-options.png`.
#[allow(clippy::too_many_arguments)]
pub fn show_top_bar(
    ui: &mut Ui,
    tabs: &[DocumentTab],
    active_tab_idx: usize,
    sidebar_open: bool,
    appearance_open: bool,
    search_open: bool,
    focus_ruler_open: bool,
    focus_timer_open: bool,
    toolkit_open: bool,
    fullscreen: bool,
    palette: &YejianPalette,
) -> Vec<ChromeAction> {
    let mut actions = Vec::new();
    let active_tab = tabs.get(active_tab_idx);

    ui.horizontal(|ui| {
        ui.set_height(38.0);
        ui.spacing_mut().item_spacing.x = 6.0;

        // 1. Iconic Yejian Vermilion Seal + Brand Wordmark
        let (seal_rect, _) = ui.allocate_exact_size(Vec2::splat(25.0), Sense::hover());
        draw_yejian_seal(ui.painter(), seal_rect);

        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = -2.0;
            ui.add_space(2.0);
            ui.label(
                RichText::new("页间")
                    .size(14.0)
                    .strong()
                    .color(palette.text_primary),
            );
            ui.label(
                RichText::new("PDF READER")
                    .size(7.8)
                    .color(palette.text_muted),
            );
        });

        // Subtle vertical divider
        ui.add_space(4.0);
        let (div_r, _) = ui.allocate_exact_size(vec2(1.0, 20.0), Sense::hover());
        ui.painter()
            .rect_filled(div_r, CornerRadius::ZERO, palette.divider);
        ui.add_space(4.0);

        // 2. Single document title OR crisp multi-tab strip
        if tabs.len() == 1
            && let Some(t) = active_tab
        {
            ui.label(
                RichText::new(t.title())
                    .size(13.0)
                    .color(palette.text_primary),
            );
            ui.label(
                RichText::new(format!("· {} 页", t.page_count()))
                    .size(11.5)
                    .color(palette.text_muted),
            );
            if t.tiled_mode_active {
                let badge = egui::Frame::new()
                    .fill(palette.badge_bg)
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::symmetric(6, 2));
                badge.show(ui, |ui| {
                    ui.label(
                        RichText::new("分块超清")
                            .size(10.0)
                            .color(palette.accent_warm),
                    );
                });
            }
        } else if tabs.len() > 1 {
            egui::ScrollArea::horizontal()
                .id_salt("yejian_tab_strip")
                .max_width((ui.available_width() - 340.0).max(160.0))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        for (idx, t) in tabs.iter().enumerate() {
                            let is_active = idx == active_tab_idx;
                            let short_name = truncate_label(&t.title(), 20);
                            let fill = if is_active {
                                palette.card_active
                            } else {
                                Color32::TRANSPARENT
                            };
                            egui::Frame::new()
                                .fill(fill)
                                .stroke(Stroke::new(
                                    1.0,
                                    if is_active {
                                        palette.border_subtle
                                    } else {
                                        Color32::TRANSPARENT
                                    },
                                ))
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(Margin::symmetric(8, 3))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 4.0;
                                        if ui
                                            .add(
                                                egui::Button::new(
                                                    RichText::new(short_name).size(12.0).color(
                                                        if is_active {
                                                            palette.text_primary
                                                        } else {
                                                            palette.text_secondary
                                                        },
                                                    ),
                                                )
                                                .frame(false),
                                            )
                                            .clicked()
                                        {
                                            actions.push(ChromeAction::SelectTab(idx));
                                        }
                                        let (cr, cresp) = ui
                                            .allocate_exact_size(Vec2::splat(14.0), Sense::click());
                                        paint_icon(
                                            ui.painter(),
                                            cr.shrink(2.5),
                                            IconKind::Close,
                                            palette.text_muted,
                                        );
                                        if cresp.on_hover_text("关闭标签页").clicked() {
                                            actions.push(ChromeAction::CloseTab(idx));
                                        }
                                    });
                                });
                        }
                    });
                });
        }

        // 3. Right clean icon group + signature `外观` pill
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;

            if icon_button(
                ui,
                if fullscreen {
                    IconKind::ExitFullscreen
                } else {
                    IconKind::Fullscreen
                },
                "禅意全屏 (F / Esc)",
                fullscreen,
                palette,
            )
            .clicked()
            {
                actions.push(ChromeAction::ToggleFullscreen);
            }

            if pill_button(ui, IconKind::Appearance, "外观", appearance_open, palette)
                .on_hover_text("阅读外观：24 背景 / 15 纸墨 / 智能保图 (B)")
                .clicked()
            {
                actions.push(ChromeAction::ToggleAppearance);
            }

            if icon_button(
                ui,
                IconKind::Toolkit,
                "PDF 工具箱：提取 / 拆分 / 合并 / 导出 / 体检 (⌘K)",
                toolkit_open,
                palette,
            )
            .clicked()
            {
                actions.push(ChromeAction::ToggleToolkit);
            }

            if active_tab.is_some() {
                if icon_button(
                    ui,
                    IconKind::Timer,
                    "专注番茄钟与阅读统计",
                    focus_timer_open,
                    palette,
                )
                .clicked()
                {
                    actions.push(ChromeAction::ToggleFocusTimer);
                }

                if icon_button(
                    ui,
                    IconKind::FocusRuler,
                    "阅读专注尺 (R)",
                    focus_ruler_open,
                    palette,
                )
                .clicked()
                {
                    actions.push(ChromeAction::ToggleFocusRuler);
                }

                let is_dual = active_tab.is_some_and(|t| t.layout == LayoutMode::DualSpread);
                if icon_button(ui, IconKind::DualPage, "双页书本对开 (D)", is_dual, palette)
                    .clicked()
                {
                    actions.push(ChromeAction::ToggleDualSpread);
                }

                let is_bm = active_tab.is_some_and(|t| t.is_page_bookmarked(t.current_page));
                if icon_button(
                    ui,
                    if is_bm {
                        IconKind::BookmarkFilled
                    } else {
                        IconKind::Bookmark
                    },
                    "收藏/取消当前页书签 (⌘D)",
                    is_bm,
                    palette,
                )
                .clicked()
                {
                    actions.push(ChromeAction::ToggleBookmark);
                }

                if icon_button(ui, IconKind::Search, "全文搜索 (⌘F)", search_open, palette)
                    .clicked()
                {
                    actions.push(ChromeAction::ToggleSearch);
                }

                if icon_button(
                    ui,
                    IconKind::Sidebar,
                    "缩略图 / 目录 / 书签笔记侧栏 (T)",
                    sidebar_open,
                    palette,
                )
                .clicked()
                {
                    actions.push(ChromeAction::ToggleSidebar);
                }
            }

            if icon_button(
                ui,
                IconKind::OpenFolder,
                "打开 PDF 文件 (⌘O)",
                false,
                palette,
            )
            .clicked()
            {
                actions.push(ChromeAction::OpenFileDialog);
            }
        });
    });

    actions
}

/// Floating translucent bottom control pill (`< 01 / 10 > | - 100% + ↔` + compact mode controls).
#[allow(clippy::too_many_arguments)]
pub fn show_bottom_floating_pill(
    ctx: &egui::Context,
    tab: &DocumentTab,
    viewport_rect: Rect,
    page_jump_editing: &mut bool,
    page_jump_buf: &mut String,
    palette: &YejianPalette,
) -> Vec<ChromeAction> {
    let mut actions = Vec::new();
    let total = tab.page_count();

    let pill_y = (viewport_rect.bottom() - 50.0).max(viewport_rect.top() + 16.0);
    let center_x = viewport_rect.center().x;

    egui::Area::new(egui::Id::unique("yejian_bottom_pill"))
        .anchor(
            Align2::CENTER_BOTTOM,
            vec2(center_x - ctx.content_rect().center().x, -16.0),
        )
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            floating_card_frame(palette, 20, Margin::symmetric(12, 5)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;

                    // Prev page
                    if small_pill_icon(ui, IconKind::ChevronLeft, "上一页 (←)", false, palette)
                        .clicked()
                    {
                        actions.push(ChromeAction::PrevPage);
                    }

                    // Page indicator / inline page jump input
                    if *page_jump_editing {
                        let resp = ui.add(
                            egui::TextEdit::singleline(page_jump_buf)
                                .desired_width(36.0)
                                .font(egui::TextStyle::Monospace),
                        );
                        let enter = ctx.input(|i| i.key_pressed(egui::Key::Enter));
                        let esc = ctx.input(|i| i.key_pressed(egui::Key::Escape));
                        if esc {
                            *page_jump_editing = false;
                        } else if enter || resp.lost_focus() {
                            if let Ok(p) = page_jump_buf.trim().parse::<u32>() {
                                actions.push(ChromeAction::JumpToPage(p));
                            }
                            *page_jump_editing = false;
                        }
                    } else {
                        let page_label = format!("{:02}", tab.current_page);
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(page_label)
                                        .size(12.5)
                                        .monospace()
                                        .strong()
                                        .color(palette.text_primary),
                                )
                                .frame(false),
                            )
                            .on_hover_text("点击输入页码快速跳转")
                            .clicked()
                        {
                            *page_jump_buf = tab.current_page.to_string();
                            *page_jump_editing = true;
                        }
                    }
                    ui.label(
                        RichText::new(format!("/ {:02}", total))
                            .size(12.0)
                            .monospace()
                            .color(palette.text_muted),
                    );

                    // Next page
                    if small_pill_icon(ui, IconKind::ChevronRight, "下一页 (→)", false, palette)
                        .clicked()
                    {
                        actions.push(ChromeAction::NextPage);
                    }

                    pill_divider(ui, palette);

                    // Zoom out
                    if small_pill_icon(ui, IconKind::Minus, "缩小 (-)", false, palette).clicked()
                    {
                        actions.push(ChromeAction::ZoomOut);
                    }

                    // Zoom menu dropdown
                    let zoom_text = format!("{:.0}%", tab.effective_zoom_pct);
                    ui.menu_button(
                        RichText::new(zoom_text)
                            .size(12.0)
                            .monospace()
                            .color(palette.text_primary),
                        |ui| {
                            ui.set_min_width(120.0);
                            if ui.button("适合宽度 (0)").clicked() {
                                actions.push(ChromeAction::SetZoomMode(ZoomMode::FitWidth));
                                ui.close();
                            }
                            if ui.button("适合整页").clicked() {
                                actions.push(ChromeAction::SetZoomMode(ZoomMode::FitPage));
                                ui.close();
                            }
                            ui.separator();
                            for pct in [50.0, 75.0, 100.0, 125.0, 150.0, 200.0, 300.0, 400.0, 500.0]
                            {
                                let lbl = if pct >= 300.0 {
                                    format!("{pct:.0}% (分块超清)")
                                } else {
                                    format!("{pct:.0}%")
                                };
                                if ui.button(lbl).clicked() {
                                    actions.push(ChromeAction::SetZoomMode(ZoomMode::Custom(pct)));
                                    ui.close();
                                }
                            }
                        },
                    );

                    // Zoom in
                    if small_pill_icon(ui, IconKind::Plus, "放大 (+)", false, palette).clicked() {
                        actions.push(ChromeAction::ZoomIn);
                    }

                    // Fit width & Fit page
                    if small_pill_icon(
                        ui,
                        IconKind::FitWidth,
                        "适合宽度 (0)",
                        matches!(tab.zoom_mode, ZoomMode::FitWidth),
                        palette,
                    )
                    .clicked()
                    {
                        actions.push(ChromeAction::SetZoomMode(ZoomMode::FitWidth));
                    }
                    if small_pill_icon(
                        ui,
                        IconKind::FitPage,
                        "适合整页",
                        matches!(tab.zoom_mode, ZoomMode::FitPage),
                        palette,
                    )
                    .clicked()
                    {
                        actions.push(ChromeAction::SetZoomMode(ZoomMode::FitPage));
                    }

                    pill_divider(ui, palette);

                    // Layout selector cycle / direct buttons
                    let (layout_icon, layout_tip, next_layout) = match tab.layout {
                        LayoutMode::Continuous => (
                            IconKind::ContinuousScroll,
                            "当前：连续滚动（点击切换单页）",
                            LayoutMode::Single,
                        ),
                        LayoutMode::Single => (
                            IconKind::SinglePage,
                            "当前：单页模式（点击切换双页）",
                            LayoutMode::DualSpread,
                        ),
                        LayoutMode::DualSpread => (
                            IconKind::DualPage,
                            "当前：双页书本对开（点击切换连续）",
                            LayoutMode::Continuous,
                        ),
                    };
                    if small_pill_icon(ui, layout_icon, layout_tip, false, palette).clicked() {
                        actions.push(ChromeAction::SetLayout(next_layout));
                    }

                    if tab.layout == LayoutMode::DualSpread {
                        let cover_lbl = if tab.cover_page { "封面" } else { "对开" };
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(cover_lbl)
                                        .size(11.0)
                                        .color(palette.accent_warm),
                                )
                                .frame(false),
                            )
                            .on_hover_text("切换第 1 页是否作为单独封面")
                            .clicked()
                        {
                            actions.push(ChromeAction::ToggleCoverPage);
                        }
                    }

                    // Pointer tool toggle (Text Select vs Hand Pan)
                    let is_hand = tab.pointer_tool == PointerTool::HandPan;
                    if small_pill_icon(
                        ui,
                        if is_hand {
                            IconKind::Hand
                        } else {
                            IconKind::TextSelect
                        },
                        if is_hand {
                            "抓手拖拽模式（点击切换划词选择，按住 Space 也可临时拖拽）"
                        } else {
                            "划词高亮模式（点击切换抓手拖拽）"
                        },
                        is_hand,
                        palette,
                    )
                    .clicked()
                    {
                        actions.push(ChromeAction::TogglePointerTool);
                    }

                    // Rotate 90° CW
                    if small_pill_icon(
                        ui,
                        IconKind::RotateCw,
                        &format!(
                            "顺时针旋转 90° (Shift+R · 当前 {}°)",
                            tab.rotation.degrees()
                        ),
                        tab.rotation.degrees() != 0,
                        palette,
                    )
                    .clicked()
                    {
                        actions.push(ChromeAction::RotateCw);
                    }
                });
            });
        });

    let _ = pill_y;
    actions
}

/// Subtle 2.5px reading progress hairline at the bottom edge of the viewport.
pub fn paint_bottom_progress_bar(
    ctx: &egui::Context,
    viewport_rect: Rect,
    current_page: u32,
    total_pages: u32,
    palette: &YejianPalette,
) {
    let ratio = (current_page as f32 / total_pages.max(1) as f32).clamp(0.0, 1.0);
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::unique("yejian_progress_hairline"),
    ));
    let bar_h = 2.5;
    let track = Rect::from_min_max(
        pos2(viewport_rect.left(), viewport_rect.bottom() - bar_h),
        viewport_rect.max,
    );
    painter.rect_filled(track, CornerRadius::ZERO, palette.divider);
    let fill = Rect::from_min_max(
        track.min,
        pos2(track.left() + track.width() * ratio, track.max.y),
    );
    painter.rect_filled(fill, CornerRadius::ZERO, YEJIAN_SEAL_BG);
}

/// Floating Focus Timer / Pomodoro & Live Session Reading Stats Card (bottom-left of viewport).
pub fn show_focus_timer_hud(
    ctx: &egui::Context,
    timer: &mut FocusTimerState,
    tab: &DocumentTab,
    viewport_rect: Rect,
    palette: &YejianPalette,
) {
    if !timer.visible {
        return;
    }

    let pos = pos2(
        viewport_rect.left() + 18.0,
        (viewport_rect.bottom() - 164.0).max(56.0),
    );
    egui::Area::new(egui::Id::unique("yejian_focus_timer_hud"))
        .fixed_pos(pos)
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            floating_card_frame(palette, 12, Margin::same(12)).show(ui, |ui| {
                ui.set_width(232.0);
                ui.horizontal(|ui| {
                    let (ir, _) = ui.allocate_exact_size(Vec2::splat(15.0), Sense::hover());
                    paint_icon(ui.painter(), ir, IconKind::Timer, palette.accent_warm);
                    ui.label(
                        RichText::new(if timer.pomodoro_mode {
                            "专注番茄钟"
                        } else {
                            "自由阅读计时"
                        })
                        .size(12.5)
                        .strong()
                        .color(palette.text_primary),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let (cr, cresp) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::click());
                        paint_icon(
                            ui.painter(),
                            cr.shrink(3.5),
                            IconKind::Close,
                            palette.text_muted,
                        );
                        if cresp.clicked() {
                            timer.visible = false;
                        }
                    });
                });

                ui.add_space(6.0);
                let secs = timer.display_secs();
                let mins = secs / 60;
                let rem = secs % 60;
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("{mins:02}:{rem:02}"))
                            .size(24.0)
                            .monospace()
                            .strong()
                            .color(palette.text_primary),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .small_button(if timer.running { "暂停" } else { "开始" })
                            .clicked()
                        {
                            timer.running = !timer.running;
                            timer.last_tick = timer.running.then(std::time::Instant::now);
                        }
                        if ui.small_button("重置").clicked() {
                            timer.accumulated_secs = 0.0;
                            timer.last_tick = timer.running.then(std::time::Instant::now);
                        }
                    });
                });

                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    for (label, mode, target) in [
                        ("25m", true, 25 * 60),
                        ("45m", true, 45 * 60),
                        ("正计时", false, 0),
                    ] {
                        let active = timer.pomodoro_mode == mode
                            && (!mode || timer.pomodoro_target_secs == target);
                        if ui
                            .selectable_label(active, RichText::new(label).size(11.0))
                            .clicked()
                        {
                            timer.pomodoro_mode = mode;
                            if mode {
                                timer.pomodoro_target_secs = target;
                            }
                            timer.accumulated_secs = 0.0;
                            timer.last_tick = timer.running.then(std::time::Instant::now);
                        }
                    }
                });

                ui.add_space(6.0);
                let sep = ui.allocate_space(vec2(ui.available_width(), 1.0)).1;
                ui.painter()
                    .rect_filled(sep, CornerRadius::ZERO, palette.divider);
                ui.add_space(5.0);

                // Live session stats & ETA
                let elapsed = tab.session_start_instant.elapsed().as_secs();
                let pages_visited = tab.session_visited_pages.len().max(1);
                let remaining_pages = tab.page_count().saturating_sub(tab.current_page);
                let pace_pph = if elapsed >= 15 {
                    (pages_visited as f64) / (elapsed as f64 / 3600.0)
                } else {
                    0.0
                };
                let eta_str = if pace_pph > 0.5 && remaining_pages > 0 {
                    let eta_mins = ((remaining_pages as f64 / pace_pph) * 60.0).ceil() as u64;
                    format!("预计余 {eta_mins} 分钟")
                } else if remaining_pages == 0 {
                    "已读至末页".to_string()
                } else {
                    "正在估算节奏".to_string()
                };

                ui.label(
                    RichText::new(format!(
                        "本次已读 {} 页 · 用时 {}m{}s",
                        pages_visited,
                        elapsed / 60,
                        elapsed % 60
                    ))
                    .size(11.0)
                    .color(palette.text_secondary),
                );
                ui.label(
                    RichText::new(format!(
                        "进度 {:.0}% · {eta_str}",
                        (tab.current_page as f32 / tab.page_count().max(1) as f32) * 100.0
                    ))
                    .size(11.0)
                    .color(palette.text_muted),
                );
            });
        });
}

fn small_pill_icon(
    ui: &mut Ui,
    icon: IconKind,
    tooltip: &str,
    active: bool,
    palette: &YejianPalette,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(25.0), Sense::click());
    if active {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(7), palette.card_active);
        ui.painter().rect_stroke(
            rect.shrink(0.5),
            CornerRadius::same(7),
            Stroke::new(1.0, palette.border_subtle),
            StrokeKind::Inside,
        );
    } else if resp.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(7), palette.card_hover);
    }
    let fg = if active || resp.hovered() {
        palette.text_primary
    } else {
        palette.text_secondary
    };
    paint_icon(ui.painter(), rect.shrink(5.5), icon, fg);
    resp.on_hover_text(tooltip)
}

fn pill_divider(ui: &mut Ui, palette: &YejianPalette) {
    let (r, _) = ui.allocate_exact_size(vec2(1.0, 15.0), Sense::hover());
    ui.painter()
        .rect_filled(r, CornerRadius::ZERO, palette.divider);
}

fn truncate_label(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        s.to_string()
    } else {
        let head: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        format!("{head}…")
    }
}

#[allow(dead_code)]
fn _keep_font_import(_: FontId) {}
