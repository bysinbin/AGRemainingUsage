#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod config;
mod fetcher;
mod icon;
mod model;
mod parser;
mod snap;
mod theme;
mod tray;

use app::UsageWidgetApp;
use chrono::Utc;
use config::AppConfig;
use eframe::egui;
use fetcher::{FetcherWorker, demo_snapshot, fetch_live_usage, fetch_mock_file};
use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use tray::TrayManager;

struct CliArgs {
    demo: bool,
    mock_file: Option<PathBuf>,
    start_hidden: bool,
    refresh_secs: Option<u64>,
    agy_path: Option<String>,
    check_only: bool,
    show_help: bool,
}

fn parse_args() -> Result<CliArgs, String> {
    let mut parsed = CliArgs {
        demo: false,
        mock_file: None,
        start_hidden: false,
        refresh_secs: None,
        agy_path: None,
        check_only: false,
        show_help: false,
    };

    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--demo" => parsed.demo = true,
            "--start-hidden" => parsed.start_hidden = true,
            "--check" => parsed.check_only = true,
            "--help" | "-h" => parsed.show_help = true,
            "--mock-file" => {
                let val = it
                    .next()
                    .ok_or_else(|| "--mock-file bir dosya yolu gerektirir.".to_string())?;
                parsed.mock_file = Some(PathBuf::from(val));
            }
            "--refresh-secs" => {
                let val = it
                    .next()
                    .ok_or_else(|| "--refresh-secs bir sayı gerektirir.".to_string())?;
                let secs: u64 = val
                    .parse()
                    .map_err(|_| format!("Geçersiz --refresh-secs değeri: {val}"))?;
                parsed.refresh_secs = Some(secs.clamp(15, 3600));
            }
            "--agy-path" => {
                let val = it
                    .next()
                    .ok_or_else(|| "--agy-path bir dosya yolu gerektirir.".to_string())?;
                parsed.agy_path = Some(val);
            }
            other => {
                return Err(format!("Bilinmeyen argüman: {other} (yardım için --help)"));
            }
        }
    }

    Ok(parsed)
}

fn print_help() {
    println!("Antigravity Kota Widget (ag-usage-widget)");
    println!();
    println!("Kullanım: ag-usage-widget [SEÇENEKLER]");
    println!("  --demo               Demo verisi ile çalıştır");
    println!("  --mock-file <PATH>   Kota JSON verisini yerel dosyadan oku");
    println!("  --start-hidden       Sistem tepsisinde gizli başlat");
    println!("  --refresh-secs <N>   Yenileme aralığını saniye cinsinden ayarla (15-3600)");
    println!("  --agy-path <PATH>    Özel agy.exe yolu belirt");
    println!("  --check              Arayüz açmadan tek seferlik kontrol yap ve çık");
    println!("  -h, --help           Bu yardım mesajını göster");
}

fn run_check_mode(args: &CliArgs, cfg: &AppConfig) -> i32 {
    let outcome = if let Some(ref mock_path) = args.mock_file {
        fetch_mock_file(mock_path)
    } else if args.demo {
        model::FetchOutcome::ok(demo_snapshot(Utc::now()), None)
    } else {
        fetch_live_usage(args.agy_path.as_deref().or(cfg.agy_path.as_deref()))
    };

    if let Some(ref ver) = outcome.agy_version {
        println!("agy sürümü: {ver}");
    }

    if let Some(ref snap) = outcome.snapshot {
        let now = Utc::now();
        println!("Kaynak: {}", snap.source.badge_label());
        if let Some(ref plan) = snap.plan_tier {
            println!("Plan: {plan}");
        }
        if let Some(ref email) = snap.email {
            println!("Hesap: {email}");
        }
        if let Some(ref credits) = snap.credits
            && let Some(avail) = credits.available
        {
            println!(
                "AI Kredisi: {} (aşım: {:?})",
                model::format_number(avail),
                credits.overages_enabled
            );
        }
        for group in &snap.groups {
            println!("\n[{}]", group.name);
            if let Some(ref sub) = group.subtitle {
                println!("  {sub}");
            }
            for b in &group.buckets {
                println!(
                    "  - {} ({}): {} | sıfırlanma: {}",
                    b.label,
                    b.id,
                    b.format_remaining_value(),
                    b.format_countdown_tr(now)
                );
            }
        }
        return 0;
    }

    if let Some(ref err) = outcome.error {
        println!("Durum: {}", err.short_title());
        println!("Mesaj: {}", err.user_message());
        return 1;
    }

    println!("Bilinmeyen durum: veri veya hata döndürülmedi.");
    2
}

fn main() {
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("Hata: {e}");
            std::process::exit(2);
        }
    };

    if args.show_help {
        print_help();
        return;
    }

    let mut cfg = AppConfig::load();
    if let Some(secs) = args.refresh_secs {
        cfg.refresh_interval_secs = secs;
    }
    if let Some(ref p) = args.agy_path {
        cfg.agy_path = Some(p.clone());
    }
    cfg.sanitize();

    if args.check_only {
        let code = run_check_mode(&args, &cfg);
        std::process::exit(code);
    }

    let expanded_initial_size = cfg
        .window_size
        .map(|s| {
            egui::vec2(
                s[0].max(snap::EXPANDED_MIN_SIZE.x),
                s[1].max(snap::EXPANDED_MIN_SIZE.y),
            )
        })
        .unwrap_or_else(|| {
            if cfg.compact_mode {
                egui::vec2(320.0, 210.0)
            } else {
                egui::vec2(340.0, 390.0)
            }
        });

    let start_in_rail = cfg.dock_edge != snap::DockEdge::None && cfg.rail_collapsed;
    let initial_size = if start_in_rail {
        snap::compute_rail_size(4, None)
    } else {
        expanded_initial_size
    };
    let min_inner_size = if start_in_rail {
        snap::RAIL_MIN_SIZE
    } else {
        snap::EXPANDED_MIN_SIZE
    };

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Antigravity Kota")
        .with_decorations(false)
        .with_transparent(true)
        .with_taskbar(false)
        .with_inner_size(initial_size)
        .with_min_inner_size(min_inner_size)
        .with_resizable(!start_in_rail)
        .with_visible(!args.start_hidden)
        .with_icon(Arc::new(icon::to_egui_icon(None, args.demo || cfg.demo_mode, false)));

    if let Some(pos) = cfg.window_pos {
        viewport = viewport.with_position(egui::pos2(pos[0], pos[1]));
    }
    if cfg.always_on_top {
        viewport = viewport.with_always_on_top();
    }

    let native_options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    let mock_file = args.mock_file.clone();
    let force_demo = args.demo;
    let start_hidden = args.start_hidden;

    let res = eframe::run_native(
        "Antigravity Kota",
        native_options,
        Box::new(move |cc| {
            theme::configure_fonts(&cc.egui_ctx);
            theme::apply_hud_visuals(&cc.egui_ctx);
            snap::configure_transparent_dwm_frame(cc);

            let (tray_tx, tray_rx) = mpsc::channel();
            let tray = TrayManager::new(
                cc.egui_ctx.clone(),
                tray_tx,
                cfg.always_on_top,
                force_demo || cfg.demo_mode,
            )
            .ok();

            let (fetch_tx, fetch_rx) = mpsc::channel();
            let fetcher = FetcherWorker::spawn(
                cc.egui_ctx.clone(),
                fetch_tx,
                force_demo || cfg.demo_mode,
                cfg.refresh_interval_secs,
                cfg.agy_path.clone(),
                mock_file.clone(),
            );

            Ok(Box::new(UsageWidgetApp::new(
                cfg,
                mock_file,
                force_demo,
                start_hidden,
                fetcher,
                fetch_rx,
                tray,
                tray_rx,
            )))
        }),
    );

    if let Err(e) = res {
        eprintln!("Arayüz başlatılamadı: {e}");
        std::process::exit(1);
    }
}
