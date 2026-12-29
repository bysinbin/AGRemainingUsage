use eframe::egui;
use std::f32::consts::TAU;

pub const ICON_SIZE: u32 = 32;

fn ring_color(fraction: Option<f32>, is_demo: bool, has_error: bool) -> [f32; 3] {
    if is_demo {
        return [96.0, 165.0, 250.0]; // #60A5FA sky blue
    }
    if has_error && fraction.is_none() {
        return [248.0, 113.0, 113.0]; // #F87171 coral red
    }
    match fraction {
        Some(f) if f >= 0.50 => [52.0, 211.0, 153.0], // #34D399 emerald
        Some(f) if f >= 0.20 => [251.0, 191.0, 36.0], // #FBBF24 amber
        Some(_) => [248.0, 113.0, 113.0],             // #F87171 coral red
        None => [96.0, 165.0, 250.0],                 // #60A5FA sky blue
    }
}

/// Render a 32x32 anti-aliased RGBA circular quota ring badge in pure Rust.
pub fn render_rgba(fraction: Option<f32>, is_demo: bool, has_error: bool) -> (Vec<u8>, u32, u32) {
    let size = ICON_SIZE;
    let mut pixels = vec![0u8; (size * size * 4) as usize];

    let center = (size as f32) * 0.5;
    let badge_r = 14.5_f32;
    let ring_outer = 12.2_f32;
    let ring_inner = 8.4_f32;

    let bg = [20.0_f32, 24.0, 36.0]; // #141824
    let track = [46.0_f32, 56.0, 78.0]; // #2E384E
    let active = ring_color(fraction, is_demo, has_error);
    let fill_frac = fraction.unwrap_or(if is_demo { 0.72 } else { 0.0 }).clamp(0.0, 1.0);

    for y in 0..size {
        for x in 0..size {
            let dx = (x as f32 + 0.5) - center;
            let dy = (y as f32 + 0.5) - center;
            let dist = (dx * dx + dy * dy).sqrt();

            // Badge alpha with 1px smooth anti-aliasing.
            let badge_alpha = (badge_r + 0.5 - dist).clamp(0.0, 1.0);
            if badge_alpha <= 0.0 {
                continue;
            }

            let mut r = bg[0];
            let mut g = bg[1];
            let mut b = bg[2];

            // Ring coverage.
            let outer_cov = (ring_outer + 0.5 - dist).clamp(0.0, 1.0);
            let inner_cov = (dist - (ring_inner - 0.5)).clamp(0.0, 1.0);
            let ring_cov = outer_cov * inner_cov;

            if ring_cov > 0.0 {
                // Angle clockwise starting from 12 o'clock (negative Y).
                let mut angle = dx.atan2(-dy);
                if angle < 0.0 {
                    angle += TAU;
                }
                let progress = angle / TAU;

                let is_filled = fill_frac > 0.0 && progress <= fill_frac;
                let src = if is_filled { active } else { track };
                r = r * (1.0 - ring_cov) + src[0] * ring_cov;
                g = g * (1.0 - ring_cov) + src[1] * ring_cov;
                b = b * (1.0 - ring_cov) + src[2] * ring_cov;
            }

            // Tiny center status dot for readability at 16px tray size.
            let dot_cov = (2.8 - dist).clamp(0.0, 1.0);
            if dot_cov > 0.0 {
                r = r * (1.0 - dot_cov) + active[0] * dot_cov;
                g = g * (1.0 - dot_cov) + active[1] * dot_cov;
                b = b * (1.0 - dot_cov) + active[2] * dot_cov;
            }

            let idx = ((y * size + x) * 4) as usize;
            pixels[idx] = r.round().clamp(0.0, 255.0) as u8;
            pixels[idx + 1] = g.round().clamp(0.0, 255.0) as u8;
            pixels[idx + 2] = b.round().clamp(0.0, 255.0) as u8;
            pixels[idx + 3] = (badge_alpha * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }

    (pixels, size, size)
}

pub fn to_egui_icon(fraction: Option<f32>, is_demo: bool, has_error: bool) -> egui::IconData {
    let (rgba, width, height) = render_rgba(fraction, is_demo, has_error);
    egui::IconData {
        rgba,
        width,
        height,
    }
}

pub fn to_tray_icon(
    fraction: Option<f32>,
    is_demo: bool,
    has_error: bool,
) -> Result<tray_icon::Icon, tray_icon::BadIcon> {
    let (rgba, width, height) = render_rgba(fraction, is_demo, has_error);
    tray_icon::Icon::from_rgba(rgba, width, height)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_expected_rgba_length_and_varies_by_state() {
        let (high, w, h) = render_rgba(Some(0.85), false, false);
        let (low, _, _) = render_rgba(Some(0.10), false, false);
        let (demo, _, _) = render_rgba(Some(0.85), true, false);

        assert_eq!(w, 32);
        assert_eq!(h, 32);
        assert_eq!(high.len(), 32 * 32 * 4);
        assert_ne!(high, low);
        assert_ne!(high, demo);
    }
}
