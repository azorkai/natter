//! The emoji picker, for reactions and for the composer.

use egui::{RichText, Sense, Vec2};

use super::theme::{self, Palette};
use super::{NatterApp, PickerTarget};
use crate::emoji::{self, EmojiRef};

pub fn show(app: &mut NatterApp, ctx: &egui::Context, pal: &Palette) {
    let age_id = egui::Id::unique("emoji-picker-age");
    let Some(target) = app.picker.clone() else {
        ctx.data_mut(|d| d.remove::<u32>(age_id));
        return;
    };
    // Frames since it opened: the click that opened it must not close it again.
    let age = ctx.data_mut(|d| {
        let a = d.get_temp_mut_or_default::<u32>(age_id);
        *a += 1;
        *a
    });
    let custom = app.ws().map(|w| w.emoji.clone()).unwrap_or_default();
    let mut chosen: Option<String> = None;
    let mut open = true;
    let resp = egui::Window::new("Emoji")
        .id(egui::Id::unique("emoji-picker"))
        .title_bar(false)
        .resizable(false)
        .collapsible(false)
        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
        .fixed_size(Vec2::new(340.0, 330.0))
        .frame(
            egui::Frame::new()
                .fill(pal.bg)
                .stroke(egui::Stroke::new(1.0, pal.border))
                .corner_radius(10)
                .inner_margin(egui::Margin::same(12))
                .shadow(egui::epaint::Shadow {
                    offset: [0, 6],
                    blur: 24,
                    spread: 0,
                    color: egui::Color32::from_black_alpha(if pal.dark { 120 } else { 40 }),
                }),
        )
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(theme::text("Pick an emoji", 14.0, theme::BOLD).color(pal.ink));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add(egui::Button::new(RichText::new("✕").color(pal.muted)).frame(false))
                        .clicked()
                    {
                        open = false;
                    }
                });
            });
            let edit = ui.add(
                egui::TextEdit::singleline(&mut app.picker_query)
                    .id(egui::Id::unique("emoji-search"))
                    .hint_text("Search emoji")
                    .desired_width(f32::INFINITY),
            );
            edit.request_focus();
            ui.add_space(6.0);
            let q = app.picker_query.trim().to_string();
            let mut results: Vec<(String, EmojiRef)> = Vec::new();
            if q.is_empty() {
                for name in emoji::QUICK {
                    results.push((name.to_string(), emoji::resolve(name, &custom)));
                }
                let mut names: Vec<&String> = custom.keys().collect();
                names.sort();
                for n in names.into_iter().take(16) {
                    let r = emoji::resolve(n, &custom);
                    if r != EmojiRef::Unknown {
                        results.push((n.clone(), r));
                    }
                }
                results.extend(
                    emoji::search("", &custom, 48)
                        .into_iter()
                        .filter(|(n, _)| !emoji::QUICK.contains(&n.as_str())),
                );
            } else {
                results = emoji::search(&q, &custom, 72);
            }
            let mut seen = std::collections::HashSet::new();
            results.retain(|(n, _)| seen.insert(n.clone()));
            if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                chosen = results.first().map(|(n, _)| n.clone());
            }
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let cols = 8;
                    egui::Grid::new("emoji-grid")
                        .spacing(Vec2::new(2.0, 2.0))
                        .show(ui, |ui| {
                            for (i, (name, e)) in results.iter().enumerate() {
                                let (rect, resp) =
                                    ui.allocate_exact_size(Vec2::splat(36.0), Sense::click());
                                resp.widget_info(|| {
                                    egui::WidgetInfo::labeled(
                                        egui::Role::Button,
                                        true,
                                        format!(":{name}:"),
                                    )
                                });
                                if resp.hovered() {
                                    ui.painter().rect_filled(
                                        rect,
                                        egui::CornerRadius::same(6),
                                        pal.surface,
                                    );
                                }
                                match e {
                                    EmojiRef::Unicode(u) => {
                                        ui.painter().text(
                                            rect.center(),
                                            egui::Align2::CENTER_CENTER,
                                            u,
                                            egui::FontId::proportional(22.0),
                                            pal.ink,
                                        );
                                    }
                                    EmojiRef::Image(url) => {
                                        if let Some(tex) = app.images.get(url, 64) {
                                            egui::Image::from_texture(&tex)
                                                .paint_at(ui, rect.shrink(7.0));
                                        }
                                    }
                                    EmojiRef::Unknown => {}
                                }
                                if resp.on_hover_text(format!(":{name}:")).clicked() {
                                    chosen = Some(name.clone());
                                }
                                if (i + 1) % cols == 0 {
                                    ui.end_row();
                                }
                            }
                        });
                });
        });
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        open = false;
    }
    // A click outside closes the picker.
    if let Some(r) = resp {
        if age > 1
            && ctx.input(|i| i.pointer.any_click())
            && !r.response.contains_pointer()
            && chosen.is_none()
        {
            open = false;
        }
    }
    if let Some(name) = chosen {
        match target {
            PickerTarget::Reaction { channel, ts } => app.toggle_reaction(&channel, &ts, &name),
            PickerTarget::Composer { key } => {
                let d = app.draft_mut(key);
                if !d.is_empty() && !d.ends_with(' ') {
                    d.push(' ');
                }
                d.push_str(&format!(":{name}: "));
            }
        }
        open = false;
    }
    if !open {
        app.picker = None;
        app.picker_query.clear();
    }
}
