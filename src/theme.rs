use eframe::egui::{self, Align2, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Vec2};
use std::f32::consts::{FRAC_PI_2, TAU};
use std::sync::Arc;

pub const BG_CARD: Color32 = Color32::from_rgb(23, 29, 43);
pub const BG_ELEVATED: Color32 = Color32::from_rgb(30, 38, 56);
pub const BORDER_SUBTLE: Color32 = Color32::from_rgb(38, 48, 69);
pub const BORDER_STRONG: Color32 = Color32::from_rgb(56, 70, 98);
pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(229, 236, 246);
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(148, 163, 184);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(100, 116, 139);
pub const ACCENT_BLUE: Color32 = Color32::from_rgb(96, 165, 250);
pub const ACCENT_VIOLET: Color32 = Color32::from_rgb(167, 139, 250);
pub const STATUS_EMERALD: Color32 = Color32::from_rgb(52, 211, 153);
pub const STATUS_AMBER: Color32 = Color32::from_rgb(251, 191, 36);
pub const STATUS_CORAL: Color32 = Color32::from_rgb(248, 113, 113);

pub fn hud_window_bg(opacity: f32) -> Color32 {
    let alpha = (opacity.clamp(0.65, 1.0) * 255.0).round() as u8;
    Color32::from_rgba_unmultiplied(15, 19, 28, alpha)
}

pub fn quota_color(fraction: f32) -> Color32 {
    if fraction >= 0.50 {
        STATUS_EMERALD
    } else if fraction >= 0.20 {
        STATUS_AMBER
    } else {
        STATUS_CORAL
    }
}

pub fn configure_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();

    #[cfg(windows)]
    {
        if let Ok(bytes) = std::fs::read("C:\\Windows\\Fonts\\segoeui.ttf") {
            fonts
                .font_data
                .insert("segoe_ui".to_owned(), Arc::new(FontData::from_owned(bytes)));
            fonts
                .families
                .entry(FontFamily::Proportional)
                .or_default()
                .insert(0, "segoe_ui".to_owned());
        }
        if let Ok(bytes) = std::fs::read("C:\\Windows\\Fonts\\consola.ttf") {
            fonts
                .font_data
                .insert("consolas".to_owned(), Arc::new(FontData::from_owned(bytes)));
            fonts
                .families
                .entry(FontFamily::Monospace)
                .or_default()
                .insert(0, "consolas".to_owned());
        }
    }

    ctx.set_fonts(fonts);
}

pub fn apply_hud_visuals(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = Color32::TRANSPARENT;
    visuals.window_fill = BG_CARD;
    visuals.override_text_color = Some(TEXT_PRIMARY);
    visuals.selection.bg_fill = Color32::from_rgba_unmultiplied(96, 165, 250, 75);
    visuals.selection.stroke = Stroke::new(1.0, ACCENT_BLUE);

    visuals.widgets.noninteractive.bg_fill = BG_CARD;
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER_SUBTLE);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(8);

    visuals.widgets.inactive.bg_fill = BG_ELEVATED;
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER_SUBTLE);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(6);

    visuals.widgets.hovered.bg_fill = Color32::from_rgb(40, 50, 72);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, BORDER_STRONG);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(6);

    visuals.widgets.active.bg_fill = Color32::from_rgb(48, 60, 88);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, ACCENT_BLUE);
    visuals.widgets.active.corner_radius = CornerRadius::same(6);

    ctx.set_visuals(visuals);
}

pub fn draw_badge(ui: &mut egui::Ui, text: &str, color: Color32) {
    let fill = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 34);
    let border = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 100);
    egui::Frame::NONE
        .fill(fill)
        .stroke(Stroke::new(1.0, border))
        .corner_radius(CornerRadius::same(5))
        .inner_margin(egui::Margin::symmetric(6, 2))
        .show(ui, |ui| {
            ui.label(
                egui::RichText::new(text)
                    .size(9.5)
                    .strong()
                    .color(color),
            );
        });
}

/// Custom pill progress bar using `egui::Painter` with subtle highlight.
pub fn draw_quota_bar(ui: &mut egui::Ui, fraction: Option<f32>, height: f32) {
    let width = ui.available_width().max(40.0);
    let (rect, _resp) = ui.allocate_exact_size(Vec2::new(width, height), egui::Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }

    let painter = ui.painter();
    let radius = CornerRadius::same((height * 0.5).round().clamp(2.0, 12.0) as u8);

    // Track background.
    painter.rect_filled(rect, radius, Color32::from_rgb(31, 39, 58));
    painter.rect_stroke(
        rect,
        radius,
        Stroke::new(0.75, Color32::from_rgba_unmultiplied(255, 255, 255, 16)),
        StrokeKind::Inside,
    );

    if let Some(f) = fraction {
        let clamped = f.clamp(0.0, 1.0);
        if clamped > 0.002 {
            let fill_w = (rect.width() * clamped).max(height.min(rect.width()));
            let fill_rect = Rect::from_min_size(rect.min, Vec2::new(fill_w, rect.height()));
            let base = quota_color(clamped);

            // Subtle outer glow.
            let glow = Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), 36);
            painter.rect_filled(fill_rect.expand(1.0), radius, glow);

            // Main fill bar.
            painter.rect_filled(fill_rect, radius, base);

            // Top specular highlight line.
            if height >= 6.0 && fill_w > 8.0 {
                let hi_rect = Rect::from_min_size(
                    Pos2::new(fill_rect.left() + 2.0, fill_rect.top() + 1.0),
                    Vec2::new((fill_w - 4.0).max(2.0), (height * 0.30).max(1.5)),
                );
                let hi = Color32::from_rgba_unmultiplied(255, 255, 255, 60);
                painter.rect_filled(hi_rect, radius, hi);
            }
        }
    }
}

/// Crisp circular progress ring gauge for the slim vertical edge rail.
pub fn draw_quota_ring(
    ui: &mut egui::Ui,
    fraction: Option<f32>,
    diameter: f32,
    disabled: bool,
    is_demo: bool,
    center_label: Option<&str>,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(diameter), Sense::click_and_drag());
    if !ui.is_rect_visible(rect) {
        return resp;
    }

    let painter = ui.painter();
    let center = rect.center();
    let stroke_w = 3.2;
    let radius = (diameter * 0.5 - stroke_w * 0.5 - 1.0).max(6.0);

    let hovered = resp.hovered();
    let bg_fill = if hovered {
        Color32::from_rgba_unmultiplied(28, 36, 54, 245)
    } else {
        Color32::from_rgba_unmultiplied(15, 19, 28, 220)
    };
    let track_color = Color32::from_rgb(38, 48, 69);

    painter.circle_filled(center, radius + 1.5, bg_fill);
    painter.circle_stroke(center, radius, Stroke::new(stroke_w, track_color));

    if let Some(f) = fraction
        && !disabled
    {
        let clamped = f.clamp(0.0, 1.0);
        if clamped > 0.004 {
            let color = if is_demo && clamped >= 0.50 {
                STATUS_EMERALD
            } else {
                quota_color(clamped)
            };
            let segments = ((48.0 * clamped).ceil() as usize).max(2);
            let sweep = clamped * TAU;
            let start_angle = -FRAC_PI_2;
            let mut pts = Vec::with_capacity(segments + 1);
            for i in 0..=segments {
                let t = i as f32 / segments as f32;
                let a = start_angle + sweep * t;
                pts.push(Pos2::new(center.x + radius * a.cos(), center.y + radius * a.sin()));
            }

            let glow = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 44);
            painter.add(Shape::line(pts.clone(), Stroke::new(stroke_w + 3.0, glow)));
            painter.add(Shape::line(pts.clone(), Stroke::new(stroke_w, color)));

            if let Some(&first) = pts.first() {
                painter.circle_filled(first, stroke_w * 0.5, color);
            }
            if let Some(&last) = pts.last() {
                painter.circle_filled(last, stroke_w * 0.5, color);
            }
        }
    }

    let text = if let Some(lbl) = center_label {
        lbl.to_string()
    } else if disabled {
        "—".to_string()
    } else if let Some(f) = fraction {
        format!("{:.0}", (f.clamp(0.0, 1.0) * 100.0).round())
    } else {
        "—".to_string()
    };

    let font_size = if text.len() >= 3 { 9.0 } else { 10.5 };
    let text_color = if disabled || fraction.is_none() && center_label.is_none() {
        TEXT_MUTED
    } else if center_label.is_some() {
        ACCENT_BLUE
    } else {
        TEXT_PRIMARY
    };

    painter.text(
        center,
        Align2::CENTER_CENTER,
        text,
        FontId::proportional(font_size),
        text_color,
    );

    resp
}
