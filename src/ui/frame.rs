//! The per-frame loop: events in, layout, images and read markers out.

use std::path::PathBuf;

use super::{login, messages, panels, picker, sidebar, theme, NatterApp, Panel};
use crate::backend::{demo, Command};
use crate::config::ThemePref;

impl NatterApp {
    /// Draws one frame.
    pub fn show(&mut self, ui: &mut egui::Ui) {
        self.drain_events();
        let ctx = ui.ctx().clone();
        self.focused = ctx.input(|i| i.viewport().focused.unwrap_or(true));
        if self.theme_applied != Some(self.config.theme) {
            self.theme_applied = Some(self.config.theme);
            ctx.set_theme(match self.config.theme {
                ThemePref::System => egui::ThemePreference::System,
                ThemePref::Light => egui::ThemePreference::Light,
                ThemePref::Dark => egui::ThemePreference::Dark,
            });
        }
        for (url, image) in std::mem::take(&mut self.pending_images) {
            self.images.loaded(&ctx, url, image);
        }
        self.handle_dropped_files(&ctx);
        self.update_title(&ctx);

        let pal = theme::palette(ui.visuals());
        if self.workspaces.is_empty() {
            if self.restoring > 0 {
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().fill(pal.bg))
                    .show(ui, |ui| {
                        ui.centered_and_justified(|ui| ui.add(egui::Spinner::new().size(28.0)));
                    });
            } else {
                login::full(self, ui, &pal);
            }
        } else {
            egui::Panel::left("rail")
                .exact_size(theme::RAIL)
                .resizable(false)
                .show_separator_line(false)
                .frame(egui::Frame::new().fill(pal.rail))
                .show(ui, |ui| sidebar::rail(self, ui, &pal));
            egui::Panel::left("sidebar")
                .default_size(theme::SIDEBAR)
                .min_size(200.0)
                .max_size(380.0)
                .resizable(true)
                .show_separator_line(false)
                .frame(egui::Frame::new().fill(pal.sidebar))
                .show(ui, |ui| sidebar::show(self, ui, &pal));
            if self.panel != Panel::None {
                egui::Panel::right("panel")
                    .default_size(400.0)
                    .min_size(300.0)
                    .max_size(640.0)
                    .resizable(true)
                    .frame(
                        egui::Frame::new()
                            .fill(pal.bg)
                            .stroke(egui::Stroke::new(1.0, pal.border)),
                    )
                    .show(ui, |ui| panels::show(self, ui, &pal));
            }
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(pal.bg))
                .show(ui, |ui| messages::channel(self, ui, &pal));
            self.mark_visible_read();
        }
        if self.signin.open {
            login::overlay(self, &ctx, &pal);
        }
        picker::show(self, &ctx, &pal);
        self.show_banners(&ctx, &pal);
        if let Some(text) = self.copy_text.take() {
            ctx.copy_text(text);
        }
        self.request_images();
    }

    fn request_images(&mut self) {
        let wanted = self.images.take_wanted();
        if wanted.is_empty() {
            return;
        }
        let team = self.active.clone().unwrap_or_default();
        for (url, max_side) in wanted {
            if url.starts_with("demo://") {
                let image = demo::image(&url).ok_or_else(|| "no such demo image".to_string());
                self.pending_images.push((url, image));
            } else {
                self.send(Command::FetchImage {
                    team: team.clone(),
                    url,
                    max_side,
                });
            }
        }
    }

    /// The open conversation is on screen and the window is focused: it's read.
    fn mark_visible_read(&mut self) {
        if !self.focused {
            return;
        }
        let (Some(team), Some(channel)) = (self.active.clone(), self.current_channel()) else {
            return;
        };
        let demo = self.demo;
        let Some(ws) = self.ws_mut() else { return };
        let newest = ws
            .view(&channel)
            .and_then(|v| v.messages.iter().rev().find(|m| m.pending.is_none()))
            .map(|m| m.ts.clone());
        let needs = ws.conv(&channel).is_some_and(|c| {
            c.unread > 0
                || c.mentions > 0
                || newest
                    .as_ref()
                    .is_some_and(|n| crate::model::ts_cmp(n, &c.last_read).is_gt())
        });
        if !needs {
            return;
        }
        if let Some(ts) = ws.mark_read(&channel) {
            let key = (team.clone(), channel.clone());
            if self.marked.get(&key) != Some(&ts) && !demo {
                self.marked.insert(key, ts.clone());
                self.send(Command::MarkRead { team, channel, ts });
            }
        }
    }

    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        let thread = match &self.panel {
            Panel::Thread { ts, .. } => Some(ts.clone()),
            _ => None,
        };
        for path in dropped {
            self.upload(path, thread.clone());
        }
    }

    fn update_title(&mut self, ctx: &egui::Context) {
        let mentions: u32 = self.workspaces.iter().map(|w| w.total_mentions()).sum();
        let title = match (self.ws(), mentions) {
            (Some(ws), 0) => format!("{} - natter", ws.info.team_name),
            (Some(ws), n) => format!("({n}) {} - natter", ws.info.team_name),
            (None, _) => "natter".to_string(),
        };
        if title != self.last_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.last_title = title;
        }
    }

    fn show_banners(&mut self, ctx: &egui::Context, pal: &theme::Palette) {
        if self.banners.is_empty() {
            return;
        }
        let mut dismiss = None;
        egui::Area::new(egui::Id::unique("banners"))
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 12.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                for (i, b) in self.banners.iter().enumerate() {
                    let fill = if pal.dark {
                        egui::Color32::from_rgb(0x3a, 0x22, 0x22)
                    } else {
                        egui::Color32::from_rgb(0xfd, 0xec, 0xec)
                    };
                    egui::Frame::new()
                        .fill(fill)
                        .stroke(egui::Stroke::new(1.0, pal.danger))
                        .corner_radius(8)
                        .inner_margin(egui::Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.set_max_width(560.0);
                            ui.horizontal(|ui| {
                                ui.label(
                                    theme::text(b.as_str(), 13.5, theme::REGULAR).color(pal.ink),
                                );
                                if ui.small_button("Dismiss").clicked() {
                                    dismiss = Some(i);
                                }
                            });
                        });
                    ui.add_space(6.0);
                }
            });
        if let Some(i) = dismiss {
            self.banners.remove(i);
        }
    }
}

impl eframe::App for NatterApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.show(ui);
    }
}
