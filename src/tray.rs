use crate::icon;
use crate::model::UsageSnapshot;
use eframe::egui;
use std::sync::Arc;
use std::sync::mpsc::Sender;
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayCommand {
    ToggleVisible,
    RefreshNow,
    SnapLeft,
    SnapRight,
    ToggleAlwaysOnTop,
    ToggleDemoMode,
    Quit,
}

pub struct TrayManager {
    tray: TrayIcon,
    always_on_top_item: CheckMenuItem,
    demo_mode_item: CheckMenuItem,
    last_icon_bucket: Option<(i32, bool, bool)>,
}

impl TrayManager {
    pub fn new(
        egui_ctx: egui::Context,
        tx: Sender<TrayCommand>,
        always_on_top: bool,
        demo_mode: bool,
    ) -> Result<Self, String> {
        let menu = Menu::new();
        let toggle_item = MenuItem::new("Widget'ı Göster / Gizle", true, None);
        let refresh_item = MenuItem::new("Şimdi Yenile", true, None);
        let snap_left_item = MenuItem::new("Sola Yapıştır", true, None);
        let snap_right_item = MenuItem::new("Sağa Yapıştır", true, None);
        let always_on_top_item = CheckMenuItem::new("Her Zaman Üstte", true, always_on_top, None);
        let demo_mode_item = CheckMenuItem::new("Demo Modu", true, demo_mode, None);
        let quit_item = MenuItem::new("Çıkış", true, None);

        menu.append(&toggle_item).map_err(|e| e.to_string())?;
        menu.append(&refresh_item).map_err(|e| e.to_string())?;
        menu.append(&PredefinedMenuItem::separator())
            .map_err(|e| e.to_string())?;
        menu.append(&snap_left_item).map_err(|e| e.to_string())?;
        menu.append(&snap_right_item).map_err(|e| e.to_string())?;
        menu.append(&PredefinedMenuItem::separator())
            .map_err(|e| e.to_string())?;
        menu.append(&always_on_top_item)
            .map_err(|e| e.to_string())?;
        menu.append(&demo_mode_item).map_err(|e| e.to_string())?;
        menu.append(&PredefinedMenuItem::separator())
            .map_err(|e| e.to_string())?;
        menu.append(&quit_item).map_err(|e| e.to_string())?;

        let toggle_id = toggle_item.id().clone();
        let refresh_id = refresh_item.id().clone();
        let snap_left_id = snap_left_item.id().clone();
        let snap_right_id = snap_right_item.id().clone();
        let aot_id = always_on_top_item.id().clone();
        let demo_id = demo_mode_item.id().clone();
        let quit_id = quit_item.id().clone();

        let menu_tx = tx.clone();
        let menu_ctx = egui_ctx.clone();
        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
            let cmd = if event.id == toggle_id {
                Some(TrayCommand::ToggleVisible)
            } else if event.id == refresh_id {
                Some(TrayCommand::RefreshNow)
            } else if event.id == snap_left_id {
                Some(TrayCommand::SnapLeft)
            } else if event.id == snap_right_id {
                Some(TrayCommand::SnapRight)
            } else if event.id == aot_id {
                Some(TrayCommand::ToggleAlwaysOnTop)
            } else if event.id == demo_id {
                Some(TrayCommand::ToggleDemoMode)
            } else if event.id == quit_id {
                Some(TrayCommand::Quit)
            } else {
                None
            };
            if let Some(cmd) = cmd {
                let _ = menu_tx.send(cmd);
                menu_ctx.request_repaint();
            }
        })));

        let click_tx = tx;
        let click_ctx = egui_ctx;
        TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let _ = click_tx.send(TrayCommand::ToggleVisible);
                click_ctx.request_repaint();
            }
        }));

        let initial_icon = icon::to_tray_icon(None, demo_mode, false).map_err(|e| e.to_string())?;

        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .with_tooltip("Antigravity Kota")
            .with_icon(initial_icon)
            .build()
            .map_err(|e| e.to_string())?;

        Ok(Self {
            tray,
            always_on_top_item,
            demo_mode_item,
            last_icon_bucket: Some((-1, demo_mode, false)),
        })
    }

    pub fn sync_menu_checks(&self, always_on_top: bool, demo_mode: bool) {
        self.always_on_top_item.set_checked(always_on_top);
        self.demo_mode_item.set_checked(demo_mode);
    }

    pub fn update_status(
        &mut self,
        snapshot: Option<&UsageSnapshot>,
        is_demo: bool,
        has_error: bool,
    ) {
        let fraction = snapshot.and_then(UsageSnapshot::lowest_fraction);
        let bucket = fraction.map(|f| (f * 20.0).round() as i32).unwrap_or(-1);
        let state_key = (bucket, is_demo, has_error);

        if self.last_icon_bucket != Some(state_key) {
            if let Ok(new_icon) = icon::to_tray_icon(fraction, is_demo, has_error) {
                let _ = self.tray.set_icon(Some(new_icon));
            }
            self.last_icon_bucket = Some(state_key);
        }

        let tooltip = build_tooltip(snapshot, is_demo, has_error);
        let _ = self.tray.set_tooltip(Some(tooltip));
    }
}

fn build_tooltip(snapshot: Option<&UsageSnapshot>, is_demo: bool, has_error: bool) -> String {
    let mut lines = Vec::new();
    let header = if is_demo {
        "Antigravity Kota (DEMO)"
    } else if has_error && snapshot.is_none() {
        "Antigravity Kota (HATA)"
    } else {
        "Antigravity Kota"
    };
    lines.push(header.to_string());

    if let Some(snap) = snapshot {
        for group in snap.groups.iter().take(3) {
            if group.buckets.is_empty() {
                continue;
            }
            let short_group = if group.name.to_ascii_lowercase().contains("gemini") {
                "Gemini"
            } else if group.name.to_ascii_lowercase().contains("claude")
                || group.name.to_ascii_lowercase().contains("gpt")
            {
                "Claude/GPT"
            } else {
                group.name.as_str()
            };
            let parts: Vec<String> = group
                .buckets
                .iter()
                .take(2)
                .map(|b| format!("{} {}", b.short_label(), b.format_remaining_value()))
                .collect();
            if !parts.is_empty() {
                lines.push(format!("{short_group}: {}", parts.join(" | ")));
            }
        }
    }

    // Windows tray tooltip max is 128 UTF-16 chars; truncate safely.
    let joined = lines.join("\n");
    joined.chars().take(120).collect()
}
