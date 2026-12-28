//! Line icons of the viewer that w11ui does not have, the photo itself, and small widgets.

use egui::{Color32, Pos2, Rect, Response, Sense, Shape, Stroke, Ui, pos2, vec2};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PIcon {
    RotateLeft,
    RotateRight,
    ZoomIn,
    ZoomOut,
    Fit,
    Actual,
    Fullscreen,
    ExitFullscreen,
    Play,
    Filmstrip,
    ChevronLeft,
    ChevronRight,
    /// A photo with a pencil: the edit mode.
    Edit,
    Crop,
    Undo,
    Redo,
    FlipH,
    FlipV,
    /// Sliders: the adjustments.
    Adjust,
    /// Three circles: the filters.
    Filter,
    W(w11ui::icons::Icon),
}

pub fn paint(p: &egui::Painter, r: Rect, icon: PIcon, c: Color32) {
    let s = Stroke::new(1.35, c);
    let at = |x: f32, y: f32| pos2(r.min.x + x * r.width(), r.min.y + y * r.height());
    let ring = |cx: f32, cy: f32, rad: f32, a0: f32, a1: f32| -> Vec<Pos2> {
        (0..=28)
            .map(|i| {
                let a = a0 + (a1 - a0) * i as f32 / 28.0;
                at(cx + rad * a.cos(), cy + rad * a.sin())
            })
            .collect()
    };
    use std::f32::consts::PI;
    match icon {
        PIcon::RotateLeft | PIcon::RotateRight => {
            // an open circle with an arrow head at its top end
            let left = icon == PIcon::RotateLeft;
            let m = |x: f32| if left { x } else { 1.0 - x };
            let pts: Vec<Pos2> = (0..=28)
                .map(|i| {
                    let a = -PI * 0.5 + 1.6 * PI * i as f32 / 28.0;
                    at(m(0.54 + 0.36 * a.cos()), 0.56 + 0.36 * a.sin())
                })
                .collect();
            p.add(Shape::line(pts, s));
            // head at (0.54, 0.20), pointing outwards
            p.add(Shape::line(
                vec![at(m(0.62), 0.04), at(m(0.44), 0.20), at(m(0.62), 0.36)],
                s,
            ));
        }
        PIcon::ZoomIn | PIcon::ZoomOut => {
            p.add(Shape::closed_line(ring(0.42, 0.42, 0.32, 0.0, 2.0 * PI), s));
            p.line_segment([at(0.66, 0.66), at(0.94, 0.94)], Stroke::new(1.8, c));
            p.line_segment([at(0.27, 0.42), at(0.57, 0.42)], s);
            if icon == PIcon::ZoomIn {
                p.line_segment([at(0.42, 0.27), at(0.42, 0.57)], s);
            }
        }
        PIcon::Fit => {
            for (x, y, dx, dy) in [
                (0.06, 0.06, 1.0, 1.0),
                (0.94, 0.06, -1.0, 1.0),
                (0.06, 0.94, 1.0, -1.0),
                (0.94, 0.94, -1.0, -1.0),
            ] {
                p.add(Shape::line(
                    vec![at(x, y + dy * 0.3), at(x, y), at(x + dx * 0.3, y)],
                    s,
                ));
            }
            p.rect_stroke(
                Rect::from_min_max(at(0.3, 0.32), at(0.7, 0.68)),
                1.5,
                s,
                egui::StrokeKind::Middle,
            );
        }
        PIcon::Actual => {
            p.rect_stroke(
                Rect::from_min_max(at(0.02, 0.14), at(0.98, 0.86)),
                2.0,
                s,
                egui::StrokeKind::Middle,
            );
            p.text(
                r.center(),
                egui::Align2::CENTER_CENTER,
                "1:1",
                egui::FontId::proportional(r.height() * 0.5),
                c,
            );
        }
        PIcon::Fullscreen | PIcon::ExitFullscreen => {
            let out = icon == PIcon::Fullscreen;
            for (x, y, dx, dy) in [
                (0.08, 0.08, 1.0, 1.0),
                (0.92, 0.08, -1.0, 1.0),
                (0.08, 0.92, 1.0, -1.0),
                (0.92, 0.92, -1.0, -1.0),
            ] {
                let (cx, cy) = if out {
                    (x, y)
                } else {
                    (x + dx * 0.3, y + dy * 0.3)
                };
                // corner bracket at (cx, cy) opening towards the inside (out) or outside
                let k = if out { 1.0 } else { -1.0 };
                p.add(Shape::line(
                    vec![
                        at(cx, cy + k * dy * 0.28),
                        at(cx, cy),
                        at(cx + k * dx * 0.28, cy),
                    ],
                    s,
                ));
            }
        }
        PIcon::Play => {
            p.add(Shape::convex_polygon(
                vec![at(0.24, 0.12), at(0.86, 0.5), at(0.24, 0.88)],
                Color32::TRANSPARENT,
                s,
            ));
        }
        PIcon::Filmstrip => {
            p.rect_stroke(
                Rect::from_min_max(at(0.06, 0.08), at(0.94, 0.6)),
                1.5,
                s,
                egui::StrokeKind::Middle,
            );
            for x in [0.06, 0.38, 0.70] {
                p.rect_stroke(
                    Rect::from_min_max(at(x, 0.72), at(x + 0.24, 0.94)),
                    1.0,
                    s,
                    egui::StrokeKind::Middle,
                );
            }
        }
        PIcon::ChevronLeft => {
            p.add(Shape::line(
                vec![at(0.64, 0.16), at(0.30, 0.5), at(0.64, 0.84)],
                Stroke::new(1.6, c),
            ));
        }
        PIcon::ChevronRight => {
            p.add(Shape::line(
                vec![at(0.36, 0.16), at(0.70, 0.5), at(0.36, 0.84)],
                Stroke::new(1.6, c),
            ));
        }
        PIcon::Edit => {
            // a photo (frame, hill) and a pencil across its corner
            p.add(Shape::line(
                vec![
                    at(0.56, 0.86),
                    at(0.06, 0.86),
                    at(0.06, 0.14),
                    at(0.86, 0.14),
                    at(0.86, 0.46),
                ],
                s,
            ));
            p.add(Shape::line(
                vec![at(0.06, 0.70), at(0.30, 0.48), at(0.46, 0.62)],
                s,
            ));
            edit_pencil(p, r, s);
        }
        PIcon::Crop => {
            p.add(Shape::line(
                vec![at(0.26, 0.02), at(0.26, 0.74), at(0.98, 0.74)],
                s,
            ));
            p.add(Shape::line(
                vec![at(0.02, 0.26), at(0.74, 0.26), at(0.74, 0.98)],
                s,
            ));
        }
        PIcon::Undo | PIcon::Redo => {
            // hook: along the top to the left, round the right side, back along the bottom
            let m = |x: f32| if icon == PIcon::Undo { x } else { 1.0 - x };
            let mut pts = vec![at(m(0.14), 0.30)];
            pts.extend((0..=20).map(|i| {
                let a = -PI * 0.5 + PI * i as f32 / 20.0;
                at(m(0.62 + 0.25 * a.cos()), 0.55 + 0.25 * a.sin())
            }));
            pts.push(at(m(0.40), 0.80));
            p.add(Shape::line(pts, s));
            p.add(Shape::line(
                vec![at(m(0.32), 0.12), at(m(0.14), 0.30), at(m(0.32), 0.48)],
                s,
            ));
        }
        PIcon::FlipH | PIcon::FlipV => {
            let t = |x: f32, y: f32| {
                if icon == PIcon::FlipH {
                    at(x, y)
                } else {
                    at(y, x)
                }
            };
            p.add(Shape::convex_polygon(
                vec![t(0.06, 0.80), t(0.40, 0.20), t(0.40, 0.80)],
                Color32::TRANSPARENT,
                s,
            ));
            p.add(Shape::convex_polygon(
                vec![t(0.60, 0.20), t(0.94, 0.80), t(0.60, 0.80)],
                Color32::TRANSPARENT,
                s,
            ));
            for k in 0..5 {
                let y = 0.04 + k as f32 * 0.2;
                p.line_segment([t(0.5, y), t(0.5, y + 0.1)], s);
            }
        }
        PIcon::Adjust => {
            for (y, x) in [(0.22, 0.66), (0.50, 0.32), (0.78, 0.58)] {
                p.line_segment([at(0.04, y), at(0.96, y)], s);
                p.circle(at(x, y), r.width() * 0.10, Color32::TRANSPARENT, s);
            }
        }
        PIcon::Filter => {
            for (x, y) in [(0.36, 0.36), (0.64, 0.36), (0.50, 0.62)] {
                p.circle_stroke(at(x, y), r.width() * 0.25, s);
            }
        }
        PIcon::W(i) => w11ui::icons::paint(p, r, i, c),
    }
}

fn edit_pencil(p: &egui::Painter, r: Rect, s: Stroke) {
    let at = |x: f32, y: f32| pos2(r.min.x + x * r.width(), r.min.y + y * r.height());
    p.add(Shape::closed_line(
        vec![
            at(0.62, 0.98),
            at(0.64, 0.84),
            at(0.90, 0.58),
            at(1.02, 0.70),
            at(0.76, 0.96),
        ],
        s,
    ));
}

/// Two tones like the tool bars of Windows 11 (as `w11ui::icons::paint_color`): the main
/// stroke in `c`, one part in blue. A disabled button is painted with [`paint`].
pub fn paint_color(p: &egui::Painter, r: Rect, icon: PIcon, c: Color32, dark: bool) {
    let blue = w11ui::icons::tone_blue(dark);
    let s = Stroke::new(1.35, blue);
    let at = |x: f32, y: f32| pos2(r.min.x + x * r.width(), r.min.y + y * r.height());
    match icon {
        PIcon::W(i) => w11ui::icons::paint_color(p, r, i, c, dark),
        PIcon::RotateLeft | PIcon::RotateRight => {
            paint(p, r, icon, c);
            // the arrow head in blue, over the one just painted
            let left = icon == PIcon::RotateLeft;
            let m = |x: f32| if left { x } else { 1.0 - x };
            p.add(Shape::line(
                vec![at(m(0.62), 0.04), at(m(0.44), 0.20), at(m(0.62), 0.36)],
                Stroke::new(1.6, blue),
            ));
        }
        PIcon::ZoomIn | PIcon::ZoomOut => {
            let ring: Vec<Pos2> = (0..=28)
                .map(|i| {
                    let a = 2.0 * std::f32::consts::PI * i as f32 / 28.0;
                    at(0.42 + 0.32 * a.cos(), 0.42 + 0.32 * a.sin())
                })
                .collect();
            p.add(Shape::closed_line(ring, Stroke::new(1.35, c)));
            p.line_segment([at(0.66, 0.66), at(0.94, 0.94)], Stroke::new(1.8, c));
            p.line_segment([at(0.27, 0.42), at(0.57, 0.42)], s);
            if icon == PIcon::ZoomIn {
                p.line_segment([at(0.42, 0.27), at(0.42, 0.57)], s);
            }
        }
        PIcon::Play => {
            p.add(Shape::convex_polygon(
                vec![at(0.24, 0.12), at(0.86, 0.5), at(0.24, 0.88)],
                blue.gamma_multiply(if dark { 0.25 } else { 0.18 }),
                s,
            ));
        }
        PIcon::Edit => {
            // the frame in the text colour, the pencil in blue
            let sc = Stroke::new(1.35, c);
            p.add(Shape::line(
                vec![
                    at(0.56, 0.86),
                    at(0.06, 0.86),
                    at(0.06, 0.14),
                    at(0.86, 0.14),
                    at(0.86, 0.46),
                ],
                sc,
            ));
            p.add(Shape::line(
                vec![at(0.06, 0.70), at(0.30, 0.48), at(0.46, 0.62)],
                sc,
            ));
            edit_pencil(p, r, s);
        }
        PIcon::Crop => {
            p.add(Shape::line(
                vec![at(0.26, 0.02), at(0.26, 0.74), at(0.98, 0.74)],
                Stroke::new(1.35, c),
            ));
            p.add(Shape::line(
                vec![at(0.02, 0.26), at(0.74, 0.26), at(0.74, 0.98)],
                s,
            ));
        }
        _ => paint(p, r, icon, c),
    }
}

/// Icon-only button of the tool bars. `active`: a toggle that is on.
/// Icon button of the toolbars: 32 × 30, icon 16, Subtle ground, radius 6; on = `subtle_selected`
/// (grey, as every toggled button of the w11ui apps), focus ring.
pub fn button(ui: &mut Ui, icon: PIcon, tip: &str, active: bool) -> Response {
    use w11ui::tokens as tk;
    let (rect, resp) =
        ui.allocate_exact_size(vec2(tk::ICON_BUTTON_W, tk::CONTROL_H), Sense::click());
    if ui.is_rect_visible(rect) {
        let v = ui.visuals();
        if let Some(f) = w11ui::icons::subtle_fill(ui, &resp, active) {
            ui.painter().rect_filled(rect, tk::RADIUS_MD, f);
        }
        if resp.has_focus() {
            tk::paint_focus(ui, rect, tk::RADIUS_MD);
        }
        let ir = Rect::from_center_size(rect.center(), vec2(16.0, 16.0));
        if ui.is_enabled() {
            paint_color(ui.painter(), ir, icon, v.text_color(), v.dark_mode);
        } else {
            paint(
                ui.painter(),
                ir,
                icon,
                v.weak_text_color().gamma_multiply(0.6),
            );
        }
    }
    resp.on_hover_text(tip)
}

/// Icon button of the status bar (shared look of every w11ui app): 28 × 24, icon 16, radius 4,
/// Subtle ground; on = `subtle_selected`, so the ground stays 4 off the bar's top and bottom.
pub fn status_button(ui: &mut Ui, icon: PIcon, tip: &str, active: bool) -> Response {
    let (rect, resp) =
        ui.allocate_exact_size(vec2(28.0, w11ui::tokens::CONTROL_H_COMPACT), Sense::click());
    if ui.is_rect_visible(rect) {
        let v = ui.visuals();
        if let Some(f) = w11ui::icons::subtle_fill(ui, &resp, active) {
            ui.painter().rect_filled(rect, w11ui::tokens::RADIUS_SM, f);
        }
        let ir = Rect::from_center_size(rect.center(), vec2(16.0, 16.0));
        if ui.is_enabled() {
            paint_color(ui.painter(), ir, icon, v.text_color(), v.dark_mode);
        } else {
            paint(
                ui.painter(),
                ir,
                icon,
                v.weak_text_color().gamma_multiply(0.6),
            );
        }
    }
    resp.on_hover_text(tip)
}

/// Round "previous / next" button floating over the photo.
pub fn nav_button(ui: &Ui, rect: Rect, left: bool, id: &str) -> Response {
    let resp = ui.interact(rect, ui.scope_id().with(id), Sense::click());
    let v = ui.visuals();
    let (fill, fg) = if v.dark_mode {
        (
            Color32::from_black_alpha(if resp.hovered() { 200 } else { 150 }),
            Color32::WHITE,
        )
    } else {
        (
            Color32::from_white_alpha(if resp.hovered() { 245 } else { 215 }),
            Color32::from_gray(30),
        )
    };
    ui.painter().rect_filled(rect, 6.0, fill);
    paint(
        ui.painter(),
        Rect::from_center_size(rect.center(), vec2(14.0, 14.0)),
        if left {
            PIcon::ChevronLeft
        } else {
            PIcon::ChevronRight
        },
        fg,
    );
    resp
}

/// Draw a texture into `rect`, turned by `quarter` turns clockwise.
pub fn photo(p: &egui::Painter, tex: egui::TextureId, rect: Rect, quarter: u8) {
    let uv = [
        pos2(0.0, 0.0),
        pos2(1.0, 0.0),
        pos2(1.0, 1.0),
        pos2(0.0, 1.0),
    ];
    let corners = [
        rect.left_top(),
        rect.right_top(),
        rect.right_bottom(),
        rect.left_bottom(),
    ];
    let mut mesh = egui::Mesh::with_texture(tex);
    for (i, c) in corners.iter().enumerate() {
        mesh.vertices.push(egui::epaint::Vertex {
            pos: *c,
            uv: uv[(i + 4 - quarter as usize % 4) % 4],
            color: Color32::WHITE,
        });
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    p.add(Shape::mesh(mesh));
}
