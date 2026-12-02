//! Small line icons drawn with the egui painter.
//!
//! The bundled fonts (Inter, Ubuntu-Light, egui-icons) do not carry symbols such as `✕` `⎘` `🗑`,
//! and the system fonts that happen to have them differ per platform, so icons are shapes, not
//! text: they look the same everywhere and need no font or license. Every icon lives in a
//! 16 x 16 box that is scaled to the requested size.

use egui::{pos2, Color32, Painter, Pos2, Response, Sense, Shape, Stroke, StrokeKind, Ui, Vec2};

use super::theme::Palette;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Icon {
    Close,
    Star { filled: bool },
    Smile,
    SmilePlus,
    Thread,
    Copy,
    Pencil,
    Trash,
    Clip,
    Lock,
}

/// Points of an arc around `(cx, cy)`, angles in degrees (0 = right, 90 = down).
fn arc(cx: f32, cy: f32, r: f32, from: f32, to: f32) -> Vec<(f32, f32)> {
    let steps = 10;
    (0..=steps)
        .map(|i| {
            let a = (from + (to - from) * i as f32 / steps as f32).to_radians();
            (cx + r * a.cos(), cy + r * a.sin())
        })
        .collect()
}

/// Paint `icon` centered on `center`, `size` points wide.
pub fn paint(painter: &Painter, center: Pos2, size: f32, icon: Icon, color: Color32) {
    let k = size / 16.0;
    let at = |x: f32, y: f32| pos2(center.x + x * k, center.y + y * k);
    let stroke = Stroke::new((1.4 * k).max(1.0), color);
    let line = |pts: &[(f32, f32)]| {
        painter.add(Shape::line(
            pts.iter().map(|&(x, y)| at(x, y)).collect(),
            stroke,
        ));
    };
    let closed = |pts: &[(f32, f32)]| {
        painter.add(Shape::closed_line(
            pts.iter().map(|&(x, y)| at(x, y)).collect(),
            stroke,
        ));
    };
    let dot = |x: f32, y: f32, r: f32| {
        painter.circle_filled(at(x, y), r * k, color);
    };
    let smile = |cx: f32, cy: f32, s: f32| {
        painter.circle_stroke(at(cx, cy), 6.3 * s * k, stroke);
        dot(cx - 2.3 * s, cy - 1.5 * s, 0.95 * s.max(0.8));
        dot(cx + 2.3 * s, cy - 1.5 * s, 0.95 * s.max(0.8));
        let mouth: Vec<(f32, f32)> = arc(cx, cy + 0.2 * s, 3.6 * s, 25.0, 155.0);
        line(&mouth);
    };

    match icon {
        Icon::Close => {
            line(&[(-4.2, -4.2), (4.2, 4.2)]);
            line(&[(4.2, -4.2), (-4.2, 4.2)]);
        }
        Icon::Star { filled } => {
            // Outer tips and inner notches of a five pointed star.
            let tip = |i: usize| {
                let a = (-90.0 + 72.0 * i as f32).to_radians();
                (7.4 * a.cos(), 0.6 + 7.4 * a.sin())
            };
            let notch = |i: usize| {
                let a = (-54.0 + 72.0 * i as f32).to_radians();
                (3.1 * a.cos(), 0.6 + 3.1 * a.sin())
            };
            let mut outline = Vec::new();
            for i in 0..5 {
                outline.push(tip(i));
                outline.push(notch(i));
            }
            if filled {
                // A concave polygon cannot be filled in one go: a pentagon plus five triangles.
                let fill = |pts: &[(f32, f32)]| {
                    painter.add(Shape::convex_polygon(
                        pts.iter().map(|&(x, y)| at(x, y)).collect(),
                        color,
                        Stroke::NONE,
                    ));
                };
                let inner: Vec<(f32, f32)> = (0..5).map(notch).collect();
                fill(&inner);
                for i in 0..5 {
                    fill(&[notch((i + 4) % 5), tip(i), notch(i)]);
                }
            }
            closed(&outline);
        }
        Icon::Smile => smile(0.0, 0.0, 1.0),
        Icon::SmilePlus => {
            smile(-1.6, 1.2, 0.82);
            line(&[(5.0, -6.8), (5.0, -1.8)]);
            line(&[(2.5, -4.3), (7.5, -4.3)]);
        }
        Icon::Thread => {
            closed(&[
                (-4.5, -6.5),
                (4.5, -6.5),
                (6.8, -4.2),
                (6.8, 1.2),
                (4.5, 3.5),
                (-0.5, 3.5),
                (-4.0, 6.8),
                (-4.0, 3.5),
                (-4.5, 3.5),
                (-6.8, 1.2),
                (-6.8, -4.2),
            ]);
        }
        Icon::Copy => {
            painter.rect_stroke(
                egui::Rect::from_min_max(at(-6.0, -2.5), at(2.5, 6.5)),
                1.5 * k,
                stroke,
                StrokeKind::Middle,
            );
            line(&[
                (-2.5, -2.5),
                (-2.5, -6.2),
                (6.0, -6.2),
                (6.0, 2.5),
                (2.5, 2.5),
            ]);
        }
        Icon::Pencil => {
            // A pencil lying along the diagonal, tip at the bottom left.
            let (dx, dy) = (
                std::f32::consts::FRAC_1_SQRT_2,
                -std::f32::consts::FRAC_1_SQRT_2,
            );
            let (nx, ny) = (-dy, dx);
            let (tx, ty) = (-6.2, 6.2);
            let along = |t: f32, w: f32| (tx + dx * t + nx * w, ty + dy * t + ny * w);
            let hw = 2.3;
            closed(&[
                along(0.0, 0.0),
                along(3.6, hw),
                along(14.6, hw),
                along(14.6, -hw),
                along(3.6, -hw),
            ]);
            line(&[along(11.6, hw), along(11.6, -hw)]);
        }
        Icon::Trash => {
            line(&[(-6.0, -3.6), (6.0, -3.6)]);
            line(&[(-2.2, -3.6), (-2.2, -6.2), (2.2, -6.2), (2.2, -3.6)]);
            line(&[(-4.4, -3.6), (-3.7, 6.4), (3.7, 6.4), (4.4, -3.6)]);
            line(&[(-1.6, -0.6), (-1.6, 3.6)]);
            line(&[(1.6, -0.6), (1.6, 3.6)]);
        }
        Icon::Clip => {
            let mut p: Vec<(f32, f32)> = vec![(-1.7, 3.0), (-1.7, -3.2)];
            p.extend(arc(0.0, -3.2, 1.7, 180.0, 360.0));
            p.push((1.7, 4.4));
            p.extend(arc(-0.9, 4.4, 2.6, 0.0, 180.0));
            p.push((-3.5, -4.9));
            p.extend(arc(0.0, -4.9, 3.5, 180.0, 360.0));
            p.push((3.5, 1.0));
            line(&p);
        }
        Icon::Lock => {
            painter.rect_stroke(
                egui::Rect::from_min_max(at(-4.8, -0.8), at(4.8, 6.6)),
                1.8 * k,
                stroke,
                StrokeKind::Middle,
            );
            let mut p: Vec<(f32, f32)> = vec![(-3.0, -0.8), (-3.0, -3.0)];
            p.extend(arc(0.0, -3.0, 3.0, 180.0, 360.0));
            p.push((3.0, -0.8));
            line(&p);
            dot(0.0, 3.0, 1.0);
        }
    }
}

/// A borderless icon button of `hit` x `hit` points; the glyph is `muted` and turns `ink` (with a
/// soft backdrop) under the pointer. Give it an accessible name with `widget_info` at the call
/// site, as for any other icon-only button.
pub fn button(ui: &mut Ui, pal: &Palette, icon: Icon, size: f32, hit: f32) -> Response {
    button_colored(ui, pal, icon, size, hit, pal.muted)
}

/// Like [`button`], with a custom resting color (e.g. the accent for a set star).
pub fn button_colored(
    ui: &mut Ui,
    pal: &Palette,
    icon: Icon,
    size: f32,
    hit: f32,
    color: Color32,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(hit), Sense::click());
    if ui.is_rect_visible(rect) {
        let hovered = resp.hovered() || resp.has_focus();
        if hovered {
            ui.painter().rect_filled(rect, 6.0, pal.hover);
        }
        paint(
            ui.painter(),
            rect.center(),
            size,
            icon,
            if hovered && color == pal.muted {
                pal.ink
            } else {
                color
            },
        );
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}
