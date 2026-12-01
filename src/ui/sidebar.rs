//! The workspace rail and the conversation sidebar.

use egui::{Align2, Color32, CornerRadius, FontId, Pos2, Rect, Sense, Stroke, Vec2};

use super::theme::{self, Palette};
use super::NatterApp;
use crate::config::ThemePref;
use crate::model::ConvKind;
use crate::slack::socket::Status;

/// The narrow column of workspace tiles.
pub fn rail(app: &mut NatterApp, ui: &mut egui::Ui, pal: &Palette) {
    ui.add_space(theme::S3);
    let teams: Vec<(String, String, u32, bool)> = app
        .workspaces
        .iter()
        .map(|w| {
            (
                w.info.team_id.clone(),
                w.info.team_name.clone(),
                w.total_mentions(),
                w.has_unread(),
            )
        })
        .collect();
    let mut switch = None;
    ui.vertical_centered(|ui| {
        for (id, name, mentions, unread) in &teams {
            let active = app.active.as_deref() == Some(id.as_str());
            let (rect, resp) = ui.allocate_exact_size(Vec2::splat(44.0), Sense::click());
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, active, name));
            let p = ui.painter();
            let tile = rect.shrink(2.0);
            let fill = theme::avatar_color(id);
            p.rect_filled(tile, CornerRadius::same(10), fill);
            p.text(
                tile.center(),
                Align2::CENTER_CENTER,
                theme::initials(name),
                FontId::proportional(16.0),
                Color32::WHITE,
            );
            if active {
                p.rect_stroke(
                    rect.expand(1.0),
                    CornerRadius::same(12),
                    Stroke::new(2.0, pal.accent),
                    egui::StrokeKind::Inside,
                );
            } else if resp.hovered() {
                p.rect_stroke(
                    rect.expand(1.0),
                    CornerRadius::same(12),
                    Stroke::new(2.0, Color32::from_white_alpha(60)),
                    egui::StrokeKind::Inside,
                );
            }
            if *mentions > 0 && !active {
                badge(
                    p,
                    Pos2::new(rect.right() - 2.0, rect.top() + 2.0),
                    *mentions,
                    pal,
                );
            } else if *unread && !active {
                p.circle_filled(
                    Pos2::new(rect.left() - 4.0, rect.center().y),
                    3.5,
                    Color32::WHITE,
                );
            }
            if resp.clicked() {
                switch = Some(id.clone());
            }
            resp.on_hover_text(name);
            ui.add_space(theme::S2);
        }
        let (rect, resp) = ui.allocate_exact_size(Vec2::splat(44.0), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Add a workspace"));
        let p = ui.painter();
        let fill = if resp.hovered() {
            Color32::from_white_alpha(40)
        } else {
            Color32::from_white_alpha(18)
        };
        p.rect_filled(rect.shrink(2.0), CornerRadius::same(10), fill);
        p.text(
            rect.center(),
            Align2::CENTER_CENTER,
            "+",
            FontId::proportional(22.0),
            Color32::from_white_alpha(200),
        );
        if resp.clicked() {
            app.signin.open = true;
            app.signin.error = None;
        }
        resp.on_hover_text("Add a workspace");
    });
    if let Some(id) = switch {
        app.switch_workspace(&id);
    }

    // Settings at the bottom of the rail.
    let bottom = ui.max_rect().bottom() - 52.0;
    let rect = Rect::from_center_size(
        Pos2::new(ui.max_rect().center().x, bottom),
        Vec2::splat(40.0),
    );
    let resp = ui.interact(rect, ui.scope_id().with("settings"), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Settings"));
    let col = if resp.hovered() {
        Color32::WHITE
    } else {
        Color32::from_white_alpha(170)
    };
    gear(ui.painter(), rect.center(), 9.0, col);
    let resp = resp.on_hover_text("Settings");
    egui::Popup::menu(&resp).show(|ui| settings_menu(app, ui));
}

fn settings_menu(app: &mut NatterApp, ui: &mut egui::Ui) {
    ui.set_min_width(200.0);
    ui.label(theme::text("Theme", 12.0, theme::SEMIBOLD).weak());
    for (pref, label) in [
        (ThemePref::System, "Match system"),
        (ThemePref::Light, "Light"),
        (ThemePref::Dark, "Dark"),
    ] {
        if ui.radio(app.config.theme == pref, label).clicked() {
            app.set_theme(pref);
        }
    }
    ui.separator();
    let mut n = app.config.notifications;
    if ui.checkbox(&mut n, "Desktop notifications").changed() {
        app.config.notifications = n;
        app.set_theme(app.config.theme); // saves the config
    }
    ui.separator();
    if let Some(ws) = app.ws() {
        let team = ws.info.team_id.clone();
        let label = format!("Sign out of {}", ws.info.team_name);
        if ui.button(label).clicked() {
            app.sign_out(&team);
            ui.close();
        }
    }
}

fn gear(p: &egui::Painter, c: Pos2, r: f32, col: Color32) {
    for i in 0..8 {
        let a = i as f32 * std::f32::consts::TAU / 8.0;
        let dir = Vec2::angled(a);
        p.line_segment(
            [c + dir * (r * 0.7), c + dir * (r * 1.25)],
            Stroke::new(3.0, col),
        );
    }
    p.circle_stroke(c, r * 0.75, Stroke::new(2.2, col));
    p.circle_filled(c, r * 0.28, col);
}

/// A red count pill centred on `at`.
pub fn badge(p: &egui::Painter, at: Pos2, n: u32, pal: &Palette) {
    let text = if n > 99 {
        "99+".to_string()
    } else {
        n.to_string()
    };
    let w = 10.0 + 6.5 * text.len() as f32;
    let r = Rect::from_center_size(at, Vec2::new(w.max(18.0), 18.0));
    p.rect_filled(r, CornerRadius::same(9), pal.mention);
    p.text(
        r.center(),
        Align2::CENTER_CENTER,
        text,
        FontId::proportional(11.5),
        Color32::WHITE,
    );
}

pub fn presence_dot(
    p: &egui::Painter,
    c: Pos2,
    r: f32,
    active: Option<bool>,
    pal: &Palette,
    bg: Color32,
) {
    match active {
        Some(true) => {
            p.circle_filled(c, r, pal.online);
        }
        _ => {
            p.circle_filled(c, r, bg);
            p.circle_stroke(c, r - 0.8, Stroke::new(1.5, pal.sidebar_muted));
        }
    }
}

fn lock(p: &egui::Painter, c: Pos2, col: Color32) {
    let body = Rect::from_center_size(c + Vec2::new(0.0, 2.0), Vec2::new(9.0, 7.0));
    p.rect_filled(body, CornerRadius::same(1), col);
    let top = c + Vec2::new(0.0, -1.5);
    let pts: Vec<Pos2> = (0..=12)
        .map(|i| {
            let a = std::f32::consts::PI + i as f32 / 12.0 * std::f32::consts::PI;
            top + Vec2::new(a.cos() * 3.2, a.sin() * 3.6)
        })
        .collect();
    p.add(egui::Shape::line(pts, Stroke::new(1.5, col)));
}

const ROW: f32 = 28.0;

/// The conversation list.
pub fn show(app: &mut NatterApp, ui: &mut egui::Ui, pal: &Palette) {
    let Some(ws) = app.ws() else { return };
    let team_name = ws.info.team_name.clone();
    let status = ws.status;
    let note = ws.status_note.clone();
    ui.add_space(theme::S3);
    ui.horizontal(|ui| {
        ui.add_space(theme::S4);
        ui.label(theme::text(&team_name, 17.0, theme::BOLD).color(pal.sidebar_ink));
    });
    let status_text = match status {
        Status::Connected => None,
        Status::Connecting => Some("Connecting…".to_string()),
        Status::Reconnecting => Some(match note {
            Some(n) => format!("Reconnecting: {n}"),
            None => "Reconnecting…".into(),
        }),
        Status::Failed => Some("Live updates are off".to_string()),
    };
    if let Some(t) = status_text {
        ui.horizontal(|ui| {
            ui.add_space(theme::S4);
            ui.add(
                egui::Label::new(theme::text(t, 12.0, theme::REGULAR).color(pal.sidebar_muted))
                    .truncate(),
            );
        });
    }
    ui.add_space(theme::S2);

    // Search box.
    ui.horizontal(|ui| {
        ui.add_space(theme::S3);
        let width = ui.available_width() - theme::S3;
        let hint = format!("Search {team_name}");
        let resp = ui.add(
            egui::TextEdit::singleline(&mut app.search.query)
                .id(egui::Id::unique("sidebar-search"))
                .hint_text(theme::text(hint, 13.5, theme::REGULAR).color(pal.sidebar_muted))
                .font(FontId::proportional(13.5))
                .desired_width(width)
                .margin(egui::Margin::symmetric(10, 6)),
        );
        if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            app.run_search();
        }
    });
    ui.add_space(theme::S2);

    let Some(ws) = app.ws() else { return };
    let side = ws.sidebar();
    let selected = app.current_channel();
    struct RowData {
        id: String,
        label: String,
        kind: ConvKind,
        unread: u32,
        mentions: u32,
        presence: Option<bool>,
        group_size: usize,
    }
    let row = |id: &String| -> Option<RowData> {
        let c = ws.conv(id)?;
        Some(RowData {
            id: id.clone(),
            label: ws.conversation_label(c),
            kind: c.kind,
            unread: c.unread,
            mentions: c.mentions,
            presence: c
                .dm_user
                .as_ref()
                .and_then(|u| ws.users.get(u))
                .and_then(|u| u.presence),
            group_size: if c.kind == ConvKind::Group {
                c.group_handles(&ws.info.user_name).len()
            } else {
                0
            },
        })
    };
    let sections: Vec<(&str, Vec<RowData>)> = vec![
        ("Starred", side.starred.iter().filter_map(row).collect()),
        ("Channels", side.channels.iter().filter_map(row).collect()),
        (
            "Direct messages",
            side.directs.iter().filter_map(row).collect(),
        ),
    ];
    let mut open = None;
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for (title, rows) in &sections {
                if rows.is_empty() {
                    continue;
                }
                ui.add_space(theme::S2);
                ui.horizontal(|ui| {
                    ui.add_space(theme::S4);
                    ui.label(theme::text(*title, 13.0, theme::SEMIBOLD).color(pal.sidebar_muted));
                });
                ui.add_space(theme::S1);
                for r in rows {
                    let is_sel = selected.as_deref() == Some(r.id.as_str());
                    let (rect, resp) = ui
                        .allocate_exact_size(Vec2::new(ui.available_width(), ROW), Sense::click());
                    let label = r.label.clone();
                    resp.widget_info(|| {
                        egui::WidgetInfo::selected(egui::Role::Button, true, is_sel, &label)
                    });
                    let p = ui.painter_at(rect);
                    let bg = rect.shrink2(Vec2::new(8.0, 1.0));
                    if is_sel {
                        p.rect_filled(bg, CornerRadius::same(6), pal.sidebar_selected);
                    } else if resp.hovered() {
                        p.rect_filled(bg, CornerRadius::same(6), pal.sidebar_hover);
                    }
                    let bold = r.unread > 0 && !is_sel;
                    let ink = if bold || is_sel {
                        pal.sidebar_ink
                    } else {
                        pal.sidebar_muted
                    };
                    let icon_c = Pos2::new(bg.left() + 16.0, bg.center().y);
                    match r.kind {
                        ConvKind::Channel => {
                            p.text(
                                icon_c,
                                Align2::CENTER_CENTER,
                                "#",
                                FontId::proportional(15.0),
                                ink,
                            );
                        }
                        ConvKind::Private => lock(&p, icon_c, ink),
                        ConvKind::Dm => {
                            let bgc = if is_sel {
                                pal.sidebar_selected
                            } else {
                                pal.sidebar
                            };
                            presence_dot(&p, icon_c, 4.5, r.presence, pal, bgc);
                        }
                        ConvKind::Group => {
                            let b = Rect::from_center_size(icon_c, Vec2::splat(16.0));
                            p.rect_filled(b, CornerRadius::same(4), pal.sidebar_hover);
                            p.text(
                                b.center(),
                                Align2::CENTER_CENTER,
                                r.group_size.to_string(),
                                FontId::proportional(10.5),
                                ink,
                            );
                        }
                    }
                    let weight = if bold { theme::BOLD } else { theme::REGULAR };
                    let galley = egui::WidgetText::from(
                        theme::text(r.label.clone(), 14.5, weight).color(ink),
                    )
                    .into_galley(
                        ui,
                        Some(egui::TextWrapMode::Truncate),
                        bg.width() - 70.0,
                        egui::FontSelection::Default,
                    );
                    p.galley(
                        Pos2::new(bg.left() + 30.0, bg.center().y - galley.size().y / 2.0),
                        galley,
                        ink,
                    );
                    if r.mentions > 0 && !is_sel {
                        badge(
                            &p,
                            Pos2::new(bg.right() - 18.0, bg.center().y),
                            r.mentions,
                            pal,
                        );
                    }
                    if resp.clicked() {
                        open = Some(r.id.clone());
                    }
                }
            }
            ui.add_space(theme::S4);
        });
    if let Some(id) = open {
        app.open_conversation(&id);
    }
}
