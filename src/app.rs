use crate::config::{AppConfig, MAX_OPACITY, MIN_OPACITY};
use crate::fetcher::{FetcherCommand, FetcherWorker, demo_snapshot};
use crate::model::{
    DataSource, FetchErrorKind, FetchOutcome, ModelGroup, QuotaBucket, UsageSnapshot,
    format_elapsed_tr, format_number,
};
use crate::snap::{self, DockEdge};
use crate::theme::{
    self, ACCENT_BLUE, ACCENT_VIOLET, BG_CARD, BG_ELEVATED, BORDER_STRONG, BORDER_SUBTLE,
    STATUS_AMBER, STATUS_CORAL, STATUS_EMERALD, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
};
use crate::tray::{TrayCommand, TrayManager};
use chrono::Utc;
use eframe::egui::{
    self, Align, Color32, CornerRadius, Id, Layout, Margin, Pos2, Rect, ResizeDirection, RichText,
    ScrollArea, Sense, Stroke, StrokeKind, Vec2, ViewportCommand, WindowLevel,
};
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveView {
    Quota,
    Settings,
    Diagnostics,
}

pub struct UsageWidgetApp {
    config: AppConfig,
    active_view: ActiveView,
    mock_file: Option<PathBuf>,
    force_demo_cli: bool,
    agy_path_draft: String,

    is_visible: bool,
    should_quit: bool,
    is_fetching: bool,
    config_dirty: bool,
    last_geometry_check: Instant,
    last_config_save: Instant,
    needs_initial_snap: bool,
    last_observed_outer_rect: Option<Rect>,
    move_settled_at: Option<Instant>,
    pending_edge_snap: bool,
    ignore_snap_until: Instant,

    last_outcome: Option<FetchOutcome>,
    live_snapshot: Option<UsageSnapshot>,
    demo_cache: UsageSnapshot,

    fetcher: FetcherWorker,
    fetch_rx: Receiver<FetchOutcome>,
    tray: Option<TrayManager>,
    tray_rx: Receiver<TrayCommand>,
}

impl UsageWidgetApp {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        config: AppConfig,
        mock_file: Option<PathBuf>,
        force_demo_cli: bool,
        start_hidden: bool,
        fetcher: FetcherWorker,
        fetch_rx: Receiver<FetchOutcome>,
        tray: Option<TrayManager>,
        tray_rx: Receiver<TrayCommand>,
    ) -> Self {
        let agy_path_draft = config.agy_path.clone().unwrap_or_default();
        let needs_initial_snap = config.dock_edge != DockEdge::None;
        let now = Utc::now();
        Self {
            config,
            active_view: ActiveView::Quota,
            mock_file,
            force_demo_cli,
            agy_path_draft,
            is_visible: !start_hidden,
            should_quit: false,
            is_fetching: true,
            config_dirty: false,
            last_geometry_check: Instant::now(),
            last_config_save: Instant::now(),
            needs_initial_snap,
            last_observed_outer_rect: None,
            move_settled_at: None,
            pending_edge_snap: false,
            ignore_snap_until: Instant::now(),
            last_outcome: None,
            live_snapshot: None,
            demo_cache: demo_snapshot(now),
            fetcher,
            fetch_rx,
            tray,
            tray_rx,
        }
    }

    fn effective_demo_mode(&self) -> bool {
        self.force_demo_cli || self.config.demo_mode
    }

    fn display_snapshot(&self) -> Option<&UsageSnapshot> {
        if let Some(ref live) = self.live_snapshot {
            return Some(live);
        }
        if self.effective_demo_mode() {
            return Some(&self.demo_cache);
        }
        if self.config.auto_demo_on_cli_error
            && self.last_outcome.as_ref().is_some_and(|o| o.error.is_some())
        {
            return Some(&self.demo_cache);
        }
        None
    }

    fn is_showing_fallback_demo(&self) -> bool {
        self.live_snapshot.is_none()
            && !self.effective_demo_mode()
            && self.config.auto_demo_on_cli_error
            && self.last_outcome.as_ref().is_some_and(|o| o.error.is_some())
    }

    fn set_visible(&mut self, ctx: &egui::Context, visible: bool) {
        self.is_visible = visible;
        ctx.send_viewport_cmd(ViewportCommand::Visible(visible));
        if visible {
            ctx.send_viewport_cmd(ViewportCommand::Focus);
            ctx.request_repaint();
        }
    }

    fn set_always_on_top(&mut self, ctx: &egui::Context, enabled: bool) {
        self.config.always_on_top = enabled;
        self.config_dirty = true;
        let level = if enabled {
            WindowLevel::AlwaysOnTop
        } else {
            WindowLevel::Normal
        };
        ctx.send_viewport_cmd(ViewportCommand::WindowLevel(level));
        if let Some(ref tray) = self.tray {
            tray.sync_menu_checks(self.config.always_on_top, self.effective_demo_mode());
        }
    }

    fn set_demo_mode(&mut self, enabled: bool) {
        self.force_demo_cli = false;
        self.config.demo_mode = enabled;
        self.config_dirty = true;
        if enabled {
            self.live_snapshot = None;
            self.demo_cache = demo_snapshot(Utc::now());
        }
        self.push_worker_settings();
        self.is_fetching = true;
        if let Some(ref tray) = self.tray {
            tray.sync_menu_checks(self.config.always_on_top, self.effective_demo_mode());
        }
    }

    fn push_worker_settings(&self) {
        self.fetcher.send(FetcherCommand::UpdateSettings {
            demo_mode: self.effective_demo_mode(),
            refresh_interval_secs: self.config.refresh_interval_secs,
            agy_path: self.config.agy_path.clone(),
            mock_file: self.mock_file.clone(),
        });
    }

    fn trigger_refresh(&mut self) {
        self.is_fetching = true;
        self.fetcher.send(FetcherCommand::RefreshNow);
    }

    fn update_tray(&mut self) {
        let is_demo = self.effective_demo_mode() || self.is_showing_fallback_demo();
        let has_error = self
            .last_outcome
            .as_ref()
            .is_some_and(|o| o.error.is_some());
        let snap_ref = self.live_snapshot.as_ref().or(if is_demo {
            Some(&self.demo_cache)
        } else {
            None
        });
        if let Some(ref mut tray) = self.tray {
            tray.update_status(snap_ref, is_demo, has_error);
        }
    }

    fn track_window_geometry(&mut self, ctx: &egui::Context) {
        if self.last_geometry_check.elapsed() < Duration::from_secs(1) {
            return;
        }
        self.last_geometry_check = Instant::now();

        let (pos, size) = ctx.input(|i| {
            let vp = i.viewport();
            let pos = vp.outer_rect.map(|r| [r.min.x, r.min.y]);
            let size = vp.inner_rect.map(|r| [r.width(), r.height()]);
            (pos, size)
        });

        if let Some(p) = pos
            && p[0].is_finite()
            && p[1].is_finite()
            && self.config.window_pos != Some(p)
        {
            self.config.window_pos = Some(p);
            self.config_dirty = true;
        }
        // Only persist expanded card dimensions; never overwrite with slim rail dimensions.
        if !self.is_rail_mode()
            && let Some(s) = size
            && s[0] >= 260.0
            && s[1] >= 160.0
            && self.config.window_size != Some(s)
        {
            self.config.window_size = Some(s);
            self.config_dirty = true;
        }

        if self.config_dirty && self.last_config_save.elapsed() >= Duration::from_secs(2) {
            self.config.save();
            self.config_dirty = false;
            self.last_config_save = Instant::now();
        }
    }

    fn is_rail_mode(&self) -> bool {
        self.config.dock_edge != DockEdge::None && self.config.rail_collapsed
    }

    fn rail_bucket_count(&self) -> usize {
        self.display_snapshot()
            .map(|s| s.rail_items().len())
            .unwrap_or(1)
            .max(1)
    }

    fn expanded_target_size(&self) -> Vec2 {
        self.config
            .window_size
            .map(|s| {
                Vec2::new(
                    s[0].max(snap::EXPANDED_MIN_SIZE.x),
                    s[1].max(snap::EXPANDED_MIN_SIZE.y),
                )
            })
            .unwrap_or_else(|| {
                if self.config.compact_mode {
                    Vec2::new(320.0, 210.0)
                } else {
                    Vec2::new(340.0, 390.0)
                }
            })
    }

    fn apply_dock_layout(&mut self, ctx: &egui::Context, edge: DockEdge, collapsed: bool) {
        let was_rail = self.is_rail_mode();
        let in_rail = edge != DockEdge::None && collapsed;

        self.config.dock_edge = edge;
        self.config.rail_collapsed = in_rail;
        self.config_dirty = true;
        self.pending_edge_snap = false;

        let (outer_rect, monitor_size) =
            ctx.input(|i| (i.viewport().outer_rect, i.viewport().monitor_size));
        let Some(current_rect) = outer_rect else {
            self.needs_initial_snap = true;
            return;
        };
        let work_area =
            snap::work_area_for_window(outer_rect, monitor_size, ctx.pixels_per_point());

        let target_size = if in_rail {
            snap::compute_rail_size(self.rail_bucket_count(), work_area.map(|w| w.height()))
        } else {
            self.expanded_target_size()
        };

        // Critical viewport command ordering prevents Windows MinInnerSize clamping
        // and stale-width right-edge gaps.
        ctx.send_viewport_cmd(ViewportCommand::MinInnerSize(if in_rail {
            snap::RAIL_MIN_SIZE
        } else {
            snap::EXPANDED_MIN_SIZE
        }));
        ctx.send_viewport_cmd(ViewportCommand::Resizable(!in_rail));
        if (target_size.x - current_rect.width()).abs() > 1.0
            || (target_size.y - current_rect.height()).abs() > 1.0
            || was_rail != in_rail
        {
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(target_size));
        }

        let target_pos = if edge != DockEdge::None {
            work_area.and_then(|wa| {
                snap::compute_docked_position_for_size(
                    edge,
                    target_size,
                    current_rect,
                    wa,
                    self.config.snap_margin,
                )
            })
        } else if was_rail {
            // Keep undocked card fully inside work_area.
            work_area.map(|wa| {
                let min_x = wa.left() + 8.0;
                let max_x = (wa.right() - target_size.x - 8.0).max(min_x);
                let min_y = wa.top() + 8.0;
                let max_y = (wa.bottom() - target_size.y - 8.0).max(min_y);
                Pos2::new(
                    (current_rect.center().x - target_size.x * 0.5).clamp(min_x, max_x),
                    (current_rect.center().y - target_size.y * 0.5).clamp(min_y, max_y),
                )
            })
        } else {
            None
        };

        if let Some(pos) = target_pos {
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(pos));
            self.config.window_pos = Some([pos.x, pos.y]);
            self.last_observed_outer_rect = Some(Rect::from_min_size(pos, target_size));
        } else {
            self.last_observed_outer_rect = Some(Rect::from_min_size(current_rect.min, target_size));
        }

        self.ignore_snap_until = Instant::now() + Duration::from_millis(450);
    }

    fn snap_to_edge(&mut self, ctx: &egui::Context, edge: DockEdge) {
        if edge == DockEdge::None {
            self.apply_dock_layout(ctx, DockEdge::None, false);
            return;
        }
        // Clicking the active edge button while docked & expanded collapses to the slim rail.
        let collapsed = if self.config.dock_edge == edge && !self.config.rail_collapsed {
            true
        } else {
            self.config.auto_rail_on_dock
        };
        self.apply_dock_layout(ctx, edge, collapsed);
    }

    fn handle_edge_snapping(&mut self, ctx: &egui::Context) {
        // Keyboard shortcuts: Alt+Left / Alt+Right dock; Esc collapses expanded docked card.
        let (alt_left, alt_right, esc_pressed, outer_rect, monitor_size, pointer_down) =
            ctx.input(|i| {
                let left = i.modifiers.alt && i.key_pressed(egui::Key::ArrowLeft);
                let right = i.modifiers.alt && i.key_pressed(egui::Key::ArrowRight);
                let esc = i.key_pressed(egui::Key::Escape);
                let vp = i.viewport();
                (
                    left,
                    right,
                    esc,
                    vp.outer_rect,
                    vp.monitor_size,
                    i.pointer.primary_down(),
                )
            });

        if alt_left {
            self.snap_to_edge(ctx, DockEdge::Left);
            return;
        }
        if alt_right {
            self.snap_to_edge(ctx, DockEdge::Right);
            return;
        }
        if esc_pressed && self.config.dock_edge != DockEdge::None && !self.config.rail_collapsed {
            self.apply_dock_layout(ctx, self.config.dock_edge, true);
            return;
        }

        let Some(rect) = outer_rect else {
            return;
        };

        if self.needs_initial_snap {
            self.needs_initial_snap = false;
            if self.config.dock_edge != DockEdge::None {
                self.apply_dock_layout(ctx, self.config.dock_edge, self.config.rail_collapsed);
            }
            return;
        }

        if Instant::now() < self.ignore_snap_until {
            return;
        }

        let prev = self.last_observed_outer_rect;
        if let Some(prev_rect) = prev {
            let moved = (rect.min.x - prev_rect.min.x).abs() > 1.5
                || (rect.min.y - prev_rect.min.y).abs() > 1.5;
            let resized = (rect.width() - prev_rect.width()).abs() > 1.5
                || (rect.height() - prev_rect.height()).abs() > 1.5;

            if moved {
                self.last_observed_outer_rect = Some(rect);
                self.pending_edge_snap = true;
                self.move_settled_at = Some(Instant::now());
                ctx.request_repaint_after(Duration::from_millis(120));
            } else if resized
                && self.config.dock_edge != DockEdge::None
                && !self.is_rail_mode()
                && !pointer_down
            {
                self.last_observed_outer_rect = Some(rect);
                self.apply_dock_layout(ctx, self.config.dock_edge, false);
                return;
            }
        } else {
            self.last_observed_outer_rect = Some(rect);
        }

        if self.pending_edge_snap
            && !pointer_down
            && self
                .move_settled_at
                .is_some_and(|t| t.elapsed() >= Duration::from_millis(140))
        {
            self.pending_edge_snap = false;
            if let Some(work_area) =
                snap::work_area_for_window(outer_rect, monitor_size, ctx.pixels_per_point())
            {
                if self.is_rail_mode() {
                    let detected =
                        snap::detect_magnetic_edge(rect, work_area, snap::UNDOCK_THRESHOLD_PT);
                    if detected != DockEdge::None {
                        self.apply_dock_layout(ctx, detected, true);
                    } else {
                        // Dragged slim rail inward past threshold -> pop back into full floating card.
                        self.apply_dock_layout(ctx, DockEdge::None, false);
                    }
                } else if self.config.edge_snap_enabled {
                    let detected =
                        snap::detect_magnetic_edge(rect, work_area, snap::SNAP_THRESHOLD_PT);
                    if detected != DockEdge::None {
                        self.apply_dock_layout(ctx, detected, self.config.auto_rail_on_dock);
                    } else if self.config.dock_edge != DockEdge::None {
                        self.config.dock_edge = DockEdge::None;
                        self.config_dirty = true;
                    }
                }
            }
        }
    }

    fn draw_edge_rail(&mut self, ui: &mut egui::Ui, outer_rect: Rect) {
        let ctx = ui.ctx().clone();
        let edge = self.config.dock_edge;
        let now = Utc::now();
        let is_demo = self.effective_demo_mode() || self.is_showing_fallback_demo();
        let (_, _, dot_color) = self.status_badge();
        let last_updated = self
            .last_outcome
            .as_ref()
            .map(|o| format_elapsed_tr(o.checked_at, now))
            .unwrap_or_else(|| "hazırlanıyor".to_string());

        let mut expand_requested = false;
        let list_max_h = (outer_rect.height() - snap::RAIL_CHROME_HEIGHT_PT).max(snap::RAIL_ITEM_HEIGHT_PT);

        ui.vertical_centered(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;

            // Top padding (8 pt) + 3-dot drag handle (12 pt) + gap (4 pt) = 24 pt.
            ui.add_space(8.0);
            let (grip_rect, grip_resp) =
                ui.allocate_exact_size(Vec2::new(36.0, 12.0), Sense::drag());
            let grip_color = if grip_resp.hovered() {
                TEXT_SECONDARY
            } else {
                TEXT_MUTED
            };
            for dx in [-6.0_f32, 0.0, 6.0] {
                ui.painter().circle_filled(
                    Pos2::new(grip_rect.center().x + dx, grip_rect.center().y),
                    1.5,
                    grip_color,
                );
            }
            if grip_resp.drag_started_by(egui::PointerButton::Primary) {
                ctx.send_viewport_cmd(ViewportCommand::StartDrag);
            }
            grip_resp.on_hover_text("Taşımak için sürükle\n(Ortaya sürükle: serbest pencere)");
            ui.add_space(4.0);

            // Middle ring list wrapped in hidden-scrollbar ScrollArea so bottom controls never clip.
            ScrollArea::vertical()
                .max_height(list_max_h)
                .auto_shrink([false, true])
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                .show(ui, |ui| {
                    ui.vertical_centered(|ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;

                        if let Some(snap) = self.display_snapshot() {
                            let items = snap.rail_items();
                            if items.is_empty() {
                                let resp =
                                    theme::draw_quota_ring(ui, None, 34.0, false, is_demo, Some("—"));
                                if resp.drag_started_by(egui::PointerButton::Primary) {
                                    ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                                } else if resp.clicked() {
                                    expand_requested = true;
                                }
                                resp.on_hover_text("Detayları görmek için tıkla");
                                ui.add_space(22.0);
                            } else {
                                for (code, group_name, bucket) in items {
                                    let ring_resp = theme::draw_quota_ring(
                                        ui,
                                        bucket.fraction(),
                                        34.0,
                                        bucket.disabled,
                                        is_demo,
                                        None,
                                    );
                                    if ring_resp.drag_started_by(egui::PointerButton::Primary) {
                                        ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                                    } else if ring_resp.clicked() {
                                        expand_requested = true;
                                    }

                                    let demo_suffix = if is_demo { " [DEMO]" } else { "" };
                                    let tip = format!(
                                        "{group_name} — {}{demo_suffix}\nKalan: {}\nSıfırlanma: {}\n(Detay için tıkla, taşımak için sürükle)",
                                        bucket.label,
                                        bucket.format_remaining_value(),
                                        bucket.format_countdown_tr(now),
                                    );
                                    ring_resp.on_hover_text(tip);

                                    // Exact 2 + 14 + 6 = 22 pt below the 34 pt ring (56 pt total/item).
                                    ui.add_space(2.0);
                                    let (lbl_rect, lbl_resp) = ui.allocate_exact_size(
                                        Vec2::new(46.0, 14.0),
                                        Sense::click_and_drag(),
                                    );
                                    if lbl_resp.drag_started_by(egui::PointerButton::Primary) {
                                        ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                                    } else if lbl_resp.clicked() {
                                        expand_requested = true;
                                    }
                                    let lbl_color = if bucket.disabled {
                                        TEXT_MUTED
                                    } else {
                                        TEXT_SECONDARY
                                    };
                                    ui.painter().text(
                                        lbl_rect.center(),
                                        egui::Align2::CENTER_CENTER,
                                        &code,
                                        egui::FontId::monospace(10.5),
                                        lbl_color,
                                    );
                                    ui.add_space(6.0);
                                }
                            }
                        } else {
                            let has_err = self
                                .last_outcome
                                .as_ref()
                                .is_some_and(|o| o.error.is_some());
                            let lbl = if has_err { "!" } else { "…" };
                            let resp =
                                theme::draw_quota_ring(ui, None, 34.0, false, false, Some(lbl));
                            if resp.drag_started_by(egui::PointerButton::Primary) {
                                ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                            } else if resp.clicked() {
                                expand_requested = true;
                            }
                            let tip = if let Some(err) =
                                self.last_outcome.as_ref().and_then(|o| o.error.as_ref())
                            {
                                format!("{}\n(Detay için tıkla)", err.short_title())
                            } else {
                                "Kota bilgisi yükleniyor...".to_string()
                            };
                            resp.on_hover_text(tip);
                            ui.add_space(22.0);
                        }
                    });
                });

            // Bottom micro-bar (18 pt exact) + bottom padding (10 pt) = 28 pt.
            let chevron = if edge == DockEdge::Left { "›" } else { "‹" };
            let bar_w = outer_rect.width();
            let (bar_rect, _) = ui.allocate_exact_size(Vec2::new(bar_w, 18.0), Sense::hover());
            let mut bar_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(bar_rect)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            bar_ui.spacing_mut().item_spacing.x = 4.0;
            let content_w = 6.0 + 4.0 + 18.0;
            bar_ui.add_space(((bar_w - content_w) * 0.5).max(0.0));

            let (d_rect, d_resp) = bar_ui.allocate_exact_size(Vec2::new(6.0, 18.0), Sense::hover());
            bar_ui.painter().circle_filled(d_rect.center(), 3.0, dot_color);
            d_resp.on_hover_text(format!("Son güncelleme: {last_updated}"));

            let exp_btn = bar_ui
                .add(
                    egui::Button::new(RichText::new(chevron).size(13.0).color(TEXT_SECONDARY))
                        .min_size(Vec2::new(18.0, 16.0))
                        .corner_radius(CornerRadius::same(4))
                        .fill(Color32::TRANSPARENT)
                        .stroke(Stroke::NONE),
                )
                .on_hover_text("Genişlet");
            if exp_btn.clicked() {
                expand_requested = true;
            }

            ui.add_space(10.0);
        });

        if expand_requested {
            self.apply_dock_layout(&ctx, edge, false);
        }
    }

    fn draw_header(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let header_h = 34.0;
        let (rect, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), header_h), Sense::hover());

        // Drag area spans the whole header behind buttons.
        let drag_resp = ui.interact(rect, Id::unique("header_drag"), Sense::drag());
        if drag_resp.drag_started_by(egui::PointerButton::Primary) {
            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
        }

        let (badge_text, badge_color, dot_color) = self.status_badge();

        // Bottom hairline divider under header.
        let divider_y = rect.bottom();
        ui.painter().line_segment(
            [
                Pos2::new(rect.left(), divider_y),
                Pos2::new(rect.right(), divider_y),
            ],
            Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 16)),
        );

        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect.shrink2(Vec2::new(10.0, 0.0)))
                .layout(Layout::left_to_right(Align::Center)),
        );

        // Status dot.
        let (dot_rect, _) = child.allocate_exact_size(Vec2::new(10.0, 10.0), Sense::hover());
        child
            .painter()
            .circle_filled(dot_rect.center(), 4.0, dot_color);
        child.painter().circle_filled(
            dot_rect.center(),
            6.5,
            Color32::from_rgba_unmultiplied(dot_color.r(), dot_color.g(), dot_color.b(), 40),
        );

        child.label(
            RichText::new("Antigravity Kota")
                .size(12.5)
                .strong()
                .color(TEXT_PRIMARY),
        );
        theme::draw_badge(&mut child, badge_text, badge_color);

        // Right-aligned window controls.
        child.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;

            if icon_button(ui, "×", false, "Tepsiye gizle (kapat)") {
                self.set_visible(&ctx, false);
            }
            if icon_button(ui, "—", false, "Sistem tepsisine küçült") {
                self.set_visible(&ctx, false);
            }
            let gear_active = self.active_view == ActiveView::Settings;
            if icon_button(ui, "⚙", gear_active, "Ayarlar") {
                self.active_view = if gear_active {
                    ActiveView::Quota
                } else {
                    ActiveView::Settings
                };
            }
            if icon_button(
                ui,
                "📌",
                self.config.always_on_top,
                if self.config.always_on_top {
                    "Her zaman üstte: Açık"
                } else {
                    "Her zaman üstte: Kapalı"
                },
            ) {
                self.set_always_on_top(&ctx, !self.config.always_on_top);
            }
            if dock_edge_button(
                ui,
                DockEdge::Right,
                self.config.dock_edge == DockEdge::Right,
                if self.config.dock_edge == DockEdge::Right && !self.config.rail_collapsed {
                    "İnce kenar şeridine küçült (Esc)"
                } else {
                    "Sağa yapıştır (Alt+Sağ)"
                },
            ) {
                self.snap_to_edge(&ctx, DockEdge::Right);
            }
            if dock_edge_button(
                ui,
                DockEdge::Left,
                self.config.dock_edge == DockEdge::Left,
                if self.config.dock_edge == DockEdge::Left && !self.config.rail_collapsed {
                    "İnce kenar şeridine küçült (Esc)"
                } else {
                    "Sola yapıştır (Alt+Sol)"
                },
            ) {
                self.snap_to_edge(&ctx, DockEdge::Left);
            }
            if icon_button(
                ui,
                "◫",
                self.config.compact_mode,
                if self.config.compact_mode {
                    "Geniş görünüme geç"
                } else {
                    "Kompakt görünüme geç"
                },
            ) {
                self.config.compact_mode = !self.config.compact_mode;
                self.config_dirty = true;
            }
            let refresh_label = if self.is_fetching { "…" } else { "↻" };
            let refresh_resp = ui.add_enabled(
                !self.is_fetching,
                egui::Button::new(RichText::new(refresh_label).size(12.0))
                    .min_size(Vec2::new(20.0, 20.0))
                    .corner_radius(CornerRadius::same(5))
                    .fill(Color32::TRANSPARENT)
                    .stroke(Stroke::NONE),
            );
            if refresh_resp.on_hover_text("Şimdi yenile").clicked() {
                self.trigger_refresh();
            }
        });
    }

    fn status_badge(&self) -> (&'static str, Color32, Color32) {
        if let Some(ref live) = self.live_snapshot {
            let dot = live
                .lowest_fraction()
                .map(theme::quota_color)
                .unwrap_or(STATUS_EMERALD);
            return match live.source {
                DataSource::LiveCli => ("CANLI", STATUS_EMERALD, dot),
                DataSource::MockFile(_) => ("DOSYA", ACCENT_VIOLET, dot),
                DataSource::Demo => ("DEMO", ACCENT_BLUE, ACCENT_BLUE),
            };
        }
        if self.effective_demo_mode() {
            return ("DEMO", ACCENT_BLUE, ACCENT_BLUE);
        }
        if self
            .last_outcome
            .as_ref()
            .is_some_and(|o| o.error.is_some())
        {
            return ("HATA", STATUS_CORAL, STATUS_CORAL);
        }
        ("YÜKLENİYOR", ACCENT_BLUE, ACCENT_BLUE)
    }

    fn draw_banner(&mut self, ui: &mut egui::Ui) {
        if self.effective_demo_mode() {
            let fill = Color32::from_rgba_unmultiplied(96, 165, 250, 24);
            let border = Color32::from_rgba_unmultiplied(96, 165, 250, 75);
            egui::Frame::NONE
                .fill(fill)
                .stroke(Stroke::new(1.0, border))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Demo verisi gösteriliyor")
                                .size(11.0)
                                .color(ACCENT_BLUE),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Canlıya Geç").size(10.5).color(TEXT_PRIMARY),
                                    )
                                    .corner_radius(CornerRadius::same(5)),
                                )
                                .clicked()
                            {
                                self.set_demo_mode(false);
                            }
                        });
                    });
                });
            ui.add_space(6.0);
            return;
        }

        let Some(error) = self.last_outcome.as_ref().and_then(|o| o.error.clone()) else {
            return;
        };

        let (accent, message) = match &error {
            FetchErrorKind::AgyNotFound => (STATUS_CORAL, error.user_message()),
            FetchErrorKind::ApiKeyUnsupported { .. } => (ACCENT_BLUE, error.user_message()),
            FetchErrorKind::CliOutdated { .. }
            | FetchErrorKind::NotAuthenticated { .. }
            | FetchErrorKind::CommandFailed { .. }
            | FetchErrorKind::ParseFailed { .. } => (STATUS_AMBER, error.user_message()),
        };

        let fill = Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 22);
        let border = Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 80);

        egui::Frame::NONE
            .fill(fill)
            .stroke(Stroke::new(1.0, border))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::symmetric(10, 7))
            .show(ui, |ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(error.short_title())
                                .size(11.0)
                                .strong()
                                .color(accent),
                        );
                        if self.is_showing_fallback_demo() {
                            theme::draw_badge(ui, "DEMO ÖNİZLEME", ACCENT_BLUE);
                        }
                    });
                    ui.label(RichText::new(message).size(10.5).color(TEXT_SECONDARY));
                    ui.horizontal(|ui| {
                        if ui
                            .add(
                                egui::Button::new(RichText::new("Tekrar Dene").size(10.5))
                                    .corner_radius(CornerRadius::same(5)),
                            )
                            .clicked()
                        {
                            self.trigger_refresh();
                        }
                        if ui
                            .add(
                                egui::Button::new(RichText::new("Tanı / JSON").size(10.5))
                                    .corner_radius(CornerRadius::same(5)),
                            )
                            .clicked()
                        {
                            self.active_view = ActiveView::Diagnostics;
                        }
                    });
                });
            });
        ui.add_space(6.0);
    }

    fn draw_quota_view(&self, ui: &mut egui::Ui) {
        let now = Utc::now();
        let Some(snap) = self.display_snapshot() else {
            ui.centered_and_justified(|ui| {
                if self.is_fetching {
                    ui.label(
                        RichText::new("Antigravity kota bilgisi alınıyor...")
                            .size(12.0)
                            .color(TEXT_SECONDARY),
                    );
                } else {
                    ui.label(
                        RichText::new("Gösterilecek kota verisi yok.")
                            .size(12.0)
                            .color(TEXT_MUTED),
                    );
                }
            });
            return;
        };

        // Plan & credits header strip.
        if !self.config.compact_mode
            && (snap.plan_tier.is_some() || snap.credits.is_some() || snap.email.is_some())
        {
            egui::Frame::NONE
                .fill(BG_CARD)
                .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if let Some(ref plan) = snap.plan_tier {
                            ui.label(RichText::new(plan).size(11.0).strong().color(TEXT_PRIMARY));
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if let Some(ref cred) = snap.credits
                                && let Some(avail) = cred.available
                            {
                                let txt = format!("Kredi: {}", format_number(avail));
                                let col = if cred.overages_enabled == Some(true) {
                                    STATUS_EMERALD
                                } else {
                                    TEXT_SECONDARY
                                };
                                theme::draw_badge(ui, &txt, col);
                            }
                        });
                    });
                    if let Some(ref email) = snap.email {
                        ui.label(RichText::new(email).size(10.0).color(TEXT_MUTED));
                    }
                });
            ui.add_space(6.0);
        }

        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = if self.config.compact_mode { 5.0 } else { 8.0 };
            for group in &snap.groups {
                if self.config.compact_mode {
                    draw_group_compact(ui, group, now);
                } else {
                    draw_group_expanded(ui, group, now);
                }
            }
        });
    }

    fn draw_settings_view(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;

            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Ayarlar")
                        .size(13.0)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button(RichText::new("← Geri").size(11.0)).clicked() {
                        self.active_view = ActiveView::Quota;
                    }
                });
            });

            egui::Frame::NONE
                .fill(BG_CARD)
                .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 8.0;

                    // Refresh interval selector.
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Yenileme aralığı:").size(11.5).color(TEXT_SECONDARY));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            for (secs, label) in
                                [(300, "5 dk"), (120, "2 dk"), (60, "60 sn"), (30, "30 sn")]
                            {
                                let selected = self.config.refresh_interval_secs == secs;
                                if ui.selectable_label(selected, RichText::new(label).size(11.0)).clicked() {
                                    self.config.refresh_interval_secs = secs;
                                    self.config_dirty = true;
                                    self.push_worker_settings();
                                }
                            }
                        });
                    });

                    // Always on top.
                    let mut aot = self.config.always_on_top;
                    if ui
                        .checkbox(&mut aot, RichText::new("Her zaman üstte (Always on top)").size(11.5))
                        .changed()
                    {
                        self.set_always_on_top(&ctx, aot);
                    }

                    // Compact mode.
                    let mut compact = self.config.compact_mode;
                    if ui
                        .checkbox(&mut compact, RichText::new("Kompakt görünüm").size(11.5))
                        .changed()
                    {
                        self.config.compact_mode = compact;
                        self.config_dirty = true;
                    }

                    // Auto demo preview on CLI error.
                    let mut auto_demo = self.config.auto_demo_on_cli_error;
                    if ui
                        .checkbox(
                            &mut auto_demo,
                            RichText::new("CLI hazır değilken Demo önizleme göster").size(11.5),
                        )
                        .changed()
                    {
                        self.config.auto_demo_on_cli_error = auto_demo;
                        self.config_dirty = true;
                        self.update_tray();
                    }

                    // Explicit demo mode.
                    let mut demo = self.effective_demo_mode();
                    if ui
                        .checkbox(
                            &mut demo,
                            RichText::new("Demo Modu (canlı sorguyu duraklat)").size(11.5),
                        )
                        .changed()
                    {
                        self.set_demo_mode(demo);
                    }

                    ui.separator();

                    // Edge snapping controls.
                    let mut auto_snap = self.config.edge_snap_enabled;
                    if ui
                        .checkbox(
                            &mut auto_snap,
                            RichText::new("Sürüklerken ekran kenarlarına otomatik yapış")
                                .size(11.5),
                        )
                        .changed()
                    {
                        self.config.edge_snap_enabled = auto_snap;
                        self.config_dirty = true;
                    }

                    let mut auto_rail = self.config.auto_rail_on_dock;
                    if ui
                        .checkbox(
                            &mut auto_rail,
                            RichText::new("Kenara yapışınca ince halka şeridine küçült")
                                .size(11.5),
                        )
                        .changed()
                    {
                        self.config.auto_rail_on_dock = auto_rail;
                        self.config_dirty = true;
                    }

                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Konum:").size(11.5).color(TEXT_SECONDARY));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            for (edge, label) in [
                                (DockEdge::Right, "Sağa"),
                                (DockEdge::None, "Serbest"),
                                (DockEdge::Left, "Sola"),
                            ] {
                                let selected = self.config.dock_edge == edge;
                                if ui
                                    .selectable_label(selected, RichText::new(label).size(11.0))
                                    .clicked()
                                {
                                    self.snap_to_edge(&ctx, edge);
                                }
                            }
                        });
                    });

                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Kenar boşluğu:")
                                .size(11.5)
                                .color(TEXT_SECONDARY),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            for (px, label) in [(16.0_f32, "16 px"), (8.0, "8 px"), (0.0, "0 px")] {
                                let selected = (self.config.snap_margin - px).abs() < 0.5;
                                if ui
                                    .selectable_label(selected, RichText::new(label).size(11.0))
                                    .clicked()
                                {
                                    self.config.snap_margin = px;
                                    self.config_dirty = true;
                                    if self.config.dock_edge != DockEdge::None {
                                        self.snap_to_edge(&ctx, self.config.dock_edge);
                                    }
                                }
                            }
                        });
                    });

                    ui.separator();

                    // Window opacity slider.
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Pencere opaklığı:").size(11.5).color(TEXT_SECONDARY));
                        let mut op = self.config.opacity;
                        if ui
                            .add(
                                egui::Slider::new(&mut op, MIN_OPACITY..=MAX_OPACITY)
                                    .custom_formatter(|v, _| format!("%{:.0}", v * 100.0)),
                            )
                            .changed()
                        {
                            self.config.opacity = op;
                            self.config_dirty = true;
                        }
                    });

                    ui.separator();

                    // Custom agy.exe path.
                    ui.label(
                        RichText::new("Özel agy.exe yolu (boş = otomatik):")
                            .size(11.0)
                            .color(TEXT_SECONDARY),
                    );
                    ui.add(
                        egui::TextEdit::singleline(&mut self.agy_path_draft)
                            .desired_width(f32::INFINITY)
                            .hint_text("Otomatik algıla (PATH / %LOCALAPPDATA%\\agy\\bin\\agy.exe)"),
                    );
                    ui.horizontal(|ui| {
                        if ui.button(RichText::new("Kaydet & Yenile").size(11.0)).clicked() {
                            let trimmed = self.agy_path_draft.trim();
                            self.config.agy_path = if trimmed.is_empty() {
                                None
                            } else {
                                Some(trimmed.to_string())
                            };
                            self.config.save();
                            self.config_dirty = false;
                            self.push_worker_settings();
                            self.trigger_refresh();
                        }
                    });
                });

            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let quit_btn = egui::Button::new(
                    RichText::new("Uygulamadan Tamamen Çık")
                        .size(11.0)
                        .color(STATUS_CORAL),
                )
                .fill(Color32::from_rgba_unmultiplied(248, 113, 113, 24))
                .stroke(Stroke::new(
                    1.0,
                    Color32::from_rgba_unmultiplied(248, 113, 113, 90),
                ));
                if ui.add(quit_btn).clicked() {
                    self.should_quit = true;
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
            });
        });
    }

    fn draw_diagnostics_view(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Tanı / Ham JSON")
                    .size(13.0)
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button(RichText::new("← Geri").size(11.0)).clicked() {
                    self.active_view = ActiveView::Quota;
                }
            });
        });

        let ver = self
            .last_outcome
            .as_ref()
            .and_then(|o| o.agy_version.clone())
            .unwrap_or_else(|| "bilinmiyor".to_string());
        let err_title = self
            .last_outcome
            .as_ref()
            .and_then(|o| o.error.as_ref())
            .map(FetchErrorKind::short_title);
        let checked = self
            .last_outcome
            .as_ref()
            .map(|o| o.checked_at.format("%Y-%m-%d %H:%M:%S UTC").to_string())
            .unwrap_or_else(|| "henüz yok".to_string());

        let raw_text = self
            .last_outcome
            .as_ref()
            .and_then(|o| o.raw_output.clone())
            .or_else(|| self.display_snapshot().and_then(|s| s.raw_json.clone()))
            .unwrap_or_else(|| "Henüz ham çıktı yok.".to_string());

        egui::Frame::NONE
            .fill(BG_CARD)
            .stroke(Stroke::new(1.0, BORDER_SUBTLE))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::same(8))
            .show(ui, |ui| {
                ui.label(RichText::new(format!("agy sürümü: {ver}")).size(10.5).color(TEXT_SECONDARY));
                ui.label(RichText::new(format!("Son kontrol: {checked}")).size(10.5).color(TEXT_SECONDARY));
                if let Some(title) = err_title {
                    ui.label(
                        RichText::new(format!("Hata: {title}"))
                            .size(10.5)
                            .color(STATUS_AMBER),
                    );
                }
                ui.horizontal(|ui| {
                    if ui.button(RichText::new("Kopyala").size(10.5)).clicked() {
                        ctx.copy_text(raw_text.clone());
                    }
                    if ui.button(RichText::new("Yenile").size(10.5)).clicked() {
                        self.trigger_refresh();
                    }
                });
            });

        ui.add_space(6.0);
        egui::Frame::NONE
            .fill(BG_ELEVATED)
            .stroke(Stroke::new(1.0, BORDER_SUBTLE))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::same(8))
            .show(ui, |ui| {
                ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
                    ui.label(
                        RichText::new(&raw_text)
                            .monospace()
                            .size(10.0)
                            .color(TEXT_SECONDARY),
                    );
                });
            });
    }

    fn draw_footer(&mut self, ui: &mut egui::Ui, outer_rect: Rect) {
        let ctx = ui.ctx().clone();
        let footer_h = 22.0;
        let (rect, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), footer_h), Sense::hover());

        ui.painter().line_segment(
            [
                Pos2::new(rect.left(), rect.top()),
                Pos2::new(rect.right(), rect.top()),
            ],
            Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 14)),
        );

        let now = Utc::now();
        let status_text = if self.is_fetching {
            "Güncelleniyor...".to_string()
        } else if let Some(ref o) = self.last_outcome {
            format!("Son güncelleme: {}", format_elapsed_tr(o.checked_at, now))
        } else {
            "Hazırlanıyor...".to_string()
        };

        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect.shrink2(Vec2::new(10.0, 0.0)))
                .layout(Layout::left_to_right(Align::Center)),
        );
        child.label(RichText::new(status_text).size(10.0).color(TEXT_MUTED));

        child.with_layout(Layout::right_to_left(Align::Center), |ui| {
            // Reserve space for the bottom-right resize grip.
            ui.add_space(10.0);
            let diag_active = self.active_view == ActiveView::Diagnostics;
            let link_color = if diag_active { ACCENT_BLUE } else { TEXT_MUTED };
            if ui
                .link(RichText::new("Tanı / JSON").size(10.0).color(link_color))
                .clicked()
            {
                self.active_view = if diag_active {
                    ActiveView::Quota
                } else {
                    ActiveView::Diagnostics
                };
            }
        });

        // Bottom-right corner resize grip.
        let grip_rect = Rect::from_min_max(
            Pos2::new(outer_rect.right() - 16.0, outer_rect.bottom() - 16.0),
            outer_rect.max,
        );
        let grip_resp = ui.interact(grip_rect, Id::unique("resize_grip"), Sense::drag());
        if grip_resp.hovered() {
            ctx.set_cursor_icon(egui::CursorIcon::ResizeNwSe);
        }
        if grip_resp.drag_started_by(egui::PointerButton::Primary) {
            ctx.send_viewport_cmd(ViewportCommand::BeginResize(ResizeDirection::SouthEast));
        }

        let gp = ui.painter();
        let gc = Color32::from_rgba_unmultiplied(148, 163, 184, 90);
        for offset in [4.0, 8.0] {
            gp.line_segment(
                [
                    Pos2::new(outer_rect.right() - 3.0 - offset, outer_rect.bottom() - 3.0),
                    Pos2::new(outer_rect.right() - 3.0, outer_rect.bottom() - 3.0 - offset),
                ],
                Stroke::new(1.0, gc),
            );
        }
    }
}

impl eframe::App for UsageWidgetApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        egui::Rgba::TRANSPARENT.to_array()
    }

    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // 1. Drain system tray commands (runs even while hidden!).
        while let Ok(cmd) = self.tray_rx.try_recv() {
            match cmd {
                TrayCommand::ToggleVisible => self.set_visible(ctx, !self.is_visible),
                TrayCommand::RefreshNow => self.trigger_refresh(),
                TrayCommand::SnapLeft => {
                    self.set_visible(ctx, true);
                    self.snap_to_edge(ctx, DockEdge::Left);
                }
                TrayCommand::SnapRight => {
                    self.set_visible(ctx, true);
                    self.snap_to_edge(ctx, DockEdge::Right);
                }
                TrayCommand::ToggleAlwaysOnTop => {
                    self.set_always_on_top(ctx, !self.config.always_on_top);
                }
                TrayCommand::ToggleDemoMode => {
                    self.set_demo_mode(!self.effective_demo_mode());
                }
                TrayCommand::Quit => {
                    self.should_quit = true;
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
            }
        }

        // 2. Drain background fetch outcomes.
        let prev_bucket_count = self.rail_bucket_count();
        let mut received_outcome = false;
        while let Ok(outcome) = self.fetch_rx.try_recv() {
            self.is_fetching = false;
            received_outcome = true;
            if let Some(ref snap) = outcome.snapshot {
                if snap.source.is_demo() {
                    self.demo_cache = snap.clone();
                    self.live_snapshot = None;
                } else {
                    self.live_snapshot = Some(snap.clone());
                }
            } else if outcome.error.is_some() {
                self.live_snapshot = None;
            }
            self.last_outcome = Some(outcome);
            self.update_tray();
        }
        if received_outcome && self.is_rail_mode() && self.rail_bucket_count() != prev_bucket_count
        {
            self.apply_dock_layout(ctx, self.config.dock_edge, true);
        }

        // 3. Intercept OS close button -> hide to tray unless explicit quit.
        if ctx.input(|i| i.viewport().close_requested()) && !self.should_quit {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.set_visible(ctx, false);
        }

        // 4. Track edge snapping & lazily persist window geometry when visible.
        if self.is_visible {
            self.handle_edge_snapping(ctx);
            self.track_window_geometry(ctx);
            ctx.request_repaint_after(Duration::from_secs(1));
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let outer_rect = ui.max_rect();
        let bg = theme::hud_window_bg(self.config.opacity);
        let in_rail = self.is_rail_mode();
        let corner_radius =
            snap::hud_corner_radius(self.config.dock_edge, self.config.snap_margin, in_rail);

        if in_rail {
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(ui, |ui| {
                    // Paint half-pill directly onto exact viewport rect so top & bottom curves stay symmetric.
                    ui.painter().rect(
                        outer_rect,
                        corner_radius,
                        bg,
                        Stroke::new(1.0, BORDER_STRONG),
                        StrokeKind::Inside,
                    );

                    self.draw_edge_rail(ui, outer_rect);

                    if let Some(accent_seg) = snap::edge_accent_line(
                        outer_rect,
                        self.config.dock_edge,
                        self.config.snap_margin,
                    ) {
                        let accent = Color32::from_rgba_unmultiplied(
                            ACCENT_BLUE.r(),
                            ACCENT_BLUE.g(),
                            ACCENT_BLUE.b(),
                            185,
                        );
                        ui.painter().line_segment(accent_seg, Stroke::new(2.0, accent));
                    }
                });
            return;
        }

        let frame = egui::Frame::NONE
            .fill(bg)
            .stroke(Stroke::new(1.0, BORDER_STRONG))
            .corner_radius(corner_radius);

        egui::CentralPanel::default().frame(frame).show(ui, |ui| {
            self.draw_header(ui);

            let content_margin = Margin::symmetric(10, 8);
            let footer_reserve = 26.0;
            let avail_h = (ui.available_height() - footer_reserve).max(40.0);

            egui::Frame::NONE
                .inner_margin(content_margin)
                .show(ui, |ui| {
                    ui.set_min_height(avail_h - 16.0);
                    ui.set_max_height(avail_h - 16.0);
                    match self.active_view {
                        ActiveView::Quota => {
                            self.draw_banner(ui);
                            self.draw_quota_view(ui);
                        }
                        ActiveView::Settings => self.draw_settings_view(ui),
                        ActiveView::Diagnostics => self.draw_diagnostics_view(ui),
                    }
                });

            self.draw_footer(ui, outer_rect);

            if let Some(accent_seg) =
                snap::edge_accent_line(outer_rect, self.config.dock_edge, self.config.snap_margin)
            {
                let accent = Color32::from_rgba_unmultiplied(
                    ACCENT_BLUE.r(),
                    ACCENT_BLUE.g(),
                    ACCENT_BLUE.b(),
                    185,
                );
                ui.painter().line_segment(accent_seg, Stroke::new(2.0, accent));
            }
        });
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.fetcher.shutdown();
        if self.config_dirty {
            self.config.save();
            self.config_dirty = false;
        }
    }
}

fn icon_button(ui: &mut egui::Ui, glyph: &str, active: bool, tooltip: &str) -> bool {
    let fill = if active {
        Color32::from_rgba_unmultiplied(96, 165, 250, 44)
    } else {
        Color32::TRANSPARENT
    };
    let fg = if active { ACCENT_BLUE } else { TEXT_SECONDARY };
    let border = if active {
        Stroke::new(1.0, Color32::from_rgba_unmultiplied(96, 165, 250, 90))
    } else {
        Stroke::NONE
    };
    ui.add(
        egui::Button::new(RichText::new(glyph).size(11.0).color(fg))
            .min_size(Vec2::new(20.0, 20.0))
            .corner_radius(CornerRadius::same(5))
            .fill(fill)
            .stroke(border),
    )
    .on_hover_text(tooltip)
    .clicked()
}

fn dock_edge_button(ui: &mut egui::Ui, edge: DockEdge, active: bool, tooltip: &str) -> bool {
    let size = Vec2::new(20.0, 20.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let hovered = resp.hovered();

    let bg_fill = if active {
        Color32::from_rgba_unmultiplied(96, 165, 250, 44)
    } else if hovered {
        Color32::from_rgb(40, 50, 72)
    } else {
        Color32::TRANSPARENT
    };
    let bg_stroke = if active {
        Stroke::new(1.0, Color32::from_rgba_unmultiplied(96, 165, 250, 90))
    } else if hovered {
        Stroke::new(1.0, BORDER_STRONG)
    } else {
        Stroke::NONE
    };
    let fg = if active {
        ACCENT_BLUE
    } else if hovered {
        Color32::WHITE
    } else {
        TEXT_SECONDARY
    };

    let painter = ui.painter();
    painter.rect(rect, CornerRadius::same(5), bg_fill, bg_stroke, StrokeKind::Inside);

    // Crisp 12x10 miniature screen frame with a filled bar on the left or right edge.
    let icon_rect = Rect::from_center_size(rect.center(), Vec2::new(12.0, 10.0));
    painter.rect_stroke(
        icon_rect,
        CornerRadius::same(2),
        Stroke::new(1.0, fg),
        StrokeKind::Inside,
    );
    let bar_w = 3.5;
    let bar_rect = match edge {
        DockEdge::Left => Rect::from_min_max(
            Pos2::new(icon_rect.left() + 1.5, icon_rect.top() + 1.5),
            Pos2::new(icon_rect.left() + 1.5 + bar_w, icon_rect.bottom() - 1.5),
        ),
        DockEdge::Right => Rect::from_min_max(
            Pos2::new(icon_rect.right() - 1.5 - bar_w, icon_rect.top() + 1.5),
            Pos2::new(icon_rect.right() - 1.5, icon_rect.bottom() - 1.5),
        ),
        DockEdge::None => icon_rect.shrink(2.5),
    };
    painter.rect_filled(bar_rect, CornerRadius::same(1), fg);

    resp.on_hover_text(tooltip).clicked()
}

fn draw_group_expanded(ui: &mut egui::Ui, group: &ModelGroup, now: chrono::DateTime<Utc>) {
    egui::Frame::NONE
        .fill(BG_CARD)
        .stroke(Stroke::new(1.0, BORDER_SUBTLE))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.label(
                RichText::new(&group.name)
                    .size(12.0)
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            if let Some(ref sub) = group.subtitle {
                ui.label(RichText::new(sub).size(10.5).color(TEXT_SECONDARY));
            }
            for bucket in &group.buckets {
                draw_bucket_expanded(ui, bucket, now);
            }
        });
}

fn draw_bucket_expanded(ui: &mut egui::Ui, bucket: &QuotaBucket, now: chrono::DateTime<Utc>) {
    let val_color = if bucket.disabled {
        TEXT_MUTED
    } else {
        bucket
            .fraction()
            .map(theme::quota_color)
            .unwrap_or(TEXT_SECONDARY)
    };

    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 3.0;
        ui.horizontal(|ui| {
            let lbl = if bucket.disabled {
                format!("{} (Devre dışı)", bucket.label)
            } else {
                bucket.label.clone()
            };
            ui.label(RichText::new(lbl).size(11.0).color(TEXT_SECONDARY));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(bucket.format_remaining_value())
                        .size(11.5)
                        .strong()
                        .color(val_color),
                );
            });
        });

        theme::draw_quota_bar(
            ui,
            if bucket.disabled {
                None
            } else {
                bucket.fraction()
            },
            7.0,
        );

        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!("Sıfırlanma: {}", bucket.format_countdown_tr(now)))
                    .size(9.8)
                    .color(TEXT_MUTED),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(RichText::new(&bucket.id).size(9.0).monospace().color(TEXT_MUTED));
            });
        });
    });
}

fn draw_group_compact(ui: &mut egui::Ui, group: &ModelGroup, now: chrono::DateTime<Utc>) {
    egui::Frame::NONE
        .fill(BG_CARD)
        .stroke(Stroke::new(1.0, BORDER_SUBTLE))
        .corner_radius(CornerRadius::same(7))
        .inner_margin(Margin::symmetric(8, 5))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            let short_name = if group.name.to_ascii_lowercase().contains("gemini") {
                "Gemini"
            } else if group.name.to_ascii_lowercase().contains("claude")
                || group.name.to_ascii_lowercase().contains("gpt")
            {
                "Claude/GPT"
            } else {
                group.name.as_str()
            };

            if group.buckets.is_empty() {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(short_name).size(10.5).strong());
                    if let Some(ref sub) = group.subtitle {
                        ui.label(RichText::new(sub).size(10.0).color(TEXT_MUTED));
                    }
                });
                return;
            }

            for bucket in &group.buckets {
                ui.horizontal(|ui| {
                    let row_lbl = format!("{short_name} {}", bucket.short_label());
                    ui.allocate_ui_with_layout(
                        Vec2::new(86.0, 14.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.label(
                                RichText::new(row_lbl)
                                    .size(10.5)
                                    .color(TEXT_SECONDARY),
                            );
                        },
                    );

                    // Allocate progress bar in the middle.
                    let bar_w = (ui.available_width() - 102.0).max(40.0);
                    ui.allocate_ui(Vec2::new(bar_w, 8.0), |ui| {
                        theme::draw_quota_bar(
                            ui,
                            if bucket.disabled {
                                None
                            } else {
                                bucket.fraction()
                            },
                            6.0,
                        );
                    });

                    let val_col = bucket
                        .fraction()
                        .map(theme::quota_color)
                        .unwrap_or(TEXT_MUTED);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(bucket.format_countdown_tr(now))
                                .size(9.5)
                                .color(TEXT_MUTED),
                        );
                        ui.label(
                            RichText::new(bucket.format_remaining_value())
                                .size(10.5)
                                .strong()
                                .color(val_col),
                        );
                    });
                });
            }
        });
}

// Keep unused StrokeKind import clean if future changes add custom borders.
#[allow(dead_code)]
fn _unused_stroke_kind(_: StrokeKind) {}
