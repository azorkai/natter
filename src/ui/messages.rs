//! The conversation view: header, message list, composer; and the message renderer shared
//! with the thread and search panels.

use egui::{Align2, Color32, CornerRadius, FontId, Pos2, Rect, RichText, Sense, Stroke, Vec2};

use super::sidebar::presence_dot;
use super::theme::{self, Palette};
use super::{DraftKey, Editing, NatterApp, PickerTarget, TimeFmt};
use crate::emoji::{self, EmojiRef};
use crate::images::ImageCache;
use crate::model::{ts_millis, ConvKind, FileRef, Message, Pending};
use crate::mrkdwn::{Block, Inline, Style};
use crate::state::{rows, Row, Workspace};

/// What a click inside a message asks for. Collected while drawing, applied afterwards.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    OpenThread {
        channel: String,
        ts: String,
    },
    OpenProfile(String),
    OpenChannel(String),
    ToggleReaction {
        channel: String,
        ts: String,
        name: String,
    },
    Picker {
        channel: String,
        ts: String,
    },
    Edit {
        channel: String,
        ts: String,
    },
    Delete {
        channel: String,
        ts: String,
    },
    Retry {
        channel: String,
        thread: Option<String>,
        local: String,
    },
    Discard {
        channel: String,
        thread: Option<String>,
        local: String,
    },
    SaveEdit,
    CancelEdit,
    CopyText(String),
}

/// Everything the renderer reads.
pub struct Ctx<'a> {
    pub ws: &'a Workspace,
    pub pal: &'a Palette,
    pub time: &'a TimeFmt,
    pub images: &'a mut ImageCache,
    pub actions: &'a mut Vec<Action>,
    pub editing: Option<&'a mut Editing>,
}

pub fn apply_actions(app: &mut NatterApp, actions: Vec<Action>) {
    for a in actions {
        match a {
            Action::OpenThread { channel, ts } => app.open_thread(&channel, &ts),
            Action::OpenProfile(u) => app.open_profile(&u),
            Action::OpenChannel(c) => {
                if app.ws().is_some_and(|w| w.conv(&c).is_some()) {
                    app.open_conversation(&c);
                }
            }
            Action::ToggleReaction { channel, ts, name } => {
                app.toggle_reaction(&channel, &ts, &name)
            }
            Action::Picker { channel, ts } => {
                app.picker_query.clear();
                app.picker = Some(PickerTarget::Reaction { channel, ts });
            }
            Action::Edit { channel, ts } => app.start_edit(&channel, &ts),
            Action::Delete { channel, ts } => app.delete_message(&channel, &ts),
            Action::Retry {
                channel,
                thread,
                local,
            } => app.retry_send(&channel, thread.as_deref(), &local),
            Action::Discard {
                channel,
                thread,
                local,
            } => {
                if let Some(ws) = app.ws_mut() {
                    ws.discard_local(&channel, thread.as_deref(), &local);
                }
            }
            Action::SaveEdit => app.finish_edit(true),
            Action::CancelEdit => app.finish_edit(false),
            Action::CopyText(text) => app.copy_text = Some(text),
        }
    }
}

/// The central column.
pub fn channel(app: &mut NatterApp, ui: &mut egui::Ui, pal: &Palette) {
    let (Some(team), Some(channel)) = (app.active.clone(), app.current_channel()) else {
        ui.centered_and_justified(|ui| {
            let loading = app.ws().is_some_and(|w| w.conversations.is_empty());
            if loading {
                ui.add(egui::Spinner::new().size(24.0));
            } else {
                ui.label(theme::text("Pick a conversation", 15.0, theme::REGULAR).color(pal.muted));
            }
        });
        return;
    };
    header(app, ui, pal, &channel);
    let key = DraftKey {
        team,
        channel: channel.clone(),
        thread: None,
    };
    let placeholder = app
        .ws()
        .and_then(|w| w.conv(&channel).map(|c| (c.kind, w.conversation_label(c))))
        .map(|(k, l)| match k {
            ConvKind::Channel | ConvKind::Private => format!("Message #{l}"),
            _ => format!("Message {l}"),
        })
        .unwrap_or_default();
    egui::Panel::bottom("composer")
        .resizable(false)
        .show_separator_line(false)
        .frame(egui::Frame::new().fill(pal.bg).inner_margin(egui::Margin {
            left: 20,
            right: 20,
            top: 4,
            bottom: 16,
        }))
        .show(ui, |ui| composer(app, ui, pal, key, &placeholder));
    egui::CentralPanel::default()
        .frame(egui::Frame::new().fill(pal.bg))
        .show(ui, |ui| {
            // The header's bottom edge, drawn here so the list's background can't cover it.
            let r = ui.max_rect();
            ui.painter()
                .hline(r.x_range(), r.top() + 0.5, Stroke::new(1.0, pal.border));
            list(app, ui, pal, &channel)
        });
}

fn header(app: &mut NatterApp, ui: &mut egui::Ui, pal: &Palette, channel: &str) {
    let Some(ws) = app.ws() else { return };
    let Some(conv) = ws.conv(channel).cloned() else {
        return;
    };
    let label = ws.conversation_label(&conv);
    let starred = ws.starred.contains(channel);
    let presence = conv
        .dm_user
        .as_ref()
        .and_then(|u| ws.users.get(u))
        .and_then(|u| u.presence);
    let status = conv
        .dm_user
        .as_ref()
        .and_then(|u| ws.users.get(u))
        .map(|u| (u.status_emoji.clone(), u.status_text.clone()));
    let mut toggle = false;
    let mut profile = None;
    egui::Panel::top("header")
        .resizable(false)
        .show_separator_line(false)
        .frame(
            egui::Frame::new()
                .fill(pal.bg)
                .inner_margin(egui::Margin::symmetric(20, 10)),
        )
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let title = match conv.kind {
                    ConvKind::Channel => format!("# {label}"),
                    ConvKind::Private => format!("🔒 {label}"),
                    _ => label.clone(),
                };
                if conv.kind == ConvKind::Dm {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
                    presence_dot(ui.painter(), r.center(), 5.0, presence, pal, pal.bg);
                }
                let resp = ui.add(
                    egui::Label::new(theme::text(title, 17.0, theme::BOLD).color(pal.ink))
                        .sense(Sense::click()),
                );
                if conv.kind == ConvKind::Dm && resp.clicked() {
                    profile = conv.dm_user.clone();
                }
                let star = if starred { "★" } else { "☆" };
                let star_resp = ui
                    .add(
                        egui::Button::new(RichText::new(star).size(16.0).color(if starred {
                            pal.accent
                        } else {
                            pal.muted
                        }))
                        .frame(false),
                    )
                    .on_hover_text(if starred {
                        "Remove from Starred"
                    } else {
                        "Star this conversation"
                    });
                star_resp
                    .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Star"));
                if star_resp.clicked() {
                    toggle = true;
                }
                if let Some((e, t)) = &status {
                    if !t.is_empty() || !e.is_empty() {
                        let e = e.trim_matches(':');
                        let glyph = match emoji::resolve(e, &ws.emoji) {
                            EmojiRef::Unicode(u) => u,
                            _ => String::new(),
                        };
                        ui.label(
                            theme::text(format!("{glyph} {t}"), 13.0, theme::REGULAR)
                                .color(pal.muted),
                        );
                    }
                }
                if conv.members > 0 && !conv.kind.is_direct() {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            theme::text(format!("{} members", conv.members), 12.5, theme::REGULAR)
                                .color(pal.muted),
                        );
                    });
                }
            });
            let topic = if conv.topic.is_empty() {
                conv.purpose.clone()
            } else {
                conv.topic.clone()
            };
            if !topic.is_empty() {
                ui.add(
                    egui::Label::new(theme::text(topic, 13.0, theme::REGULAR).color(pal.muted))
                        .truncate(),
                );
            }
        });
    if toggle {
        app.toggle_star(channel);
    }
    if let Some(u) = profile {
        app.open_profile(&u);
    }
}

fn list(app: &mut NatterApp, ui: &mut egui::Ui, pal: &Palette, channel: &str) {
    let mut images = std::mem::take(&mut app.images);
    let mut actions = Vec::new();
    let mut editing = app.editing.take();
    if std::mem::replace(&mut app.stick_bottom, false) {
        // Keep jumping to the end for a few frames: text and images settle their sizes over
        // the first frames, and egui's own stick-to-bottom only engages once we're there.
        app.stick_frames = 6;
    }
    let stick = app.stick_frames > 0;
    if stick {
        app.stick_frames -= 1;
        ui.ctx().request_repaint();
    }
    let prepend_fix = app.prepend_fix.take();
    let mut load_older = None;
    let mut measured = None;
    if let Some(ws) = app.ws() {
        let view = ws.view(channel);
        let mut area = egui::ScrollArea::vertical()
            .id_salt(("messages", channel))
            .auto_shrink([false, false])
            .stick_to_bottom(true);
        if let Some(offset) = prepend_fix {
            area = area.vertical_scroll_offset(offset);
        }
        let out = area.show(ui, |ui| {
            ui.add_space(theme::S2);
            match view {
                None => {
                    ui.add_space(40.0);
                    ui.vertical_centered(|ui| ui.add(egui::Spinner::new().size(22.0)));
                }
                Some(v) => {
                    if v.next_cursor.is_some() {
                        ui.vertical_centered(|ui| {
                            if v.loading_older {
                                ui.add(egui::Spinner::new().size(18.0));
                            } else if ui.small_button("Load older messages").clicked() {
                                load_older = v.next_cursor.clone();
                            }
                        });
                    } else if v.loaded {
                        intro(ui, ws, channel, pal);
                    }
                    let time = app.time;
                    let day_of = |ms: i64| time.day(ms);
                    let mut cx = Ctx {
                        ws,
                        pal,
                        time: &app.time,
                        images: &mut images,
                        actions: &mut actions,
                        editing: editing.as_mut(),
                    };
                    for row in rows(&v.messages, &day_of) {
                        match row {
                            Row::Day(y, m, d) => day_separator(ui, &cx, (y, m, d)),
                            Row::Message { index, grouped } => {
                                message(ui, &mut cx, channel, &v.messages[index], grouped, false);
                            }
                        }
                    }
                }
            }
            ui.add_space(theme::S3);
            if stick {
                // Just sent or switched: jump to the newest message.
                ui.scroll_to_cursor_animation(
                    Some(egui::Align::BOTTOM),
                    egui::style::ScrollAnimation::none(),
                );
            }
        });
        // Scrolled to the top with more history available: fetch it.
        if out.state.clamped_offset().y < 40.0 && out.content_size.y > out.inner_rect.height() {
            if let Some(v) = view {
                if !v.loading_older && load_older.is_none() {
                    load_older = v.next_cursor.clone();
                }
            }
        }
        measured = Some((out.content_size.y, out.state.clamped_offset().y));
    }
    if let Some((height, offset)) = measured {
        if let Some((old_height, old_offset)) = app.prepend_pending.take() {
            // Older messages were added above: keep the same messages in view.
            if height > old_height {
                app.prepend_fix = Some(old_offset + height - old_height);
                ui.ctx().request_repaint();
            }
        }
        app.last_content_height = height;
        app.last_offset = offset;
    }
    app.images = images;
    if app.editing.is_none() {
        app.editing = editing;
    }
    if let Some(cursor) = load_older {
        app.load_older(channel, cursor);
    }
    apply_actions(app, actions);
}

fn intro(ui: &mut egui::Ui, ws: &Workspace, channel: &str, pal: &Palette) {
    let Some(c) = ws.conv(channel) else { return };
    let label = ws.conversation_label(c);
    ui.add_space(theme::S4);
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(20, 8))
        .show(ui, |ui| {
            let (title, sub) = match c.kind {
                ConvKind::Channel | ConvKind::Private => (
                    format!("#{label}"),
                    format!("This is the very beginning of #{label}."),
                ),
                _ => (
                    label.clone(),
                    format!("This is the very beginning of your conversation with {label}."),
                ),
            };
            ui.label(theme::text(title, 22.0, theme::BOLD).color(pal.ink));
            ui.label(theme::text(sub, 14.0, theme::REGULAR).color(pal.muted));
        });
    ui.add_space(theme::S2);
}

fn day_separator(ui: &mut egui::Ui, cx: &Ctx, day: (i32, u32, u32)) {
    let pal = cx.pal;
    ui.add_space(theme::S2);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 26.0), Sense::hover());
    let p = ui.painter();
    p.hline(
        rect.x_range().shrink(20.0),
        rect.center().y,
        Stroke::new(1.0, pal.border),
    );
    let text = cx.time.day_label(day);
    let galley = ui
        .painter()
        .layout_no_wrap(text, FontId::proportional(12.5), pal.ink);
    let pill = Rect::from_center_size(rect.center(), galley.size() + Vec2::new(24.0, 8.0));
    p.rect(
        pill,
        CornerRadius::same(13),
        pal.bg,
        Stroke::new(1.0, pal.border),
        egui::StrokeKind::Inside,
    );
    p.galley(pill.center() - galley.size() / 2.0, galley, pal.ink);
    ui.add_space(theme::S1);
}

/// An avatar: the profile photo when loaded, initials otherwise.
pub fn avatar(ui: &mut egui::Ui, cx: &mut Ctx, user: &str, size: f32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let u = cx.ws.users.get(user);
    let url = u
        .map(|u| {
            if size > 72.0 {
                u.avatar_big.clone()
            } else {
                u.avatar.clone()
            }
        })
        .unwrap_or_default();
    let radius = CornerRadius::same((size * 0.22) as u8);
    if let Some(tex) = cx.images.get(&url, if size > 72.0 { 192 } else { 72 }) {
        egui::Image::from_texture(&tex)
            .corner_radius(radius)
            .paint_at(ui, rect);
    } else {
        let name = u
            .map(|u| u.label().to_string())
            .unwrap_or_else(|| user.to_string());
        let p = ui.painter();
        p.rect_filled(rect, radius, theme::avatar_color(user));
        p.text(
            rect.center(),
            Align2::CENTER_CENTER,
            theme::initials(&name),
            FontId::proportional(size * 0.4),
            Color32::WHITE,
        );
    }
    resp
}

/// One message. `grouped`: same author as the one above, so no avatar or name.
pub fn message(
    ui: &mut egui::Ui,
    cx: &mut Ctx,
    channel: &str,
    m: &Message,
    grouped: bool,
    in_thread: bool,
) {
    let pal = *cx.pal;
    let ms = ts_millis(&m.ts);
    let me = cx.ws.info.user_id.clone();
    let mine = m.user == me;
    let full_width = ui.available_width();
    // Paint the hover background behind the row once its height is known.
    let bg_idx = ui.painter().add(egui::Shape::Noop);
    let top = ui.cursor().top();
    if !grouped {
        ui.add_space(6.0);
    }
    let is_editing = cx
        .editing
        .as_ref()
        .is_some_and(|e| e.ts == m.ts && e.channel == channel);
    let row = ui.horizontal_top(|ui| {
        ui.add_space(16.0);
        if grouped || m.is_notice() {
            let (r, _) = ui.allocate_exact_size(Vec2::new(theme::AVATAR, 18.0), Sense::hover());
            let hovered = ui.rect_contains_pointer(Rect::from_min_size(
                Pos2::new(r.left(), top),
                Vec2::new(full_width, 40.0),
            ));
            if hovered && !m.is_notice() && m.pending.is_none() {
                ui.painter().text(
                    Pos2::new(r.right() - 2.0, r.top() + 2.0),
                    Align2::RIGHT_TOP,
                    cx.time.clock(ms),
                    FontId::proportional(10.5),
                    pal.faint,
                );
            }
        } else {
            let resp = avatar(ui, cx, &m.user, theme::AVATAR);
            if resp.clicked() && cx.ws.users.contains_key(&m.user) {
                cx.actions.push(Action::OpenProfile(m.user.clone()));
            }
        }
        ui.add_space(theme::S2);
        ui.vertical(|ui| {
            ui.set_max_width(full_width - theme::GUTTER - 36.0);
            ui.spacing_mut().item_spacing.y = 3.0;
            if m.is_notice() {
                let who = cx.ws.author_label(m);
                let text = crate::mrkdwn::plain_text(&m.blocks, &|i| cx.ws.inline_name(i));
                ui.label(
                    theme::text(
                        if text.is_empty() { who } else { text },
                        13.0,
                        theme::REGULAR,
                    )
                    .color(pal.muted)
                    .italics(),
                );
                return;
            }
            if !grouped {
                ui.horizontal(|ui| {
                    let name = cx.ws.author_label(m);
                    let resp = ui.add(
                        egui::Label::new(theme::text(name, 14.5, theme::BOLD).color(pal.ink))
                            .sense(Sense::click()),
                    );
                    if resp.clicked() && cx.ws.users.contains_key(&m.user) {
                        cx.actions.push(Action::OpenProfile(m.user.clone()));
                    }
                    if m.bot_name.is_some() && !cx.ws.users.contains_key(&m.user) {
                        app_tag(ui, &pal);
                    }
                    if let Some(u) = cx.ws.users.get(&m.user) {
                        if !u.status_emoji.is_empty() {
                            emoji_inline(ui, cx, u.status_emoji.trim_matches(':'), 14.0);
                        }
                    }
                    if m.pending.is_none() {
                        ui.label(
                            theme::text(cx.time.clock(ms), 12.0, theme::REGULAR).color(pal.muted),
                        )
                        .on_hover_text(cx.time.full(ms));
                    }
                });
            }
            if is_editing {
                edit_box(ui, cx, &pal);
            } else {
                let dim = m.pending == Some(Pending::Sending);
                ui.scope(|ui| {
                    if dim {
                        ui.set_opacity(0.55);
                    }
                    blocks(ui, cx, &m.blocks);
                });
                if m.edited {
                    ui.label(theme::text("(edited)", 11.5, theme::REGULAR).color(pal.faint));
                }
            }
            for f in &m.files {
                file(ui, cx, f);
            }
            if !m.reactions.is_empty() {
                reactions(ui, cx, channel, m);
            }
            if !in_thread && m.reply_count > 0 {
                thread_summary(ui, cx, channel, m);
            }
            if let Some(Pending::Failed(err)) = &m.pending {
                let thread = m.thread_ts.clone();
                ui.horizontal(|ui| {
                    ui.label(
                        theme::text(format!("Not sent: {err}"), 12.5, theme::MEDIUM)
                            .color(pal.danger),
                    );
                    if ui.small_button("Retry").clicked() {
                        cx.actions.push(Action::Retry {
                            channel: channel.to_string(),
                            thread: thread.clone(),
                            local: m.ts.clone(),
                        });
                    }
                    if ui.small_button("Discard").clicked() {
                        cx.actions.push(Action::Discard {
                            channel: channel.to_string(),
                            thread,
                            local: m.ts.clone(),
                        });
                    }
                });
            }
        });
    });
    ui.add_space(4.0);
    let rect = Rect::from_min_max(
        Pos2::new(ui.max_rect().left(), top),
        Pos2::new(ui.max_rect().right(), row.response.rect.bottom() + 4.0),
    );
    let hovered =
        ui.rect_contains_pointer(rect) && !m.is_notice() && m.pending.is_none() && !is_editing;
    if hovered {
        ui.painter().set(
            bg_idx,
            egui::Shape::rect_filled(rect, CornerRadius::ZERO, pal.hover),
        );
        hover_actions(ui, cx, channel, m, mine, in_thread, rect);
    }
}

fn app_tag(ui: &mut egui::Ui, pal: &Palette) {
    egui::Frame::new()
        .fill(pal.surface)
        .corner_radius(3)
        .inner_margin(egui::Margin::symmetric(4, 1))
        .show(ui, |ui| {
            ui.label(theme::text("APP", 10.0, theme::BOLD).color(pal.muted))
        });
}

fn hover_actions(
    ui: &mut egui::Ui,
    cx: &mut Ctx,
    channel: &str,
    m: &Message,
    mine: bool,
    in_thread: bool,
    rect: Rect,
) {
    let pal = cx.pal;
    let mut buttons: Vec<(&str, &str, Action)> = vec![(
        "☺",
        "Add reaction",
        Action::Picker {
            channel: channel.to_string(),
            ts: m.ts.clone(),
        },
    )];
    if !in_thread && !m.is_thread_reply() {
        buttons.push((
            "💬",
            "Reply in thread",
            Action::OpenThread {
                channel: channel.to_string(),
                ts: m.ts.clone(),
            },
        ));
    }
    let ws = cx.ws;
    let text = crate::compose::decode_for_edit(
        &m.text,
        &|id| ws.users.get(id).map(|u| u.name.clone()),
        &|id| ws.conv(id).map(|c| c.name.clone()),
    );
    buttons.push(("⎘", "Copy text", Action::CopyText(text)));
    if mine {
        buttons.push((
            "✏",
            "Edit message",
            Action::Edit {
                channel: channel.to_string(),
                ts: m.ts.clone(),
            },
        ));
        buttons.push((
            "🗑",
            "Delete message",
            Action::Delete {
                channel: channel.to_string(),
                ts: m.ts.clone(),
            },
        ));
    }
    let w = 32.0 * buttons.len() as f32 + 8.0;
    let bar = Rect::from_min_size(
        Pos2::new(rect.right() - w - 16.0, rect.top() - 12.0),
        Vec2::new(w, 32.0),
    );
    let bar = bar.translate(Vec2::new(0.0, (rect.top() + 2.0 - bar.top()).max(0.0)));
    egui::Area::new(ui.scope_id().with(("hover-bar", &m.ts)))
        .fixed_pos(bar.min)
        .order(egui::Order::Foreground)
        .show(ui.ctx(), |ui| {
            egui::Frame::new()
                .fill(pal.bg)
                .stroke(Stroke::new(1.0, pal.border))
                .corner_radius(8)
                .inner_margin(egui::Margin::same(3))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        for (glyph, tip, action) in buttons {
                            let b =
                                egui::Button::new(RichText::new(glyph).size(15.0).color(pal.muted))
                                    .frame(false)
                                    .min_size(Vec2::splat(28.0));
                            let resp = ui.add(b).on_hover_text(tip);
                            resp.widget_info(|| {
                                egui::WidgetInfo::labeled(egui::Role::Button, true, tip)
                            });
                            if resp.clicked() {
                                cx.actions.push(action);
                            }
                        }
                    });
                });
        });
}

fn edit_box(ui: &mut egui::Ui, cx: &mut Ctx, pal: &Palette) {
    let Some(edit) = cx.editing.as_mut() else {
        return;
    };
    let id = egui::Id::unique(("edit", &edit.ts));
    let enter = ui.memory(|m| m.has_focus(id))
        && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
    let esc = ui.memory(|m| m.has_focus(id))
        && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    egui::Frame::new()
        .stroke(Stroke::new(1.0, pal.accent))
        .corner_radius(8)
        .inner_margin(egui::Margin::same(8))
        .show(ui, |ui| {
            let resp = ui.add(
                egui::TextEdit::multiline(&mut edit.text)
                    .id(id)
                    .frame(egui::Frame::NONE)
                    .desired_rows(1)
                    .desired_width(f32::INFINITY)
                    .font(FontId::proportional(14.5)),
            );
            if !resp.has_focus() && !enter && !esc {
                resp.request_focus();
            }
        });
    ui.horizontal(|ui| {
        if ui.button("Cancel").clicked() || esc {
            cx.actions.push(Action::CancelEdit);
        }
        if ui
            .add(egui::Button::new(RichText::new("Save").color(pal.accent_ink)).fill(pal.accent))
            .clicked()
            || enter
        {
            cx.actions.push(Action::SaveEdit);
        }
        ui.label(
            theme::text("Enter to save, Esc to cancel", 11.5, theme::REGULAR).color(pal.faint),
        );
    });
}

fn thread_summary(ui: &mut egui::Ui, cx: &mut Ctx, channel: &str, m: &Message) {
    let pal = *cx.pal;
    let resp = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for u in m.reply_users.iter().take(4) {
                avatar(ui, cx, u, 22.0);
            }
            ui.add_space(4.0);
            let n = m.reply_count;
            ui.label(
                theme::text(
                    format!("{n} {}", if n == 1 { "reply" } else { "replies" }),
                    13.0,
                    theme::BOLD,
                )
                .color(pal.link),
            );
            if let Some(last) = &m.latest_reply {
                ui.label(
                    theme::text(
                        format!("Last reply {}", cx.time.ago(ts_millis(last))),
                        12.5,
                        theme::REGULAR,
                    )
                    .color(pal.muted),
                );
            }
        })
        .response;
    let resp = ui.interact(
        resp.rect,
        egui::Id::unique(("thread-summary", &m.ts)),
        Sense::click(),
    );
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::Button,
            true,
            format!("View thread ({} replies)", m.reply_count),
        )
    });
    if resp.hovered() {
        ui.painter().rect_stroke(
            resp.rect.expand(3.0),
            CornerRadius::same(6),
            Stroke::new(1.0, pal.border),
            egui::StrokeKind::Outside,
        );
    }
    if resp.clicked() {
        cx.actions.push(Action::OpenThread {
            channel: channel.to_string(),
            ts: m.ts.clone(),
        });
    }
}

fn reactions(ui: &mut egui::Ui, cx: &mut Ctx, channel: &str, m: &Message) {
    let pal = *cx.pal;
    let me = cx.ws.info.user_id.clone();
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
        for r in &m.reactions {
            let mine = r.users.contains(&me);
            let inner = egui::Frame::new()
                .fill(if mine {
                    pal.reaction_mine
                } else {
                    pal.reaction
                })
                .stroke(Stroke::new(1.0, if mine { pal.accent } else { pal.border }))
                .corner_radius(12)
                .inner_margin(egui::Margin::symmetric(7, 2))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    ui.horizontal(|ui| {
                        emoji_inline(ui, cx, &r.name, 15.0);
                        ui.label(
                            theme::text(r.count.to_string(), 12.5, theme::SEMIBOLD)
                                .color(if mine { pal.accent } else { pal.muted }),
                        );
                    });
                })
                .response;
            let resp = ui.interact(
                inner.rect,
                ui.scope_id().with(("reaction", &m.ts, &r.name)),
                Sense::click(),
            );
            resp.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::Role::Button,
                    true,
                    mine,
                    format!(":{}: {}", r.name, r.count),
                )
            });
            let names: Vec<String> = r
                .users
                .iter()
                .take(6)
                .map(|u| {
                    if *u == me {
                        "You".to_string()
                    } else {
                        cx.ws.user_label(u)
                    }
                })
                .collect();
            let more = r.count as usize - names.len().min(r.count as usize);
            let who = if more > 0 {
                format!("{} and {more} others", names.join(", "))
            } else {
                names.join(", ")
            };
            let resp = resp.on_hover_text(format!("{who} reacted with :{}:", r.name));
            if resp.clicked() {
                cx.actions.push(Action::ToggleReaction {
                    channel: channel.to_string(),
                    ts: m.ts.clone(),
                    name: r.name.clone(),
                });
            }
        }
        let add = ui
            .add(
                egui::Button::new(RichText::new("☺+").size(13.0).color(pal.muted))
                    .corner_radius(12)
                    .min_size(Vec2::new(34.0, 24.0)),
            )
            .on_hover_text("Add reaction");
        if add.clicked() {
            cx.actions.push(Action::Picker {
                channel: channel.to_string(),
                ts: m.ts.clone(),
            });
        }
    });
}

fn human_size(n: u64) -> String {
    match n {
        n if n >= 1 << 20 => format!("{:.1} MB", n as f64 / (1 << 20) as f64),
        n if n >= 1 << 10 => format!("{} KB", n / (1 << 10)),
        n => format!("{n} B"),
    }
}

fn file(ui: &mut egui::Ui, cx: &mut Ctx, f: &FileRef) {
    let pal = *cx.pal;
    if f.tombstone {
        ui.label(
            theme::text("This file was deleted.", 13.0, theme::REGULAR)
                .color(pal.muted)
                .italics(),
        );
        return;
    }
    let link = if f.permalink.is_empty() {
        f.url.clone()
    } else {
        f.permalink.clone()
    };
    if let Some(thumb) = &f.thumb {
        let max = Vec2::new(360.0_f32.min(ui.available_width() - 8.0).max(80.0), 240.0);
        let size = f
            .thumb_size
            .map(|(w, h)| {
                let s = (max.x / w as f32).min(max.y / h as f32).min(1.0);
                Vec2::new(w as f32 * s, h as f32 * s)
            })
            .unwrap_or(Vec2::new(240.0, 160.0));
        match cx.images.get(thumb, 720) {
            Some(tex) => {
                let resp = ui
                    .add(
                        egui::Image::from_texture(&tex)
                            .fit_to_exact_size(size)
                            .corner_radius(8)
                            .sense(Sense::click()),
                    )
                    .on_hover_text(&f.title);
                if resp.clicked() && !link.starts_with("demo://") {
                    ui.ctx().open_url(egui::OpenUrl::new_tab(&link));
                }
            }
            None => {
                let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                ui.painter()
                    .rect_filled(rect, CornerRadius::same(8), pal.surface);
                let text = if cx.images.failed(thumb) {
                    "Preview unavailable"
                } else {
                    "Loading…"
                };
                ui.painter().text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    text,
                    FontId::proportional(12.0),
                    pal.muted,
                );
            }
        }
        return;
    }
    let ext = f.name.rsplit('.').next().unwrap_or("").to_uppercase();
    let resp = egui::Frame::new()
        .stroke(Stroke::new(1.0, pal.border))
        .corner_radius(8)
        .inner_margin(egui::Margin::same(8))
        .show(ui, |ui| {
            ui.set_max_width(360.0);
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::hover());
                ui.painter()
                    .rect_filled(r, CornerRadius::same(6), theme::avatar_color(&ext));
                let short: String = ext.chars().take(4).collect();
                ui.painter().text(
                    r.center(),
                    Align2::CENTER_CENTER,
                    short,
                    FontId::proportional(10.5),
                    Color32::WHITE,
                );
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.add(
                        egui::Label::new(
                            theme::text(&f.title, 13.5, theme::SEMIBOLD).color(pal.ink),
                        )
                        .truncate(),
                    );
                    ui.label(
                        theme::text(
                            format!(
                                "{} · {}",
                                if ext.is_empty() { "File" } else { &ext },
                                human_size(f.size)
                            ),
                            12.0,
                            theme::REGULAR,
                        )
                        .color(pal.muted),
                    );
                });
            });
        })
        .response;
    let resp = ui
        .interact(
            resp.rect,
            ui.scope_id().with(("file", &f.id)),
            Sense::click(),
        )
        .on_hover_text("Open in Slack");
    if resp.clicked() && !link.is_empty() && !link.starts_with("demo://") {
        ui.ctx().open_url(egui::OpenUrl::new_tab(&link));
    }
}

/// Draws one emoji shortcode at `size`.
pub fn emoji_inline(ui: &mut egui::Ui, cx: &mut Ctx, name: &str, size: f32) {
    match emoji::resolve(name, &cx.ws.emoji) {
        EmojiRef::Unicode(u) => {
            ui.label(RichText::new(u).size(size));
        }
        EmojiRef::Image(url) => match cx.images.get(&url, 64) {
            Some(tex) => {
                ui.add(egui::Image::from_texture(&tex).fit_to_exact_size(Vec2::splat(size + 2.0)))
                    .on_hover_text(format!(":{name}:"));
            }
            None => {
                ui.allocate_exact_size(Vec2::splat(size + 2.0), Sense::hover());
            }
        },
        EmojiRef::Unknown => {
            ui.label(
                RichText::new(format!(":{name}:"))
                    .size(size * 0.85)
                    .color(cx.pal.muted),
            );
        }
    }
}

fn styled(text: &str, style: Style, pal: &Palette, size: f32) -> RichText {
    let mut t = theme::text(
        text,
        size,
        if style.bold {
            theme::BOLD
        } else {
            theme::REGULAR
        },
    )
    .color(pal.ink);
    if style.italic {
        t = t.italics();
    }
    if style.strike {
        t = t.strikethrough();
    }
    if style.code {
        t = RichText::new(text)
            .font(FontId::monospace(size - 1.5))
            .color(pal.code_ink)
            .background_color(pal.code_bg);
    }
    t
}

/// Only emoji (up to five): shown big, like Slack does.
fn jumbo(blocks: &[Block]) -> bool {
    match blocks {
        [Block::Paragraph(inl)] => {
            let mut n = 0;
            for i in inl {
                match i {
                    Inline::Emoji { .. } => n += 1,
                    Inline::Text { text, .. } if text.trim().is_empty() => {}
                    _ => return false,
                }
            }
            (1..=5).contains(&n)
        }
        _ => false,
    }
}

/// Renders parsed mrkdwn.
pub fn blocks(ui: &mut egui::Ui, cx: &mut Ctx, blocks: &[Block]) {
    let big = jumbo(blocks);
    for b in blocks {
        match b {
            Block::Paragraph(inl) => paragraph(ui, cx, inl, if big { 30.0 } else { 14.5 }),
            Block::Quote(inl) => {
                let pal = *cx.pal;
                let resp = ui.horizontal(|ui| {
                    ui.add_space(12.0);
                    ui.vertical(|ui| paragraph(ui, cx, inl, 14.5));
                });
                let r = resp.response.rect;
                ui.painter().rect_filled(
                    Rect::from_min_max(r.left_top(), Pos2::new(r.left() + 3.0, r.bottom())),
                    CornerRadius::same(2),
                    pal.quote_bar,
                );
            }
            Block::Code(code) => {
                let pal = *cx.pal;
                egui::Frame::new()
                    .fill(pal.code_bg)
                    .stroke(Stroke::new(1.0, pal.border))
                    .corner_radius(6)
                    .inner_margin(egui::Margin::same(10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(
                            egui::Label::new(
                                RichText::new(code)
                                    .font(FontId::monospace(13.0))
                                    .color(pal.ink),
                            )
                            .wrap(),
                        );
                    });
            }
            Block::List { ordered, items } => {
                for (n, item) in items.iter().enumerate() {
                    ui.horizontal_top(|ui| {
                        ui.add_space(6.0);
                        let marker = if *ordered {
                            format!("{}.", n + 1)
                        } else {
                            "•".to_string()
                        };
                        ui.add_sized(
                            Vec2::new(16.0, 18.0),
                            egui::Label::new(
                                theme::text(marker, 14.5, theme::REGULAR).color(cx.pal.ink),
                            ),
                        );
                        ui.vertical(|ui| paragraph(ui, cx, item, 14.5));
                    });
                }
            }
        }
    }
}

fn paragraph(ui: &mut egui::Ui, cx: &mut Ctx, inl: &[Inline], size: f32) {
    // One wrapped row per line.
    for line in inl.split(|i| matches!(i, Inline::LineBreak)) {
        if line.is_empty() {
            ui.add_space(size * 0.5);
            continue;
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            for i in line {
                inline(ui, cx, i, size);
            }
        });
    }
}

fn inline(ui: &mut egui::Ui, cx: &mut Ctx, i: &Inline, size: f32) {
    let pal = *cx.pal;
    match i {
        Inline::Text { text, style } => {
            ui.label(styled(text, *style, &pal, size));
        }
        Inline::Link { url, label, style } => {
            let text = label
                .clone()
                .unwrap_or_else(|| url.trim_start_matches("mailto:").to_string());
            let t = styled(&text, *style, &pal, size).color(pal.link);
            let resp = ui
                .add(egui::Label::new(t).sense(Sense::click()))
                .on_hover_text(url);
            if resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if resp.clicked() {
                ui.ctx().open_url(egui::OpenUrl::new_tab(url));
            }
        }
        Inline::User { id } => {
            let name = cx
                .ws
                .users
                .get(id)
                .map(|u| u.label().to_string())
                .unwrap_or_else(|| id.clone());
            let t = theme::text(format!("@{name}"), size, theme::SEMIBOLD)
                .color(if *id == cx.ws.info.user_id {
                    pal.ink
                } else {
                    pal.link
                })
                .background_color(pal.mention_bg);
            let resp = ui.add(egui::Label::new(t).sense(Sense::click()));
            if resp.clicked() && cx.ws.users.contains_key(id) {
                cx.actions.push(Action::OpenProfile(id.clone()));
            }
        }
        Inline::Channel { id, label } => {
            let name = label
                .clone()
                .or_else(|| cx.ws.conv(id).map(|c| c.name.clone()))
                .unwrap_or_else(|| id.clone());
            let t = theme::text(format!("#{name}"), size, theme::SEMIBOLD)
                .color(pal.link)
                .background_color(pal.mention_bg);
            if ui.add(egui::Label::new(t).sense(Sense::click())).clicked() {
                cx.actions.push(Action::OpenChannel(id.clone()));
            }
        }
        Inline::Broadcast(which) => {
            ui.label(
                theme::text(format!("@{which}"), size, theme::SEMIBOLD)
                    .color(pal.ink)
                    .background_color(pal.mention_bg),
            );
        }
        Inline::UserGroup { id, label } => {
            let name = label.clone().unwrap_or_else(|| format!("@{id}"));
            ui.label(
                theme::text(name, size, theme::SEMIBOLD)
                    .color(pal.link)
                    .background_color(pal.mention_bg),
            );
        }
        Inline::Emoji { name } => emoji_inline(ui, cx, name, size + 1.0),
        Inline::LineBreak => ui.end_row(),
    }
}

/// The message box. Enter sends, Shift+Enter starts a new line.
pub fn composer(
    app: &mut NatterApp,
    ui: &mut egui::Ui,
    pal: &Palette,
    key: DraftKey,
    placeholder: &str,
) {
    let id = egui::Id::unique(("composer", &key.channel, &key.thread));
    let focused = ui.memory(|m| m.has_focus(id));
    let send_now =
        focused && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
    let mut pick = false;
    let mut attach = false;
    let empty = app.drafts.get(&key).is_none_or(|d| d.trim().is_empty());
    egui::Frame::new()
        .fill(pal.bg)
        .stroke(Stroke::new(
            1.0,
            if focused { pal.muted } else { pal.border },
        ))
        .corner_radius(10)
        .inner_margin(egui::Margin {
            left: 12,
            right: 8,
            top: 10,
            bottom: 6,
        })
        .show(ui, |ui| {
            let draft = app.draft_mut(key.clone());
            egui::ScrollArea::vertical()
                .id_salt(("composer-scroll", &key.channel, &key.thread))
                .max_height(180.0)
                .show(ui, |ui| {
                    ui.add(
                        egui::TextEdit::multiline(draft)
                            .id(id)
                            .frame(egui::Frame::NONE)
                            .hint_text(
                                theme::text(placeholder, 14.5, theme::REGULAR).color(pal.faint),
                            )
                            .font(FontId::proportional(14.5))
                            .desired_rows(1)
                            .desired_width(f32::INFINITY)
                            .lock_focus(true),
                    );
                });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                let a = ui
                    .add(
                        egui::Button::new(RichText::new("📎").size(15.0).color(pal.muted))
                            .frame(false),
                    )
                    .on_hover_text("Attach a file (or drop it on the window)");
                a.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::Button, true, "Attach a file")
                });
                attach = a.clicked();
                let e = ui
                    .add(
                        egui::Button::new(RichText::new("☺").size(16.0).color(pal.muted))
                            .frame(false),
                    )
                    .on_hover_text("Emoji");
                e.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Emoji"));
                pick = e.clicked();
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let (fill, ink) = if empty {
                        (pal.surface, pal.faint)
                    } else {
                        (pal.accent, pal.accent_ink)
                    };
                    let send = ui.add_enabled(
                        !empty,
                        egui::Button::new(theme::text("Send", 13.0, theme::SEMIBOLD).color(ink))
                            .fill(fill)
                            .corner_radius(6),
                    );
                    if send.clicked() {
                        app.pending_send = Some(key.clone());
                    }
                    ui.label(
                        theme::text("Shift+Enter for a new line", 11.0, theme::REGULAR)
                            .color(pal.faint),
                    );
                });
            });
        });
    if send_now {
        app.pending_send = Some(key.clone());
    }
    if let Some(k) = app.pending_send.take() {
        if app.send_draft(&k) {
            ui.memory_mut(|m| m.request_focus(id));
        }
    }
    if pick {
        app.picker_query.clear();
        app.picker = Some(PickerTarget::Composer { key: key.clone() });
    }
    if attach {
        if let Some(path) = rfd::FileDialog::new()
            .set_title("Attach a file")
            .pick_file()
        {
            app.upload(path, key.thread.clone());
        }
    }
}
