//! The right-hand panel: a thread, search results, or a profile card.

use egui::{RichText, Sense, Stroke, Vec2};

use super::messages::{self, apply_actions, Action, Ctx};
use super::sidebar::presence_dot;
use super::theme::{self, Palette};
use super::{DraftKey, NatterApp, Panel};
use crate::emoji::{self, EmojiRef};
use crate::model::{ts_millis, ConvKind};

pub fn show(app: &mut NatterApp, ui: &mut egui::Ui, pal: &Palette) {
    match app.panel.clone() {
        Panel::None => {}
        Panel::Thread { channel, ts } => thread(app, ui, pal, &channel, &ts),
        Panel::Search => search(app, ui, pal),
        Panel::Profile { user } => profile(app, ui, pal, &user),
    }
}

/// Title row with a close button. Returns true when closed.
fn title(ui: &mut egui::Ui, pal: &Palette, title: &str, sub: Option<&str>) -> bool {
    let mut close = false;
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(16, 12))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(theme::text(title, 16.0, theme::BOLD).color(pal.ink));
                if let Some(s) = sub {
                    ui.label(theme::text(s, 13.0, theme::REGULAR).color(pal.muted));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let b = ui.add(
                        egui::Button::new(RichText::new("✕").size(14.0).color(pal.muted))
                            .frame(false),
                    );
                    b.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::Button, true, "Close panel")
                    });
                    close = b.on_hover_text("Close").clicked();
                });
            });
        });
    let y = ui.cursor().top();
    ui.painter()
        .hline(ui.max_rect().x_range(), y, Stroke::new(1.0, pal.border));
    close
}

fn thread(app: &mut NatterApp, ui: &mut egui::Ui, pal: &Palette, channel: &str, ts: &str) {
    let Some(team) = app.active.clone() else {
        return;
    };
    let sub = app
        .ws()
        .and_then(|w| w.conv(channel).map(|c| (c.kind, w.conversation_label(c))))
        .map(|(k, l)| if k.is_direct() { l } else { format!("#{l}") });
    if title(ui, pal, "Thread", sub.as_deref()) {
        app.panel = Panel::None;
        return;
    }
    let key = DraftKey {
        team,
        channel: channel.to_string(),
        thread: Some(ts.to_string()),
    };
    egui::Panel::bottom("thread-composer")
        .resizable(false)
        .show_separator_line(false)
        .frame(egui::Frame::new().fill(pal.bg).inner_margin(egui::Margin {
            left: 16,
            right: 16,
            top: 4,
            bottom: 16,
        }))
        .show(ui, |ui| messages::composer(app, ui, pal, key, "Reply…"));

    let mut images = std::mem::take(&mut app.images);
    let mut actions = Vec::new();
    let mut editing = app.editing.take();
    if let Some(ws) = app.ws() {
        let msgs = ws.thread(channel, ts).map(|t| t.messages.clone());
        egui::ScrollArea::vertical()
            .id_salt(("thread", channel, ts))
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show(ui, |ui| {
                ui.add_space(theme::S2);
                let Some(msgs) = msgs else {
                    ui.add_space(30.0);
                    ui.vertical_centered(|ui| ui.add(egui::Spinner::new()));
                    return;
                };
                let mut cx = Ctx {
                    ws,
                    pal,
                    time: &app.time,
                    images: &mut images,
                    actions: &mut actions,
                    editing: editing.as_mut(),
                };
                let mut prev: Option<&crate::model::Message> = None;
                for (i, m) in msgs.iter().enumerate() {
                    let grouped = prev.is_some_and(|p| {
                        i > 1
                            && p.user == m.user
                            && ts_millis(&m.ts) - ts_millis(&p.ts) < crate::state::GROUP_WINDOW_MS
                    });
                    messages::message(ui, &mut cx, channel, m, grouped, true);
                    if i == 0 {
                        let n = msgs.len() - 1;
                        ui.horizontal(|ui| {
                            ui.add_space(16.0);
                            let label = format!("{n} {}", if n == 1 { "reply" } else { "replies" });
                            ui.label(theme::text(label, 12.5, theme::MEDIUM).color(pal.muted));
                        });
                        let y = ui.cursor().top();
                        ui.painter().hline(
                            ui.max_rect().x_range().shrink(16.0),
                            y + 2.0,
                            Stroke::new(1.0, pal.border),
                        );
                        ui.add_space(6.0);
                    }
                    prev = Some(m);
                }
                ui.add_space(theme::S2);
            });
    }
    app.images = images;
    if app.editing.is_none() {
        app.editing = editing;
    }
    apply_actions(app, actions);
}

fn search(app: &mut NatterApp, ui: &mut egui::Ui, pal: &Palette) {
    let sub = format!("“{}”", app.search.submitted);
    if title(ui, pal, "Search", Some(&sub)) {
        app.panel = Panel::None;
        return;
    }
    if app.search.loading {
        ui.add_space(30.0);
        ui.vertical_centered(|ui| ui.add(egui::Spinner::new()));
        return;
    }
    let Some(page) = app.search.results.clone() else {
        return;
    };
    let mut images = std::mem::take(&mut app.images);
    let mut actions = Vec::new();
    let mut open = None;
    if let Some(ws) = app.ws() {
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add_space(theme::S2);
                ui.horizontal(|ui| {
                    ui.add_space(16.0);
                    let n = page.total;
                    ui.label(
                        theme::text(
                            format!("{n} {}", if n == 1 { "result" } else { "results" }),
                            12.5,
                            theme::MEDIUM,
                        )
                        .color(pal.muted),
                    );
                });
                if page.matches.is_empty() {
                    ui.add_space(20.0);
                    ui.vertical_centered(|ui| {
                        ui.label(
                            theme::text("No messages match.", 14.0, theme::REGULAR)
                                .color(pal.muted),
                        );
                        ui.label(
                            theme::text(
                                "Try fewer words, or modifiers like in:#channel from:@name",
                                12.5,
                                theme::REGULAR,
                            )
                            .color(pal.faint),
                        );
                    });
                }
                let mut cx = Ctx {
                    ws,
                    pal,
                    time: &app.time,
                    images: &mut images,
                    actions: &mut actions,
                    editing: None,
                };
                for m in &page.matches {
                    let (cid, cname) = m.channel.clone().unwrap_or_default();
                    let place = match ws.conv(&cid) {
                        Some(c) if c.kind == ConvKind::Dm || c.kind == ConvKind::Group => {
                            ws.conversation_label(c)
                        }
                        _ => format!("#{cname}"),
                    };
                    let when = cx.time.day_label(cx.time.day(ts_millis(&m.ts)));
                    let resp = ui
                        .vertical(|ui| {
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                ui.add_space(16.0);
                                ui.label(
                                    theme::text(format!("{place} · {when}"), 12.0, theme::SEMIBOLD)
                                        .color(pal.muted),
                                );
                            });
                            messages::message(ui, &mut cx, &cid, m, false, true);
                        })
                        .response;
                    let click = ui.interact(
                        resp.rect,
                        egui::Id::unique(("search-hit", &m.ts, &cid)),
                        Sense::click(),
                    );
                    if click.clicked() && ws.conv(&cid).is_some() {
                        open = Some(cid.clone());
                    }
                    let y = ui.cursor().top();
                    ui.painter().hline(
                        ui.max_rect().x_range().shrink(16.0),
                        y,
                        Stroke::new(1.0, pal.border),
                    );
                }
                if page.pages > page.page {
                    ui.add_space(8.0);
                    ui.vertical_centered(|ui| {
                        ui.label(
                            theme::text(
                                format!("Page {} of {}", page.page, page.pages),
                                12.0,
                                theme::REGULAR,
                            )
                            .color(pal.faint),
                        );
                    });
                }
            });
    }
    app.images = images;
    // Reactions etc. in search results are read-only; only profile clicks make sense.
    let actions: Vec<Action> = actions
        .into_iter()
        .filter(|a| matches!(a, Action::OpenProfile(_)))
        .collect();
    apply_actions(app, actions);
    if let Some(c) = open {
        app.open_conversation(&c);
    }
}

fn profile(app: &mut NatterApp, ui: &mut egui::Ui, pal: &Palette, user: &str) {
    if title(ui, pal, "Profile", None) {
        app.panel = Panel::None;
        return;
    }
    let mut images = std::mem::take(&mut app.images);
    let mut actions = Vec::new();
    let mut message_dm = None;
    if let Some(ws) = app.ws() {
        let Some(u) = ws.users.get(user).cloned() else {
            ui.add_space(30.0);
            ui.vertical_centered(|ui| ui.add(egui::Spinner::new()));
            app.images = images;
            return;
        };
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                egui::Frame::new()
                    .inner_margin(egui::Margin::same(20))
                    .show(ui, |ui| {
                        let mut cx = Ctx {
                            ws,
                            pal,
                            time: &app.time,
                            images: &mut images,
                            actions: &mut actions,
                            editing: None,
                        };
                        ui.vertical_centered(|ui| {
                            messages::avatar(ui, &mut cx, &u.id, 160.0);
                        });
                        ui.add_space(theme::S3);
                        ui.horizontal(|ui| {
                            ui.label(theme::text(&u.real_name, 21.0, theme::BOLD).color(pal.ink));
                            let (r, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                            presence_dot(ui.painter(), r.center(), 5.5, u.presence, pal, pal.bg);
                        });
                        if !u.title.is_empty() {
                            ui.label(theme::text(&u.title, 14.0, theme::REGULAR).color(pal.muted));
                        }
                        ui.label(
                            theme::text(
                                format!(
                                    "@{}",
                                    if u.display_name.is_empty() {
                                        &u.name
                                    } else {
                                        &u.display_name
                                    }
                                ),
                                13.5,
                                theme::REGULAR,
                            )
                            .color(pal.muted),
                        );
                        if !u.status_text.is_empty() || !u.status_emoji.is_empty() {
                            ui.add_space(theme::S2);
                            egui::Frame::new()
                                .fill(pal.surface)
                                .corner_radius(8)
                                .inner_margin(egui::Margin::symmetric(10, 6))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        let name = u.status_emoji.trim_matches(':');
                                        if !name.is_empty() {
                                            match emoji::resolve(name, &ws.emoji) {
                                                EmojiRef::Unicode(g) => {
                                                    ui.label(RichText::new(g).size(16.0));
                                                }
                                                _ => {
                                                    messages::emoji_inline(ui, &mut cx, name, 16.0);
                                                }
                                            }
                                        }
                                        ui.label(
                                            theme::text(&u.status_text, 13.5, theme::REGULAR)
                                                .color(pal.ink),
                                        );
                                    });
                                });
                        }
                        ui.add_space(theme::S3);
                        let presence = match u.presence {
                            Some(true) => "Active",
                            Some(false) => "Away",
                            None => "Presence unknown",
                        };
                        field(ui, pal, "Presence", presence);
                        if !u.tz_label.is_empty() {
                            field(ui, pal, "Time zone", &u.tz_label);
                        }
                        field(ui, pal, "Member ID", &u.id);
                        ui.add_space(theme::S3);
                        let dm = ws
                            .conversations
                            .iter()
                            .find(|c| c.dm_user.as_deref() == Some(&u.id))
                            .map(|c| c.id.clone());
                        ui.horizontal(|ui| {
                            if let Some(dm) = dm {
                                if ui
                                    .add(
                                        egui::Button::new(
                                            theme::text("Message", 13.5, theme::SEMIBOLD)
                                                .color(pal.accent_ink),
                                        )
                                        .fill(pal.accent),
                                    )
                                    .clicked()
                                {
                                    message_dm = Some(dm);
                                }
                            }
                            if ui.button("Copy member ID").clicked() {
                                ui.ctx().copy_text(u.id.clone());
                            }
                        });
                    });
            });
    }
    app.images = images;
    let _ = actions;
    if let Some(dm) = message_dm {
        app.panel = Panel::None;
        app.open_conversation(&dm);
    }
}

fn field(ui: &mut egui::Ui, pal: &Palette, label: &str, value: &str) {
    ui.add_space(4.0);
    ui.label(theme::text(label, 12.0, theme::SEMIBOLD).color(pal.muted));
    ui.label(theme::text(value, 14.0, theme::REGULAR).color(pal.ink));
}
