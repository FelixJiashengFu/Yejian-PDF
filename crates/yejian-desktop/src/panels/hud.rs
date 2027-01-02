//! Minimalist Yejian Top Chrome (brand seal, multi-tab strip, crisp vector toolbar & `外观` pill),
//! Floating Bottom Pill (`< 01 / 10 > | - 100% + ↔` + layout/rotation), Subtle Progress Hairline,
//! and Focus Timer / Pomodoro & Session Stats HUD.

use eframe::egui::{
    self, Align2, CornerRadius, Margin, Rect, RichText, Sense, Ui, Vec2, pos2, vec2,
};

use crate::cli::LayoutMode;
use crate::glass::{self, Surface};
use crate::glass_ui;
use crate::icons::{IconKind, draw_yejian_seal, icon_button, paint_icon, pill_button};
use crate::panels::flight::FocusFlightController;
use crate::shared_ui::truncate_label;
use crate::state::{DocumentTab, FocusModeChoice, FocusTimerState, PointerTool, ZoomMode};
use crate::style::{YejianPalette, floating_glass};

/// Screen rectangles of top-bar buttons that anchor floating popovers.
#[derive(Debug, Clone, Copy, Default)]
pub struct TopBarAnchors {
    pub focus_btn: Option<Rect>,
    pub more_tools_btn: Option<Rect>,
}

#[derive(Debug, Clone)]
pub enum ChromeAction {
    OpenFileDialog,
    OpenPrint,
    SaveAsPdf,
    /// Fold the brand capsule down to the seal, or unfold it.
    ToggleBrandCollapsed,
    /// Enter or leave handwriting mode.
    ToggleInk,
    /// Events from the ink toolbar.
    Ink(Vec<crate::ink::InkEvent>),
    SelectTab(usize),
    CloseTab(usize),
    ToggleSidebar,
    ToggleSearch,
    ToggleDualSpread,
    ToggleCoverPage,
    SetLayout(LayoutMode),
    TogglePointerTool,
    ToggleFocusRuler,
    ToggleFocusPopover,
    ToggleMoreToolsPopover,
    StartFocusPomodoro,
    PauseFocusPomodoro,
    HideFocusPomodoro,
    OpenFocusFlight,
    ToggleFlightPause,
    ToggleToolkit,
    OpenPet,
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

/// Top toolbar: rows of Liquid Glass capsules floating over the backdrop, after the
/// kit's layout guide (rows 40 / 48 pt, glass buttons at least 8 pt apart).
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
    focus_timer_running: bool,
    focus_flight_open: bool,
    focus_flight_active: bool,
    focus_popover_open: bool,
    more_tools_popover_open: bool,
    toolkit_open: bool,
    fullscreen: bool,
    script_subtitle: bool,
    brand_collapsed: bool,
    palette: &YejianPalette,
) -> (Vec<ChromeAction>, TopBarAnchors) {
    let mut actions = Vec::new();
    let mut anchors = TopBarAnchors::default();
    let active_tab = tabs.get(active_tab_idx);
    let display_width = ui.available_width();
    let script_subtitle = script_subtitle && display_width > 965.0;

    ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;

        // 1. Brand + document capsule. Clicking the seal or 页间 folds it down to the seal.
        glass_ui::capsule(ui, palette, true, |ui| {
            ui.set_height(32.0);
            ui.add_space(3.0);
            let (seal_rect, seal_resp) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::click());
            draw_yejian_seal(ui.painter(), seal_rect);
            glass_ui::focus_ring(
                ui,
                &seal_resp,
                seal_rect,
                seal_rect.width() * 0.21,
                palette,
            );
            let fold_tip = if brand_collapsed {
                crate::i18n::tr("展开品牌条", "Show the brand bar")
            } else {
                crate::i18n::tr("收起品牌条", "Fold the brand bar")
            };
            let mut toggled = seal_resp.on_hover_text(fold_tip).clicked();
            if brand_collapsed {
                ui.add_space(3.0);
                if toggled {
                    actions.push(ChromeAction::ToggleBrandCollapsed);
                }
                return;
            }
            ui.add_space(4.0);
            let word = crate::icons::brand_lockup(ui, palette, script_subtitle, 18.0);
            if word.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            toggled |= word.on_hover_text(fold_tip).clicked();
            if toggled {
                actions.push(ChromeAction::ToggleBrandCollapsed);
            }

            if tabs.len() == 1
                && let Some(t) = active_tab
            {
                ui.add_space(6.0);
                glass_ui::vdivider(ui, palette, 18.0);
                ui.add_space(6.0);
                let room = display_width - if script_subtitle { 882.0 } else { 816.0 };
                crate::icons::document_label(
                    ui,
                    palette,
                    &truncate_label(&t.doc.title(), (room / 14.5).clamp(5.0, 42.0) as usize),
                    t.doc.source_format(),
                    t.page_count(),
                );
                if t.tiled_mode_active && display_width >= 940.0 {
                    egui::Frame::new()
                        .fill(palette.badge_bg)
                        .corner_radius(CornerRadius::same(9))
                        .inner_margin(Margin::symmetric(7, 2))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(crate::i18n::tr("分块超清", "Tiled HD"))
                                    .size(10.0)
                                    .color(palette.accent_warm),
                            );
                        });
                }
                ui.add_space(8.0);
            } else {
                ui.add_space(8.0);
            }
        });

        // 2. Multi-document tabs share one capsule; the active one is a lens.
        if tabs.len() > 1 {
            egui::ScrollArea::horizontal()
                .id_salt("yejian_tab_strip")
                .max_width((ui.available_width() - 400.0).max(122.0))
                .show(ui, |ui| {
                    glass_ui::capsule(ui, palette, true, |ui| {
                        ui.set_height(32.0);
                        for (idx, t) in tabs.iter().enumerate() {
                            let is_active = idx == active_tab_idx;
                            let format_label = t.doc.source_format().label();
                            let short_name = truncate_label(&t.doc.title(), 18);
                            let tooltip = format!("{} ({})", t.title(), format_label);
                            if glass_ui::lens_chip_with_badge(
                                ui,
                                &short_name,
                                format_label,
                                is_active,
                                palette,
                                28.0,
                            )
                            .on_hover_text(tooltip)
                            .clicked()
                            {
                                actions.push(ChromeAction::SelectTab(idx));
                            }
                            if glass_ui::icon_button(
                                ui,
                                IconKind::Close,
                                crate::i18n::tr("关闭标签页", "Close tab"),
                                is_active,
                                palette,
                                24.0,
                            )
                            .clicked()
                            {
                                actions.push(ChromeAction::CloseTab(idx));
                            }
                        }
                    });
                });
        }

        // 3. Right-hand 3 glass capsules (laid out right to left):
        //    [Navigation: Open / Sidebar / Search / Bookmark]
        //    [Focus & Tools: Focus / More Tools]
        //    [Display: Look / Zen Fullscreen]
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;

            // Display capsule (rightmost): Look pill + Zen Fullscreen
            glass_ui::capsule(ui, palette, true, |ui| {
                if icon_button(
                    ui,
                    if fullscreen {
                        IconKind::ExitFullscreen
                    } else {
                        IconKind::Fullscreen
                    },
                    crate::i18n::tr("禅意全屏 (F / Esc)", "Zen full screen (F / Esc)"),
                    fullscreen,
                    palette,
                )
                .clicked()
                {
                    actions.push(ChromeAction::ToggleFullscreen);
                }

                if pill_button(
                    ui,
                    IconKind::Appearance,
                    crate::i18n::tr("外观", "Look"),
                    appearance_open,
                    palette,
                )
                .on_hover_text(crate::i18n::tr(
                    "阅读外观：24 背景 / 15 纸墨 / 清晰 / 界面 (B)",
                    "Appearance: 24 backdrops / 15 inks / clarity / interface (B)",
                ))
                .clicked()
                {
                    actions.push(ChromeAction::ToggleAppearance);
                }
            });

            // Focus & Tools capsule (middle): unified Focus button + More Tools overflow button
            let is_dual = active_tab.is_some_and(|t| t.layout == LayoutMode::DualSpread);
            let more_tools_active =
                more_tools_popover_open || toolkit_open || focus_ruler_open || is_dual;
            let focus_active =
                focus_popover_open || focus_timer_open || focus_flight_open || focus_flight_active;
            glass_ui::capsule(ui, palette, true, |ui| {
                let more_resp = icon_button(
                    ui,
                    IconKind::MoreHoriz,
                    crate::i18n::tr(
                        "更多工具：PDF 工具箱 / 宠物花园 / 阅读专注尺 / 双页对开",
                        "More tools: PDF toolbox / Pet garden / Reading ruler / Two-page spread",
                    ),
                    more_tools_active,
                    palette,
                );
                anchors.more_tools_btn = Some(more_resp.rect);
                if more_resp.clicked() {
                    actions.push(ChromeAction::ToggleMoreToolsPopover);
                }

                let focus_tip = if focus_flight_active {
                    crate::i18n::tr(
                        "专注：专注飞行中（点击管理或切换番茄钟）",
                        "Focus: Focus Flight active (click to manage or switch to Pomodoro)",
                    )
                } else if focus_timer_running {
                    crate::i18n::tr(
                        "专注：番茄钟计时中（点击管理或切换专注飞行）",
                        "Focus: Pomodoro running (click to manage or switch to Focus Flight)",
                    )
                } else {
                    crate::i18n::tr(
                        "专注：番茄钟 / 专注飞行 (G)",
                        "Focus: Pomodoro / Focus Flight (G)",
                    )
                };
                let focus_resp = icon_button(
                    ui,
                    IconKind::Focus,
                    focus_tip,
                    focus_active,
                    palette,
                );
                anchors.focus_btn = Some(focus_resp.rect);
                if focus_resp.clicked() {
                    actions.push(ChromeAction::ToggleFocusPopover);
                }
            });

            // Navigation capsule (leftmost of right group): Open PDF, Sidebar, Search, Bookmark, Print
            glass_ui::capsule(ui, palette, true, |ui| {
                if active_tab.is_some() {
                    let print_tip = crate::trf!(
                        "打印文档 ({})",
                        "Print document ({})",
                        crate::i18n::shortcut("P")
                    );
                    if icon_button(ui, IconKind::Print, &print_tip, false, palette).clicked() {
                        actions.push(ChromeAction::OpenPrint);
                    }

                    let is_bm = active_tab.is_some_and(|t| t.is_page_bookmarked(t.current_page));
                    let bm_tip = crate::trf!(
                        "收藏/取消当前页书签 ({})",
                        "Toggle bookmark on this page ({})",
                        crate::i18n::shortcut("D")
                    );
                    if icon_button(
                        ui,
                        if is_bm {
                            IconKind::BookmarkFilled
                        } else {
                            IconKind::Bookmark
                        },
                        &bm_tip,
                        is_bm,
                        palette,
                    )
                    .clicked()
                    {
                        actions.push(ChromeAction::ToggleBookmark);
                    }

                    let search_tip = crate::trf!(
                        "全文搜索 ({})",
                        "Search full text ({})",
                        crate::i18n::shortcut("F")
                    );
                    if icon_button(
                        ui,
                        IconKind::Search,
                        &search_tip,
                        search_open,
                        palette,
                    )
                    .clicked()
                    {
                        actions.push(ChromeAction::ToggleSearch);
                    }

                    if icon_button(
                        ui,
                        IconKind::Sidebar,
                        crate::i18n::tr(
                            "缩略图 / 目录 / 书签笔记侧栏 (T)",
                            "Thumbnails / contents / notes sidebar (T)",
                        ),
                        sidebar_open,
                        palette,
                    )
                    .clicked()
                    {
                        actions.push(ChromeAction::ToggleSidebar);
                    }
                }

                let open_tip = crate::trf!(
                    "打开文件 ({})",
                    "Open file ({})",
                    crate::i18n::shortcut("O")
                );
                if icon_button(
                    ui,
                    IconKind::OpenFolder,
                    &open_tip,
                    false,
                    palette,
                )
                .clicked()
                {
                    actions.push(ChromeAction::OpenFileDialog);
                }
            });
        });
    });

    (actions, anchors)
}

/// Compact floating glass Focus chooser popover anchored below the unified Focus top-bar button.
#[allow(clippy::too_many_arguments)]
pub fn show_focus_popover(
    ctx: &egui::Context,
    open: &mut bool,
    mode: &mut FocusModeChoice,
    anchor: Option<Rect>,
    has_doc: bool,
    timer: &FocusTimerState,
    flight: &FocusFlightController,
    palette: &YejianPalette,
) -> Vec<ChromeAction> {
    let mut actions = Vec::new();
    if !*open {
        return actions;
    }

    let screen = ctx.content_rect();
    let popover_w = 268.0f32;
    let anchor_rect = anchor.unwrap_or_else(|| {
        Rect::from_min_size(pos2(screen.right() - 220.0, screen.top() + 8.0), vec2(32.0, 32.0))
    });
    let pos = pos2(
        (anchor_rect.right() - popover_w).clamp(screen.left() + 12.0, screen.right() - popover_w - 12.0),
        (anchor_rect.bottom() + 10.0).min(screen.bottom() - 160.0),
    );

    let area = egui::Area::new(egui::Id::unique("yejian_focus_popover"))
        .fixed_pos(pos)
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            floating_glass(ui, palette, 18.0, Margin::same(12), |ui| {
                ui.set_width(popover_w - 24.0);
                ui.spacing_mut().item_spacing.y = 8.0;

                // Segmented switcher: Pomodoro (MM:SS) | Focus Flight
                let timer_secs = timer.display_secs();
                let pomo_label = format!(
                    "{} ({:02}:{:02})",
                    crate::i18n::tr("番茄钟", "Pomodoro"),
                    timer_secs / 60,
                    timer_secs % 60
                );
                let flight_badge = flight.active.as_ref().map(|f| {
                    let rem = f.remaining_secs();
                    format!("{:02}:{:02}", rem / 60, rem % 60)
                });
                let mut flight_seg =
                    glass_ui::Seg::text(crate::i18n::tr("专注飞行", "Focus Flight"));
                if let Some(ref b) = flight_badge {
                    flight_seg = flight_seg.badge(b);
                }
                let segs = [glass_ui::Seg::text(&pomo_label), flight_seg];
                let current = match *mode {
                    FocusModeChoice::Pomodoro => 0,
                    FocusModeChoice::Flight => 1,
                };
                if let Some(i) = glass_ui::segmented(
                    ui,
                    "yejian_focus_popover_tabs",
                    &segs,
                    current,
                    palette,
                    32.0,
                    true,
                ) {
                    *mode = if i == 0 {
                        FocusModeChoice::Pomodoro
                    } else {
                        FocusModeChoice::Flight
                    };
                }

                match *mode {
                    FocusModeChoice::Pomodoro => {
                        if !has_doc {
                            ui.label(
                                RichText::new(crate::i18n::tr(
                                    "打开文档后即可启用番茄钟计时。",
                                    "Open a document to start a Pomodoro timer.",
                                ))
                                .size(11.5)
                                .color(palette.text_secondary),
                            );
                        } else {
                            if flight.is_running() {
                                ui.label(
                                    RichText::new(crate::i18n::tr(
                                        "专注飞行进行中 · 开始番茄钟将暂停航程",
                                        "Focus Flight is running · Starting pauses the flight",
                                    ))
                                    .size(11.0)
                                    .color(palette.accent_warm),
                                );
                            }
                            if timer.is_active() {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    if glass_ui::chip(
                                        ui,
                                        None,
                                        crate::i18n::tr("暂停番茄钟", "Pause Pomodoro"),
                                        true,
                                        palette,
                                        32.0,
                                    )
                                    .clicked()
                                    {
                                        actions.push(ChromeAction::PauseFocusPomodoro);
                                        *open = false;
                                    }
                                    if glass_ui::chip(
                                        ui,
                                        None,
                                        crate::i18n::tr("隐藏", "Hide"),
                                        false,
                                        palette,
                                        32.0,
                                    )
                                    .clicked()
                                    {
                                        actions.push(ChromeAction::HideFocusPomodoro);
                                        *open = false;
                                    }
                                });
                            } else {
                                let cta = if timer.visible {
                                    crate::i18n::tr("继续专注", "Resume Focus")
                                } else {
                                    crate::i18n::tr("开始专注", "Start Focus")
                                };
                                if full_width_primary_button(ui, cta, palette, 34.0).clicked() {
                                    actions.push(ChromeAction::StartFocusPomodoro);
                                    *open = false;
                                }
                            }
                        }
                    }
                    FocusModeChoice::Flight => {
                        if timer.is_active() {
                            ui.label(
                                RichText::new(crate::i18n::tr(
                                    "番茄钟运行中 · 启动专注飞行将暂停番茄钟",
                                    "Pomodoro is running · Starting pauses Pomodoro",
                                ))
                                .size(11.0)
                                .color(palette.accent_warm),
                            );
                        }
                        if let Some(active) = &flight.active {
                            let rem = active.remaining_secs();
                            let dest = if active.mystery {
                                "???"
                            } else {
                                active.to_iata.as_str()
                            };
                            let status = if active.paused {
                                crate::i18n::tr("已暂停", "Paused")
                            } else {
                                crate::i18n::tr("航行中", "In flight")
                            };
                            ui.label(
                                RichText::new(format!(
                                    "{} → {dest} · {:02}:{:02} · {status}",
                                    active.from_iata,
                                    rem / 60,
                                    rem % 60
                                ))
                                .size(11.5)
                                .monospace()
                                .color(palette.text_secondary),
                            );
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                if glass_ui::chip(
                                    ui,
                                    Some(IconKind::Airplane),
                                    crate::i18n::tr("查看航图 (G)", "View Flight (G)"),
                                    true,
                                    palette,
                                    32.0,
                                )
                                .clicked()
                                {
                                    actions.push(ChromeAction::OpenFocusFlight);
                                    *open = false;
                                }
                                if glass_ui::chip(
                                    ui,
                                    None,
                                    if active.paused {
                                        crate::i18n::tr("继续", "Resume")
                                    } else {
                                        crate::i18n::tr("暂停", "Pause")
                                    },
                                    false,
                                    palette,
                                    32.0,
                                )
                                .clicked()
                                {
                                    actions.push(ChromeAction::ToggleFlightPause);
                                    *open = false;
                                }
                            });
                        } else if full_width_primary_button(
                            ui,
                            crate::i18n::tr("开启专注飞行 (G)", "Start Focus Flight (G)"),
                            palette,
                            34.0,
                        )
                        .clicked()
                        {
                            actions.push(ChromeAction::OpenFocusFlight);
                            *open = false;
                        }
                    }
                }
            });
        });

    if ctx.input(|i| i.pointer.any_pressed())
        && let Some(ptr) = ctx.pointer_interact_pos()
        && !area.response.rect.contains(ptr)
        && !anchor_rect.contains(ptr)
    {
        *open = false;
    }

    actions
}

/// Compact floating glass More Tools overflow popover anchored below the More Tools button.
#[allow(clippy::too_many_arguments)]
pub fn show_more_tools_popover(
    ctx: &egui::Context,
    open: &mut bool,
    anchor: Option<Rect>,
    has_doc: bool,
    can_save_as_pdf: bool,
    toolkit_open: bool,
    focus_ruler_open: bool,
    is_dual_spread: bool,
    palette: &YejianPalette,
) -> Vec<ChromeAction> {
    let mut actions = Vec::new();
    if !*open {
        return actions;
    }

    let screen = ctx.content_rect();
    let popover_w = 240.0f32;
    let anchor_rect = anchor.unwrap_or_else(|| {
        Rect::from_min_size(pos2(screen.right() - 180.0, screen.top() + 8.0), vec2(32.0, 32.0))
    });
    let pos = pos2(
        (anchor_rect.right() - popover_w).clamp(screen.left() + 12.0, screen.right() - popover_w - 12.0),
        (anchor_rect.bottom() + 10.0).min(screen.bottom() - 200.0),
    );

    let toolkit_shortcut = crate::i18n::shortcut("K");

    let area = egui::Area::new(egui::Id::unique("yejian_more_tools_popover"))
        .fixed_pos(pos)
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            floating_glass(ui, palette, 16.0, Margin::same(8), |ui| {
                ui.set_width(popover_w - 16.0);
                ui.spacing_mut().item_spacing.y = 4.0;

                let save_pdf_tip = if can_save_as_pdf {
                    crate::i18n::tr(
                        "将当前已转换的文档直接另存为 PDF",
                        "Save the converted document directly as a PDF",
                    )
                } else {
                    crate::i18n::tr(
                        "打开非 PDF 文档后可另存为 PDF",
                        "Open a non-PDF document to save as PDF",
                    )
                };
                if more_tool_row(
                    ui,
                    IconKind::Download,
                    crate::i18n::tr("另存为 PDF", "Save as PDF"),
                    "",
                    false,
                    can_save_as_pdf,
                    palette,
                )
                .on_hover_text(save_pdf_tip)
                .clicked()
                {
                    actions.push(ChromeAction::SaveAsPdf);
                    *open = false;
                }

                if more_tool_row(
                    ui,
                    IconKind::Toolkit,
                    crate::i18n::tr("PDF 工具箱", "PDF Toolbox"),
                    &toolkit_shortcut,
                    toolkit_open,
                    true,
                    palette,
                )
                .clicked()
                {
                    actions.push(ChromeAction::ToggleToolkit);
                    *open = false;
                }

                if more_tool_row(
                    ui,
                    IconKind::Sparkles,
                    crate::i18n::tr("宠物花园", "Pet garden"),
                    "",
                    false,
                    true,
                    palette,
                )
                .clicked()
                {
                    actions.push(ChromeAction::OpenPet);
                    *open = false;
                }

                if more_tool_row(
                    ui,
                    IconKind::FocusRuler,
                    crate::i18n::tr("阅读专注尺", "Reading Ruler"),
                    "R",
                    focus_ruler_open,
                    has_doc,
                    palette,
                )
                .clicked()
                {
                    actions.push(ChromeAction::ToggleFocusRuler);
                    *open = false;
                }

                if more_tool_row(
                    ui,
                    IconKind::DualPage,
                    crate::i18n::tr("双页书本对开", "Two-page Spread"),
                    "D",
                    is_dual_spread,
                    has_doc,
                    palette,
                )
                .clicked()
                {
                    actions.push(ChromeAction::ToggleDualSpread);
                    *open = false;
                }
            });
        });

    if ctx.input(|i| i.pointer.any_pressed())
        && let Some(ptr) = ctx.pointer_interact_pos()
        && !area.response.rect.contains(ptr)
        && !anchor_rect.contains(ptr)
    {
        *open = false;
    }

    actions
}

fn full_width_primary_button(
    ui: &mut Ui,
    label: &str,
    palette: &YejianPalette,
    height: f32,
) -> egui::Response {
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    if ui.is_rect_visible(rect) {
        let glass = palette
            .glass(Surface::Lens)
            .radius(height * 0.5)
            .tint(palette.accent)
            .elevation(0.8)
            .hover(if resp.hovered() { 1.0 } else { 0.0 });
        ui.painter().add(glass.shape(ui.ctx(), rect));
        let galley = ui.painter().layout_no_wrap(
            label.to_string(),
            egui::FontId::proportional(13.0),
            palette.accent_fg,
        );
        ui.painter().galley(
            pos2(
                rect.center().x - galley.size().x * 0.5,
                rect.center().y - galley.size().y * 0.5,
            ),
            galley,
            palette.accent_fg,
        );
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label)
    });
    resp
}

fn more_tool_row(
    ui: &mut Ui,
    icon: IconKind,
    label: &str,
    shortcut: &str,
    active: bool,
    enabled: bool,
    palette: &YejianPalette,
) -> egui::Response {
    let width = ui.available_width();
    let height = 34.0;
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(vec2(width, height), sense);
    if ui.is_rect_visible(rect) {
        if active || (enabled && resp.hovered()) {
            let bg = palette
                .glass(glass::Surface::Lens)
                .radius(10.0)
                .opacity(if active { 0.85 } else { 0.45 })
                .elevation(if active { 0.5 } else { 0.0 });
            ui.painter().add(bg.shape(ui.ctx(), rect));
        }

        let icon_color = if !enabled {
            palette.text_muted.gamma_multiply(0.6)
        } else if active {
            palette.accent
        } else {
            palette.text_secondary
        };
        let text_color = if !enabled {
            palette.text_muted.gamma_multiply(0.6)
        } else if active {
            palette.accent
        } else {
            palette.text_primary
        };

        let icon_rect = Rect::from_center_size(
            pos2(rect.left() + 18.0, rect.center().y),
            Vec2::splat(16.0),
        );
        paint_icon(ui.painter(), icon_rect, icon, icon_color);

        let label_galley = ui.painter().layout_no_wrap(
            label.to_string(),
            egui::FontId::proportional(13.0),
            text_color,
        );
        ui.painter().galley(
            pos2(rect.left() + 34.0, rect.center().y - label_galley.size().y * 0.5),
            label_galley,
            text_color,
        );

        let key_galley = ui.painter().layout_no_wrap(
            shortcut.to_string(),
            egui::FontId::monospace(11.0),
            palette.text_muted,
        );
        let key_x = rect.right() - 10.0 - key_galley.size().x;
        ui.painter().galley(
            pos2(key_x, rect.center().y - key_galley.size().y * 0.5),
            key_galley,
            palette.text_muted,
        );

        if active {
            ui.painter()
                .circle_filled(pos2(key_x - 10.0, rect.center().y), 3.0, palette.accent);
        }
    }
    if enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if enabled {
        glass_ui::focus_ring(ui, &resp, rect, 10.0, palette);
    }
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, enabled, active, label)
    });
    resp
}

/// Floating translucent bottom control pill (`< 01 / 10 > | - 100% + ↔` + compact mode controls).
#[allow(clippy::too_many_arguments)]
pub fn show_bottom_floating_pill(
    ctx: &egui::Context,
    tab: &DocumentTab,
    viewport_rect: Rect,
    page_jump_editing: &mut bool,
    page_jump_buf: &mut String,
    page_jump_focus_requested: &mut bool,
    palette: &YejianPalette,
) -> Vec<ChromeAction> {
    let mut actions = Vec::new();
    let total = tab.page_count();

    let center_x = viewport_rect.center().x;

    egui::Area::new(egui::Id::unique("yejian_bottom_pill"))
        .anchor(
            Align2::CENTER_BOTTOM,
            vec2(center_x - ctx.content_rect().center().x, -16.0),
        )
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            floating_glass(ui, palette, 22.0, Margin::symmetric(8, 4), |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 3.0;

                    // Prev page
                    if small_pill_icon(ui, IconKind::ChevronLeft, crate::i18n::tr("上一页 (←)", "Previous page (←)"), false, palette)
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
                        if *page_jump_focus_requested {
                            resp.request_focus();
                            *page_jump_focus_requested = false;
                        }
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
                        let page_label = tab.current_page.to_string();
                        ui.spacing_mut().button_padding.x = 0.0;
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(page_label)
                                        .size(13.5)
                                        .strong()
                                        .color(palette.text_primary),
                                )
                                .frame(false),
                            )
                            .on_hover_text(crate::i18n::tr("点击输入页码快速跳转", "Click to type a page number"))
                            .clicked()
                        {
                            *page_jump_buf = tab.current_page.to_string();
                            *page_jump_editing = true;
                            *page_jump_focus_requested = true;
                        }
                    }
                    ui.label(
                        RichText::new(format!("/ {total}"))
                            .size(13.5)
                            .color(palette.text_muted),
                    );

                    // Next page
                    if small_pill_icon(ui, IconKind::ChevronRight, crate::i18n::tr("下一页 (→)", "Next page (→)"), false, palette)
                        .clicked()
                    {
                        actions.push(ChromeAction::NextPage);
                    }

                    pill_divider(ui, palette);

                    // Zoom out
                    if small_pill_icon(ui, IconKind::Minus, crate::i18n::tr("缩小 (-)", "Zoom out (-)"), false, palette).clicked()
                    {
                        actions.push(ChromeAction::ZoomOut);
                    }

                    // Zoom menu dropdown
                    let zoom_text = format!("{:.0}%", tab.effective_zoom_pct);
                    // The label sits on the glass like the icons around it.
                    let idle = &mut ui.visuals_mut().widgets.inactive;
                    idle.weak_bg_fill = egui::Color32::TRANSPARENT;
                    idle.bg_stroke = egui::Stroke::NONE;
                    ui.spacing_mut().button_padding.x = 4.0;
                    ui.menu_button(
                        RichText::new(zoom_text)
                            .size(12.0)
                            .monospace()
                            .strong()
                            .color(palette.text_primary),
                        |ui| {
                            ui.set_min_width(120.0);
                            if ui.button(crate::i18n::tr("适合宽度 (0)", "Fit width (0)")).clicked() {
                                actions.push(ChromeAction::SetZoomMode(ZoomMode::FitWidth));
                                ui.close();
                            }
                            if ui.button(crate::i18n::tr("适合整页", "Fit page")).clicked() {
                                actions.push(ChromeAction::SetZoomMode(ZoomMode::FitPage));
                                ui.close();
                            }
                            ui.separator();
                            for pct in [50.0, 75.0, 100.0, 125.0, 150.0, 200.0, 300.0, 400.0, 500.0]
                            {
                                let lbl = if pct >= 300.0 {
                                    crate::trf!("{pct:.0}% (分块超清)", "{pct:.0}% (tiled HD)")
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
                    if small_pill_icon(ui, IconKind::Plus, crate::i18n::tr("放大 (+)", "Zoom in (+)"), false, palette).clicked() {
                        actions.push(ChromeAction::ZoomIn);
                    }

                    // Fit width & Fit page
                    if small_pill_icon(
                        ui,
                        IconKind::FitWidth,
                        crate::i18n::tr("适合宽度 (0)", "Fit width (0)"),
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
                        crate::i18n::tr("适合整页", "Fit page"),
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
                            crate::i18n::tr("当前：连续滚动（点击切换单页）", "Now: continuous scroll (click for single page)"),
                            LayoutMode::Single,
                        ),
                        LayoutMode::Single => (
                            IconKind::SinglePage,
                            crate::i18n::tr("当前：单页模式（点击切换双页）", "Now: single page (click for two-page spread)"),
                            LayoutMode::DualSpread,
                        ),
                        LayoutMode::DualSpread => (
                            IconKind::DualPage,
                            crate::i18n::tr("当前：双页书本对开（点击切换连续）", "Now: two-page spread (click for continuous)"),
                            LayoutMode::Continuous,
                        ),
                    };
                    if small_pill_icon(ui, layout_icon, layout_tip, false, palette).clicked() {
                        actions.push(ChromeAction::SetLayout(next_layout));
                    }

                    if tab.layout == LayoutMode::DualSpread {
                        let cover_lbl = if tab.cover_page { crate::i18n::tr("封面", "Cover") } else { crate::i18n::tr("对开", "Spread") };
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(cover_lbl)
                                        .size(11.0)
                                        .color(palette.accent_warm),
                                )
                                .frame(false),
                            )
                            .on_hover_text(crate::i18n::tr("切换第 1 页是否作为单独封面", "Show page 1 as a separate cover"))
                            .clicked()
                        {
                            actions.push(ChromeAction::ToggleCoverPage);
                        }
                    }

                    // Handwriting (mouse, pen, touch, Apple Pencil)
                    if small_pill_icon(
                        ui,
                        IconKind::Pen,
                        crate::i18n::tr(
                            "手写批注 (P)：鼠标、手写笔或触控书写",
                            "Handwriting (P): write with a mouse, pen or touch",
                        ),
                        tab.ink.active(),
                        palette,
                    )
                    .clicked()
                    {
                        actions.push(ChromeAction::ToggleInk);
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
                            crate::i18n::tr("抓手拖拽模式（点击切换划词选择，按住 Space 也可临时拖拽）", "Hand tool (click for text selection; hold Space to drag temporarily)")
                        } else {
                            crate::i18n::tr("划词高亮模式（点击切换抓手拖拽）", "Text selection (click for hand tool)")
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
                        &crate::trf!(
                            "顺时针旋转 90° (Shift+R · 当前 {}°)", "Rotate 90° clockwise (Shift+R · now {}°)",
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

    actions
}

/// Reading progress: a hairline of light along the bottom edge of the viewport.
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
    let bar_h = 3.0;
    let track = Rect::from_min_max(
        pos2(
            viewport_rect.left() + 18.0,
            viewport_rect.bottom() - bar_h - 5.0,
        ),
        pos2(viewport_rect.right() - 18.0, viewport_rect.bottom() - 5.0),
    );
    painter.rect_filled(track, CornerRadius::same(2), palette.divider);
    let fill = Rect::from_min_max(
        track.min,
        pos2(track.left() + track.width() * ratio, track.max.y),
    );
    painter.rect_filled(fill, CornerRadius::same(2), palette.accent);
    // A soft glow at the head of the line.
    painter.circle_filled(
        pos2(fill.right(), fill.center().y),
        4.0,
        palette.accent.gamma_multiply(0.35),
    );
}

/// Base width of the focus timer card; resizing scales everything in it from here.
const TIMER_BASE_W: f32 = 236.0;

/// Floating focus timer and live reading stats. Drag the card to move it; drag the grip in
/// its lower-right corner to resize it. Returns `(layout_done, open_flight)`.
pub fn show_focus_timer_hud(
    ctx: &egui::Context,
    timer: &mut FocusTimerState,
    tab: &DocumentTab,
    viewport_rect: Rect,
    palette: &YejianPalette,
) -> (bool, bool) {
    if !timer.visible {
        return (false, false);
    }
    let mut open_flight = false;

    let width = timer
        .saved_rect
        .map_or(TIMER_BASE_W, |r| r[2])
        .clamp(200.0, 560.0);
    let k = width / TIMER_BASE_W;
    let default_pos = timer.saved_rect.map_or(
        pos2(
            viewport_rect.left() + 18.0,
            viewport_rect.bottom()
                - if viewport_rect.width() < 1060.0 {
                    82.0
                } else {
                    22.0
                }
                - 248.0 * k,
        ),
        |r| pos2(r[0], r[1]),
    );
    let mut layout_done = false;
    let area = egui::Area::new(egui::Id::unique("yejian_focus_timer_hud"))
        .default_pos(default_pos)
        .default_size(vec2(width + 28.0 * k, 248.0 * k))
        .movable(true)
        .constrain_to(ctx.content_rect())
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            // Labels must not grab the drag, or the card cannot be moved by its text.
            ui.style_mut().interaction.selectable_labels = false;
            floating_glass(
                ui,
                palette,
                22.0 * k,
                Margin::same((14.0 * k) as i8),
                |ui| {
                    ui.set_width(width);
                    ui.spacing_mut().item_spacing = vec2(6.0 * k, 4.0 * k);
                    ui.horizontal(|ui| {
                        let (ir, _) = ui.allocate_exact_size(Vec2::splat(15.0 * k), Sense::hover());
                        paint_icon(ui.painter(), ir, IconKind::Timer, palette.accent_warm);
                        ui.label(
                            RichText::new(if timer.pomodoro_mode {
                                crate::i18n::tr("专注番茄钟", "Pomodoro")
                            } else {
                                crate::i18n::tr("自由阅读计时", "Reading stopwatch")
                            })
                            .size(12.5 * k)
                            .strong()
                            .color(palette.text_primary),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if glass_ui::close_button(ui, crate::i18n::tr("关闭", "Close"), palette)
                                .clicked()
                            {
                                timer.visible = false;
                            }
                        });
                    });

                    ui.add_space(6.0 * k);
                    let secs = timer.display_secs();
                    let mins = secs / 60;
                    let rem = secs % 60;
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("{mins:02}:{rem:02}"))
                                .size(30.0 * k)
                                .monospace()
                                .strong()
                                .color(palette.text_primary),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 8.0 * k;
                            if glass_ui::chip(
                                ui,
                                None,
                                if timer.running {
                                    crate::i18n::tr("暂停", "Pause")
                                } else {
                                    crate::i18n::tr("开始", "Start")
                                },
                                !timer.running,
                                palette,
                                26.0 * k,
                            )
                            .clicked()
                            {
                                timer.running = !timer.running;
                                timer.last_tick = timer.running.then(std::time::Instant::now);
                            }
                            if glass_ui::chip(
                                ui,
                                None,
                                crate::i18n::tr("重置", "Reset"),
                                false,
                                palette,
                                26.0 * k,
                            )
                            .clicked()
                            {
                                timer.accumulated_secs = 0.0;
                                timer.last_tick = timer.running.then(std::time::Instant::now);
                            }
                        });
                    });

                    let (track, _) = ui.allocate_exact_size(vec2(width, 5.0 * k), Sense::hover());
                    let ratio = if timer.pomodoro_mode {
                        timer.accumulated_secs / timer.pomodoro_target_secs.max(1) as f64
                    } else {
                        (timer.accumulated_secs % 60.0) / 60.0
                    };
                    ui.painter().rect_filled(track, 3.0, palette.track);
                    let head = pos2(
                        track.left() + track.width() * ratio.clamp(0.0, 1.0) as f32,
                        track.center().y,
                    );
                    if head.x > track.left() {
                        ui.painter().rect_filled(
                            Rect::from_min_max(track.min, pos2(head.x, track.bottom())),
                            3.0,
                            palette.accent,
                        );
                    }
                    ui.painter().circle_filled(head, 3.0 * k, palette.accent);
                    ui.add_space(6.0 * k);
                    let modes = [
                        (crate::i18n::tr("25 分钟", "25 min"), true, 25 * 60),
                        (crate::i18n::tr("45 分钟", "45 min"), true, 45 * 60),
                        (crate::i18n::tr("正计时", "Stopwatch"), false, 0),
                    ];
                    let current = modes
                        .iter()
                        .position(|(_, mode, target)| {
                            timer.pomodoro_mode == *mode
                                && (!*mode || timer.pomodoro_target_secs == *target)
                        })
                        .unwrap_or(0);
                    let segs: Vec<glass_ui::Seg<'_>> = modes
                        .iter()
                        .map(|(l, _, _)| glass_ui::Seg::text(l))
                        .collect();
                    if let Some(i) = glass_ui::segmented(
                        ui,
                        "yejian_timer_modes",
                        &segs,
                        current,
                        palette,
                        28.0 * k,
                        true,
                    ) {
                        let (_, mode, target) = modes[i];
                        timer.pomodoro_mode = mode;
                        if mode {
                            timer.pomodoro_target_secs = target;
                        }
                        timer.accumulated_secs = 0.0;
                        timer.last_tick = timer.running.then(std::time::Instant::now);
                    }

                    ui.add_space(3.0 * k);
                    glass_ui::hdivider(ui, palette);
                    ui.add_space(6.0 * k);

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
                        crate::trf!("预计余 {eta_mins} 分钟", "About {eta_mins} min left")
                    } else if remaining_pages == 0 {
                        crate::i18n::tr("已读至末页", "Reached the last page").to_string()
                    } else {
                        crate::i18n::tr("正在估算节奏", "Estimating your pace").to_string()
                    };

                    ui.label(
                        RichText::new(crate::trf!(
                            "本次已读 {} 页 · 用时 {}m{}s",
                            "Pages read  {}  ·  {}m{}s",
                            pages_visited,
                            elapsed / 60,
                            elapsed % 60
                        ))
                        .size(11.0 * k)
                        .color(palette.text_secondary),
                    );
                    ui.label(
                        RichText::new(crate::trf!(
                            "进度 {:.0}% · {eta_str}",
                            "{:.0}% read · {eta_str}",
                            (tab.current_page as f32 / tab.page_count().max(1) as f32) * 100.0
                        ))
                        .size(11.0 * k)
                        .color(palette.text_muted),
                    );
                    if timer.completed_cycles > 0 {
                        ui.label(
                            RichText::new(crate::trf!(
                                "已完成 {} 轮专注",
                                "{} sessions complete",
                                timer.completed_cycles
                            ))
                            .size(11.5 * k)
                            .color(palette.accent),
                        );
                    }
                    ui.add_space(6.0 * k);
                    if glass_ui::chip(
                        ui,
                        Some(IconKind::Airplane),
                        crate::i18n::tr("专注飞行模式 (G)", "Focus Flight (G)"),
                        false,
                        palette,
                        24.0 * k,
                    )
                    .clicked()
                    {
                        open_flight = true;
                    }

                    // Resize grip in the lower-right corner.
                    let card = ui.min_rect().expand(14.0 * k);
                    let grip = Rect::from_min_size(
                        card.right_bottom() - vec2(22.0, 22.0),
                        vec2(20.0, 20.0),
                    );
                    let resp = ui.interact(grip, ui.scope_id().with("timer_resize"), Sense::drag());
                    let col = if resp.hovered() || resp.dragged() {
                        palette.text_secondary
                    } else {
                        palette.text_muted.gamma_multiply(0.6)
                    };
                    for d in [5.0, 9.0, 13.0] {
                        ui.painter().line_segment(
                            [
                                grip.right_bottom() - vec2(d, 3.0),
                                grip.right_bottom() - vec2(3.0, d),
                            ],
                            egui::Stroke::new(1.2, col),
                        );
                    }
                    if resp.hovered() || resp.dragged() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeNwSe);
                    }
                    if resp.dragged() {
                        let dx = resp.drag_delta().x;
                        let w = (width + dx).clamp(200.0, 560.0);
                        let r = timer.saved_rect.get_or_insert([
                            default_pos.x,
                            default_pos.y,
                            width,
                            0.0,
                        ]);
                        r[2] = w;
                    }
                    if resp.drag_stopped() {
                        layout_done = true;
                    }
                },
            );
        });
    let rect = area.response.rect;
    if area.response.drag_stopped() {
        layout_done = true;
    }
    let w = timer.saved_rect.map_or(width, |r| r[2]);
    timer.saved_rect = Some([rect.left(), rect.top(), w, rect.height()]);
    (layout_done, open_flight)
}

fn small_pill_icon(
    ui: &mut Ui,
    icon: IconKind,
    tooltip: &str,
    active: bool,
    palette: &YejianPalette,
) -> egui::Response {
    glass_ui::icon_button(ui, icon, tooltip, active, palette, 30.0)
}

fn pill_divider(ui: &mut Ui, palette: &YejianPalette) {
    ui.add_space(3.0);
    glass_ui::vdivider(ui, palette, 16.0);
    ui.add_space(3.0);
}

/// Floating ink toolbar above the bottom pill while handwriting is on.
pub fn show_ink_toolbar(
    ctx: &egui::Context,
    tab: &mut DocumentTab,
    viewport_rect: Rect,
    palette: &YejianPalette,
) -> Vec<ChromeAction> {
    if !tab.ink.active() {
        return Vec::new();
    }
    let screen = ctx.content_rect();
    let mut events = Vec::new();
    egui::Area::new(egui::Id::unique("yejian_ink_toolbar"))
        .order(egui::Order::Foreground)
        .anchor(
            Align2::CENTER_BOTTOM,
            vec2(
                viewport_rect.center().x - screen.center().x,
                viewport_rect.bottom() - screen.bottom() - 74.0,
            ),
        )
        .show(ctx, |ui| {
            floating_glass(ui, palette, 20.0, Margin::symmetric(10, 5), |ui| {
                let page = tab.current_page;
                let can_undo = tab.ink_history.can_undo_page(page);
                let can_redo = tab.ink_history.can_redo_page(page);
                let page_stroke_count = tab
                    .annotations
                    .ink
                    .iter()
                    .filter(|s| s.page == page)
                    .count();
                events = crate::ink::toolbar(
                    ui,
                    &mut tab.ink,
                    palette,
                    can_undo,
                    can_redo,
                    page_stroke_count,
                );
            });
        });
    if events.is_empty() {
        Vec::new()
    } else {
        vec![ChromeAction::Ink(events)]
    }
}
