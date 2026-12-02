//! UI tests on the demo workspace, rendered offscreen with wgpu (no window, no network).
//!
//! Reference images live in `tests/snapshots/`. After an intended visual change, regenerate
//! them with `UPDATE_SNAPSHOTS=1 cargo test --test ui`. `NATTER_SCREENS=1` also writes the
//! README screenshots to `docs/screens/`.

use std::sync::mpsc::Receiver;

use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use natter::backend::{self, demo, Command};
use natter::ui::{scenes, NatterApp, Panel};

/// Rendering tests run one at a time: parallel wgpu harnesses with the system font provider
/// crash intermittently inside the Windows graphics/font stack.
static RENDER: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn render_lock() -> std::sync::MutexGuard<'static, ()> {
    RENDER.lock().unwrap_or_else(|e| e.into_inner())
}

fn system_fonts() -> std::sync::Arc<egui_system_font_provider::SystemFontProvider> {
    static FONTS: std::sync::OnceLock<
        std::sync::Arc<egui_system_font_provider::SystemFontProvider>,
    > = std::sync::OnceLock::new();
    FONTS
        .get_or_init(|| std::sync::Arc::new(egui_system_font_provider::SystemFontProvider::new()))
        .clone()
}

const SIZE: egui::Vec2 = egui::Vec2::new(1280.0, 800.0);

fn harness(app: NatterApp, dark: bool) -> Harness<'static, NatterApp> {
    Harness::builder()
        .with_size(SIZE)
        .with_theme(if dark {
            egui::Theme::Dark
        } else {
            egui::Theme::Light
        })
        .with_context_setup(|ctx| ctx.add_font_provider(system_fonts()))
        .wgpu()
        .build_eframe(move |cc| {
            natter::ui::theme::install(&cc.egui_ctx);
            let mut app = app;
            app.config.theme = if dark {
                natter::config::ThemePref::Dark
            } else {
                natter::config::ThemePref::Light
            };
            app
        })
}

fn snapshot_options() -> egui_kittest::SnapshotOptions {
    // Small tolerance: text anti-aliasing differs slightly between GPUs and drivers.
    egui_kittest::SnapshotOptions::new()
        .threshold(1.2)
        .max_failed_pixels(600)
}

fn check(scene: &str, dark: bool) {
    let _guard = render_lock();
    let app = scenes::app(scene).expect("known scene");
    let mut h = harness(app, dark);
    h.run_steps(8);
    let name = format!("{scene}_{}", if dark { "dark" } else { "light" });
    if std::env::var_os("NATTER_SCREENS").is_some() {
        let img = h.render().expect("render");
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/docs/screens");
        std::fs::create_dir_all(dir).unwrap();
        img.save(format!("{dir}/{}.png", name.replace('_', "-")))
            .unwrap();
    }
    h.snapshot_options(&name, &snapshot_options());
}

#[test]
#[cfg_attr(
    not(windows),
    ignore = "reference images are rendered with Windows fonts"
)]
fn channel_dark() {
    check("channel", true);
}

#[test]
#[cfg_attr(
    not(windows),
    ignore = "reference images are rendered with Windows fonts"
)]
fn channel_light() {
    check("channel", false);
}

#[test]
#[cfg_attr(
    not(windows),
    ignore = "reference images are rendered with Windows fonts"
)]
fn thread_dark() {
    check("thread", true);
}

#[test]
#[cfg_attr(
    not(windows),
    ignore = "reference images are rendered with Windows fonts"
)]
fn search_light() {
    check("search", false);
}

#[test]
#[cfg_attr(
    not(windows),
    ignore = "reference images are rendered with Windows fonts"
)]
fn profile_dark() {
    check("profile", true);
}

#[test]
#[cfg_attr(
    not(windows),
    ignore = "reference images are rendered with Windows fonts"
)]
fn signin_dark() {
    check("signin", true);
}

#[test]
#[cfg_attr(
    not(windows),
    ignore = "reference images are rendered with Windows fonts"
)]
fn picker_light() {
    check("picker", false);
}

/// The tests draw with system fonts (user emoji need them), which can hide a symbol that only
/// this machine happens to have: macOS and Linux CI machines then panic, or users see tofu.
/// So every non-ASCII character the UI code itself writes must be in the embedded fonts;
/// anything else is painted with shapes (see `ui/icons.rs`).
#[test]
fn ui_text_uses_only_embedded_glyphs() {
    let ctx = egui::Context::default();
    natter::ui::theme::install(&ctx);
    let mut out = ctx.run_pass(egui::RawInput::default(), |_| {});
    out.textures_delta.clear();
    let font = egui::FontId::proportional(14.0);
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/src/ui");
    let mut missing = Vec::new();
    let mut checked = 0;
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "rs") {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        for (n, line) in text.lines().enumerate() {
            let code = line.split("//").next().unwrap_or("");
            for c in code.chars().filter(|c| !c.is_ascii()) {
                checked += 1;
                if !ctx.fonts_mut(|f| f.has_glyph(&font, c)) {
                    missing.push(format!(
                        "{}:{}: {c:?} (U+{:04X})",
                        path.file_name().unwrap().to_string_lossy(),
                        n + 1,
                        c as u32
                    ));
                }
            }
        }
    }
    assert!(checked > 0, "found no non-ASCII UI text to check");
    assert!(
        missing.is_empty(),
        "draw these with ui/icons.rs instead of text:
{}",
        missing.join(
            "
"
        )
    );
}

/// The demo workspace, but talking to an observable backend instead of the demo shortcuts.
fn observed() -> (NatterApp, Receiver<Command>) {
    let (handle, rx) = backend::detached();
    let mut app = scenes::signed_in(handle);
    app.demo = false;
    (app, rx)
}

fn drain(rx: &Receiver<Command>) -> Vec<Command> {
    rx.try_iter().collect()
}

#[test]
fn clicking_a_channel_loads_it() {
    let _guard = render_lock();
    let (app, rx) = observed();
    let mut h = harness(app, true);
    h.run_steps(3);
    drain(&rx);
    h.get_by_label("engineering").click();
    h.run_steps(2);
    assert_eq!(h.state().current_channel().as_deref(), Some("C0DEMOENGR"));
    let cmds = drain(&rx);
    assert!(
        cmds.iter().any(
            |c| matches!(c, Command::OpenConversation { channel, .. } if channel == "C0DEMOENGR")
        ),
        "{cmds:?}"
    );
}

#[test]
fn enter_sends_with_mentions_encoded() {
    let _guard = render_lock();
    let (app, rx) = observed();
    let mut h = harness(app, true);
    h.run_steps(3);
    drain(&rx);
    let key = natter::ui::DraftKey {
        team: demo::TEAM.into(),
        channel: demo::LAUNCH.into(),
        thread: None,
    };
    h.state_mut()
        .draft_mut(key.clone())
        .push_str("@mara ship it & celebrate");
    assert!(h.state_mut().send_draft(&key));
    h.run_steps(2);
    let cmds = drain(&rx);
    let sent = cmds
        .iter()
        .find_map(|c| match c {
            Command::Send { text, channel, .. } => Some((text.clone(), channel.clone())),
            _ => None,
        })
        .expect("a send command");
    assert_eq!(sent.0, "<@U0DEMOMARA> ship it &amp; celebrate");
    assert_eq!(sent.1, demo::LAUNCH);
    // The message shows right away, marked as sending.
    let ws = h.state().ws().unwrap();
    let last = ws.view(demo::LAUNCH).unwrap().messages.last().unwrap();
    assert_eq!(last.pending, Some(natter::model::Pending::Sending));
}

#[test]
fn clicking_a_reaction_toggles_it() {
    let _guard = render_lock();
    let (app, rx) = observed();
    let mut h = harness(app, true);
    h.run_steps(4);
    drain(&rx);
    // Robin already reacted :lantern: on the banner message: clicking removes it.
    h.get_by_label(":lantern: 2").click();
    h.run_steps(2);
    let cmds = drain(&rx);
    assert!(
        cmds.iter()
            .any(|c| matches!(c, Command::React { name, add: false, .. } if name == "lantern")),
        "{cmds:?}"
    );
    let ws = h.state().ws().unwrap();
    let m = ws
        .view(demo::LAUNCH)
        .unwrap()
        .messages
        .iter()
        .find(|m| m.ts == demo::THREAD_TS)
        .unwrap();
    assert_eq!(
        m.reactions
            .iter()
            .find(|r| r.name == "lantern")
            .unwrap()
            .count,
        1
    );
}

#[test]
fn thread_summary_opens_the_thread() {
    let _guard = render_lock();
    let (app, rx) = observed();
    let mut h = harness(app, true);
    h.run_steps(4);
    drain(&rx);
    h.get_by_label("View thread (3 replies)").click();
    h.run_steps(2);
    assert_eq!(
        h.state().panel,
        Panel::Thread {
            channel: demo::LAUNCH.into(),
            ts: demo::THREAD_TS.into()
        }
    );
    assert!(drain(&rx)
        .iter()
        .any(|c| matches!(c, Command::OpenThread { ts, .. } if ts == demo::THREAD_TS)));
}

#[test]
fn bot_tokens_are_refused_before_anything_is_sent() {
    let _guard = render_lock();
    let (handle, rx) = backend::detached();
    let app = NatterApp::new(handle, None);
    let mut h = harness(app, true);
    h.run_steps(2);
    h.state_mut().signin.user_token = "xoxb-123-456".into();
    h.state_mut().signin.app_token = "xapp-1-A1-2".into();
    h.run_steps(1);
    h.get_by_label("Connect").click();
    h.run_steps(2);
    assert!(h
        .state()
        .signin
        .error
        .as_deref()
        .unwrap_or("")
        .contains("bot token"));
    assert!(drain(&rx).is_empty());
}

#[test]
fn starring_moves_a_channel_to_starred() {
    let _guard = render_lock();
    let (app, _rx) = observed();
    let mut h = harness(app, true);
    h.run_steps(3);
    h.get_by_label("Star").click();
    h.run_steps(2);
    let ws = h.state().ws().unwrap();
    assert!(
        !ws.starred.contains(demo::LAUNCH),
        "launch-plan was starred; the click unstars it"
    );
    assert!(!ws.sidebar().starred.contains(&demo::LAUNCH.to_string()));
}
