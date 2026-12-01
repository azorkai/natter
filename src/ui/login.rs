//! Sign-in: paste tokens of your own Slack app, or "Sign in with Slack" (OAuth + PKCE).

use egui::{Align2, Color32, CornerRadius, FontId, RichText, Stroke, Vec2};

use super::theme::{self, Palette};
use super::{NatterApp, SignInTab};
use crate::backend::Command;
use crate::secrets::validate_pasted;

pub const MANIFEST: &str = include_str!("../../slack-app-manifest.yaml");
pub const SETUP_URL: &str = "https://github.com/azorkai/natter#set-up-your-slack-app";

/// The full-window sign-in screen (no workspace yet).
pub fn full(app: &mut NatterApp, ui: &mut egui::Ui, pal: &Palette) {
    egui::CentralPanel::default()
        .frame(egui::Frame::new().fill(if pal.dark { pal.rail } else { pal.sidebar }))
        .show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                let width = 520.0_f32.min(ui.available_width() - 32.0);
                ui.add_space((ui.available_height() * 0.08).max(24.0));
                ui.vertical_centered(|ui| {
                    mark(ui, 56.0, pal);
                    ui.add_space(theme::S2);
                    ui.label(theme::text("natter", 26.0, theme::BOLD).color(pal.ink));
                    ui.label(theme::text("A lightweight native client for Slack", 14.0, theme::REGULAR).color(pal.muted));
                    ui.add_space(theme::S4);
                    egui::Frame::new()
                        .fill(pal.bg)
                        .stroke(Stroke::new(1.0, pal.border))
                        .corner_radius(12)
                        .inner_margin(egui::Margin::same(24))
                        .show(ui, |ui| {
                            ui.set_width(width);
                            ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                                form(app, ui, pal);
                            });
                        });
                    ui.add_space(theme::S3);
                    ui.label(
                        theme::text("natter is not affiliated with or endorsed by Slack Technologies or Salesforce.", 11.5, theme::REGULAR)
                            .color(pal.faint),
                    );
                });
            });
        });
}

/// The same form over the main window, for adding another workspace.
pub fn overlay(app: &mut NatterApp, ctx: &egui::Context, pal: &Palette) {
    let mut open = true;
    egui::Window::new("Add a workspace")
        .id(egui::Id::unique("add-workspace"))
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .default_width(520.0)
        .open(&mut open)
        .show(ctx, |ui| {
            ui.set_width(520.0);
            form(app, ui, pal);
        });
    if !open {
        if app.signin.busy {
            app.send(Command::CancelOAuth);
        }
        app.signin.open = false;
        app.signin.busy = false;
        app.signin.oauth_url = None;
    }
}

/// The natter mark: a speech bubble made of two offset rounded squares.
pub fn mark(ui: &mut egui::Ui, size: f32, pal: &Palette) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::hover());
    paint_mark(ui.painter(), rect, pal.accent);
}

pub fn paint_mark(p: &egui::Painter, rect: egui::Rect, accent: Color32) {
    let s = rect.width();
    let back = egui::Rect::from_min_size(
        rect.min + Vec2::new(s * 0.30, s * 0.06),
        Vec2::splat(s * 0.62),
    );
    p.rect_filled(
        back,
        CornerRadius::same((s * 0.18) as u8),
        accent.gamma_multiply(0.45),
    );
    let front = egui::Rect::from_min_size(
        rect.min + Vec2::new(s * 0.06, s * 0.24),
        Vec2::splat(s * 0.62),
    );
    p.rect_filled(front, CornerRadius::same((s * 0.18) as u8), accent);
    // Tail of the bubble.
    let tail = vec![
        front.left_bottom() + Vec2::new(s * 0.12, -s * 0.06),
        front.left_bottom() + Vec2::new(s * 0.04, s * 0.14),
        front.left_bottom() + Vec2::new(s * 0.30, -s * 0.06),
    ];
    p.add(egui::Shape::convex_polygon(tail, accent, Stroke::NONE));
    for i in 0..3 {
        let c = front.center() + Vec2::new((i as f32 - 1.0) * s * 0.15, 0.0);
        p.circle_filled(c, s * 0.045, Color32::from_rgb(0x1a, 0x14, 0x0a));
    }
}

fn form(app: &mut NatterApp, ui: &mut egui::Ui, pal: &Palette) {
    ui.spacing_mut().item_spacing.y = 8.0;
    ui.horizontal(|ui| {
        for (tab, label) in [
            (SignInTab::Tokens, "Paste tokens"),
            (SignInTab::OAuth, "Sign in with Slack"),
        ] {
            let sel = app.signin.tab == tab;
            let t = theme::text(
                label,
                14.0,
                if sel { theme::SEMIBOLD } else { theme::REGULAR },
            )
            .color(if sel { pal.ink } else { pal.muted });
            let resp = ui.add(egui::Button::new(t).frame(false));
            if sel {
                let r = resp.rect;
                ui.painter()
                    .hline(r.x_range(), r.bottom() + 2.0, Stroke::new(2.0, pal.accent));
            }
            if resp.clicked() && !app.signin.busy {
                app.signin.tab = tab;
                app.signin.error = None;
            }
            ui.add_space(theme::S3);
        }
    });
    ui.add_space(theme::S1);
    match app.signin.tab {
        SignInTab::Tokens => tokens_tab(app, ui, pal),
        SignInTab::OAuth => oauth_tab(app, ui, pal),
    }
    if let Some(err) = &app.signin.error {
        ui.add_space(theme::S1);
        ui.label(theme::text(err, 13.0, theme::MEDIUM).color(pal.danger));
    }
    ui.add_space(theme::S2);
    ui.separator();
    ui.label(
        theme::text(
            "First time? Create your Slack app from natter's manifest, then install it.",
            12.5,
            theme::REGULAR,
        )
        .color(pal.muted),
    );
    ui.horizontal(|ui| {
        if ui.small_button("Copy manifest").clicked() {
            ui.ctx().copy_text(MANIFEST.to_string());
        }
        ui.hyperlink_to(theme::text("Setup guide", 12.5, theme::MEDIUM), SETUP_URL);
    });
}

fn secret_field(ui: &mut egui::Ui, label: &str, hint: &str, value: &mut String, id: &str) {
    ui.label(theme::text(label, 13.0, theme::SEMIBOLD));
    ui.add(
        egui::TextEdit::singleline(value)
            .id(egui::Id::unique(id))
            .password(true)
            .hint_text(hint)
            .font(FontId::monospace(13.0))
            .desired_width(f32::INFINITY)
            .margin(egui::Margin::symmetric(10, 7)),
    );
}

fn primary(ui: &mut egui::Ui, pal: &Palette, label: &str, enabled: bool) -> bool {
    let b = egui::Button::new(theme::text(label, 14.0, theme::SEMIBOLD).color(pal.accent_ink))
        .fill(pal.accent)
        .corner_radius(8)
        .min_size(Vec2::new(ui.available_width(), 36.0));
    ui.add_enabled(enabled, b).clicked()
}

fn tokens_tab(app: &mut NatterApp, ui: &mut egui::Ui, pal: &Palette) {
    ui.label(
        theme::text(
            "Paste the two tokens of your own Slack app. They are stored in your operating system's credential store, never in a file.",
            13.0,
            theme::REGULAR,
        )
        .color(pal.muted),
    );
    secret_field(
        ui,
        "User OAuth Token",
        "xoxp-…",
        &mut app.signin.user_token,
        "user-token",
    );
    secret_field(
        ui,
        "App-Level Token (Socket Mode)",
        "xapp-…",
        &mut app.signin.app_token,
        "app-token",
    );
    ui.add_space(theme::S1);
    let busy = app.signin.busy;
    let filled =
        !app.signin.user_token.trim().is_empty() && !app.signin.app_token.trim().is_empty();
    if busy {
        ui.horizontal(|ui| {
            ui.add(egui::Spinner::new());
            ui.label(
                theme::text("Checking the token with Slack…", 13.0, theme::REGULAR)
                    .color(pal.muted),
            );
        });
    } else if primary(ui, pal, "Connect", filled) {
        match validate_pasted(&app.signin.user_token, &app.signin.app_token) {
            Ok(()) => {
                app.signin.busy = true;
                app.signin.error = None;
                let (user_token, app_token) = (
                    app.signin.user_token.trim().to_string(),
                    app.signin.app_token.trim().to_string(),
                );
                app.send(Command::AddTokens {
                    user_token,
                    app_token,
                });
            }
            Err(e) => app.signin.error = Some(e),
        }
    }
}

fn oauth_tab(app: &mut NatterApp, ui: &mut egui::Ui, pal: &Palette) {
    ui.label(
        theme::text(
            "Opens Slack in your browser to approve your app (OAuth with PKCE, no client secret). Socket Mode still needs the app-level token.",
            13.0,
            theme::REGULAR,
        )
        .color(pal.muted),
    );
    ui.label(theme::text("Client ID", 13.0, theme::SEMIBOLD));
    ui.add(
        egui::TextEdit::singleline(&mut app.signin.client_id)
            .id(egui::Id::unique("client-id"))
            .hint_text("1234567890.1234567890")
            .font(FontId::monospace(13.0))
            .desired_width(f32::INFINITY)
            .margin(egui::Margin::symmetric(10, 7)),
    );
    secret_field(
        ui,
        "App-Level Token (Socket Mode)",
        "xapp-…",
        &mut app.signin.app_token,
        "app-token-oauth",
    );
    ui.add_space(theme::S1);
    if app.signin.busy {
        ui.horizontal(|ui| {
            ui.add(egui::Spinner::new());
            ui.label(
                theme::text(
                    "Waiting for you to approve in the browser…",
                    13.0,
                    theme::REGULAR,
                )
                .color(pal.muted),
            );
        });
        ui.horizontal(|ui| {
            if let Some(url) = app.signin.oauth_url.clone() {
                if ui.button("Open the page again").clicked() {
                    ui.ctx().open_url(egui::OpenUrl::new_tab(url));
                }
            }
            if ui.button("Cancel").clicked() {
                app.send(Command::CancelOAuth);
                app.signin.busy = false;
                app.signin.oauth_url = None;
            }
        });
        return;
    }
    let ready =
        !app.signin.client_id.trim().is_empty() && app.signin.app_token.trim().starts_with("xapp-");
    if primary(ui, pal, "Open Slack sign-in", ready) {
        app.signin.busy = true;
        app.signin.error = None;
        let client_id = app.signin.client_id.trim().to_string();
        app.config.client_id = Some(client_id.clone());
        let app_token = app.signin.app_token.trim().to_string();
        app.send(Command::StartOAuth {
            client_id,
            app_token,
        });
    }
    ui.label(
        RichText::new(format!(
            "Redirect URL in your app: {}",
            crate::slack::oauth::redirect_uri()
        ))
        .size(11.5)
        .color(pal.faint),
    );
}
