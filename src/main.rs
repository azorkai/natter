// No console window on Windows release builds.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::sync::mpsc::channel;
use std::sync::Arc;

use natter::backend::{self, Services};
use natter::config::{self, Config};
use natter::ui::{scenes, NatterApp};

const HELP: &str = "natter - a lightweight native Slack client

USAGE:
    natter            start natter
    natter --demo     explore a made-up workspace, no account or network needed
    natter --version  print the version
";

fn icon() -> Option<egui::IconData> {
    let img = image::load_from_memory(include_bytes!("../assets/icon.png"))
        .ok()?
        .to_rgba8();
    Some(egui::IconData {
        width: img.width(),
        height: img.height(),
        rgba: img.into_raw(),
    })
}

fn main() -> eframe::Result {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("natter=info,warn"))
        .init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        print!("{HELP}");
        return Ok(());
    }
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("natter {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let demo = args.iter().any(|a| a == "--demo");

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("natter")
        .with_app_id("natter")
        .with_inner_size([1240.0, 800.0])
        .with_min_inner_size([760.0, 480.0]);
    if let Some(icon) = icon() {
        viewport = viewport.with_icon(Arc::new(icon));
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "natter",
        options,
        Box::new(move |cc| {
            natter::ui::theme::install(&cc.egui_ctx);
            let app = if demo {
                let (handle, _rx) = backend::detached();
                // Keep the receiver alive for the whole run; demo commands go nowhere.
                std::mem::forget(_rx);
                let mut app = scenes::signed_in(handle);
                app.time = natter::ui::TimeFmt::default();
                app
            } else {
                let (tx, rx) = channel();
                let ctx = cc.egui_ctx.clone();
                let handle = backend::spawn(
                    Services::real(),
                    tx,
                    Arc::new(move || ctx.request_repaint()),
                );
                let path = config::config_path();
                let cfg = path.as_deref().map(Config::load_from).unwrap_or_default();
                NatterApp::new(handle, Some(rx))
                    .with_config(cfg, path)
                    .with_notifier(Box::new(natter::notify::show))
            };
            Ok(Box::new(app))
        }),
    )
}
