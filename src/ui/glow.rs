//! The picture's colours around it, and running from the wide one into the page under it: what
//! it shows now, as the seek bar's small pictures have it, blurred to a few colours that glide
//! from one to the next with the video.

use std::collections::HashMap;

use egui::{Color32, Pos2, Rect, Vec2, pos2, vec2};

use super::App;
use crate::art::{ACROSS, Colours, DOWN};
use crate::backend::Req;

/// How fast it takes on new colours, per second.
const PACE: f32 = 2.6;
/// How strong it is beside the picture.
const STRONG: f32 = 0.62;
/// Of the wide picture's foot, how much gives way to the colours it runs into, points.
const MELT: f32 = 46.0;

#[derive(Default)]
pub(super) struct Glow {
    /// The sheets read so far, by address; `None` while one's on its way.
    sheets: HashMap<String, Option<Vec<Colours>>>,
    /// What it shows, and how much of it.
    now: Option<Colours>,
    shown: f32,
    /// When it was last drawn, and the video it's of.
    last: f64,
    of: u64,
}

fn mix(a: &Colours, b: &Colours, t: f32) -> Colours {
    std::array::from_fn(|i| std::array::from_fn(|k| a[i][k] + (b[i][k] - a[i][k]) * t))
}

/// The colour at `u`, `v`, 0 to 1 across and down, between the ones nearest.
fn at(c: &Colours, u: f32, v: f32) -> [f32; 3] {
    let (x, y) = ((u * ACROSS as f32 - 0.5).clamp(0.0, ACROSS as f32 - 1.0), (v * DOWN as f32 - 0.5).clamp(0.0, DOWN as f32 - 1.0));
    let (x0, y0) = (x as usize, y as usize);
    let (x1, y1) = ((x0 + 1).min(ACROSS - 1), (y0 + 1).min(DOWN - 1));
    // Eased, so there's no crease where one gives way to the next.
    let ease = |t: f32| t * t * (3.0 - 2.0 * t);
    let (tx, ty) = (ease(x - x0 as f32), ease(y - y0 as f32));
    std::array::from_fn(|k| {
        let (top, foot) = (egui::lerp(c[y0 * ACROSS + x0][k]..=c[y0 * ACROSS + x1][k], tx), egui::lerp(c[y1 * ACROSS + x0][k]..=c[y1 * ACROSS + x1][k], tx));
        egui::lerp(top..=foot, ty)
    })
}

fn ink([r, g, b]: [f32; 3], a: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(r as u8, g as u8, b as u8, (a.clamp(0.0, 1.0) * 255.0).round() as u8)
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl Glow {
    pub fn on_colours(&mut self, url: String, found: Vec<Colours>) {
        self.sheets.insert(url, Some(found));
    }

    /// The colours at `r`'s bottom, or anywhere over it, on a mesh of `rows`: how far down each
    /// is and how much it shows.
    fn strip(&self, painter: &egui::Painter, x: egui::Rangef, rows: &[(f32, f32)], c: &Colours) {
        const COLS: usize = 48;
        let mut mesh = egui::Mesh::default();
        for (i, (y, a)) in rows.iter().enumerate() {
            for k in 0..=COLS {
                let u = k as f32 / COLS as f32;
                mesh.colored_vertex(pos2(egui::lerp(x.min..=x.max, u), *y), ink(at(c, u, 1.0), a * self.shown));
                if i > 0 && k > 0 {
                    let n = (i * (COLS + 1) + k) as u32;
                    let up = n - (COLS as u32 + 1);
                    mesh.add_triangle(up - 1, up, n);
                    mesh.add_triangle(up - 1, n, n - 1);
                }
            }
        }
        painter.add(egui::Shape::mesh(mesh));
    }
}

/// Where a line round `r`, `out` from it, goes: its points, and how far across and down the
/// picture the colour of each is from.
fn ring(r: Rect, out: f32, radius: f32) -> Vec<(Pos2, Vec2)> {
    const SIDE: usize = 24;
    const TURN: usize = 8;
    let inner = r.shrink(radius);
    let far = radius + out;
    let mut line = Vec::with_capacity(4 * (SIDE + TURN));
    for (corner, from, next, turn) in [
        (inner.left_top(), inner.left_top(), inner.right_top(), 1.5f32),
        (inner.right_top(), inner.right_top(), inner.right_bottom(), 0.0),
        (inner.right_bottom(), inner.right_bottom(), inner.left_bottom(), 0.5),
        (inner.left_bottom(), inner.left_bottom(), inner.left_top(), 1.0),
    ] {
        let pi = std::f32::consts::PI;
        // The corner before the side, then along it.
        for i in 0..TURN {
            let angle = (turn - 0.5 + 0.5 * i as f32 / TURN as f32) * pi;
            line.push(corner + Vec2::angled(angle) * far);
        }
        for i in 0..SIDE {
            line.push(from.lerp(next, i as f32 / SIDE as f32) + Vec2::angled(turn * pi) * far);
        }
    }
    line.into_iter().map(|p| (p, vec2(((p.x - r.left()) / r.width()).clamp(0.0, 1.0), ((p.y - r.top()) / r.height()).clamp(0.0, 1.0)))).collect()
}

impl App {
    /// Takes on the colours of what the video shows now.
    fn glow_on(&mut self, ctx: &egui::Context, now: f64) -> bool {
        let g = &mut self.glow;
        let dt = ((now - std::mem::replace(&mut g.last, now)) as f32).clamp(0.0, 0.1);
        if g.of != self.asks {
            g.of = self.asks;
            g.sheets.clear();
        }
        let wanted = self.ambient && !self.flat_bg;
        let secs = self.seek_drag.unwrap_or(self.player.position().as_secs_f32());
        let mut aim = None;
        if let Some(b) = self.along.board.as_ref().filter(|_| wanted) {
            let mut one = |secs: f32| {
                let (url, n, lie, t) = b.place(secs);
                match g.sheets.get(&url) {
                    Some(sheet) => sheet.as_ref().and_then(|s| s.get(n as usize)).map(|c| (*c, t)),
                    None => {
                        g.sheets.insert(url.clone(), None);
                        self.backend.request(Req::Colours { url, lie });
                        None
                    }
                }
            };
            aim = one(secs).map(|(c, t)| one(secs + b.every()).map_or(c, |(next, _)| mix(&c, &next, t)));
        }
        let to = if aim.is_some() { 1.0 } else if wanted && g.now.is_some() { g.shown } else { 0.0 };
        let k = 1.0 - (-PACE * dt).exp();
        g.shown += (to - g.shown) * k;
        let mut settled = (to - g.shown).abs() < 0.01;
        if let Some(aim) = aim {
            let was = g.now.unwrap_or(aim);
            settled &= was.iter().flatten().zip(aim.iter().flatten()).all(|(a, b)| (a - b).abs() < 1.0);
            g.now = Some(mix(&was, &aim, k));
        }
        if !settled {
            ctx.request_repaint_after(std::time::Duration::from_millis(33));
        }
        g.shown > 0.004 && g.now.is_some()
    }

    /// Round the picture at `r`.
    pub(super) fn glow_around(&mut self, painter: &egui::Painter, r: Rect, radius: f32, now: f64) {
        const RINGS: usize = 14;
        if !self.glow_on(painter.ctx(), now) {
            return;
        }
        let Some(c) = self.glow.now else { return };
        let far = (r.height() * 0.16).clamp(36.0, 130.0);
        let mut mesh = egui::Mesh::default();
        let mut round = 0;
        for i in 0..=RINGS {
            let t = i as f32 / RINGS as f32;
            // From a little under the picture's edge, whose own is soft.
            let line = ring(r, far * t - if i == 0 { 1.0 } else { 0.0 }, radius.max(2.0));
            round = line.len() as u32;
            for (p, uv) in line {
                mesh.colored_vertex(p, ink(at(&c, uv.x, uv.y), STRONG * (1.0 - smooth(t)).powf(1.3) * self.glow.shown));
            }
        }
        for i in 0..RINGS as u32 {
            for k in 0..round {
                let (a, b) = (i * round + k, i * round + (k + 1) % round);
                mesh.add_triangle(a, b, a + round);
                mesh.add_triangle(b, b + round, a + round);
            }
        }
        painter.add(egui::Shape::mesh(mesh));
    }

    /// Under the wide picture at `r`, down the page.
    pub(super) fn glow_under(&mut self, painter: &egui::Painter, r: Rect, foot: f32, now: f64) {
        const ROWS: usize = 24;
        if !self.glow_on(painter.ctx(), now) {
            return;
        }
        let Some(c) = &self.glow.now else { return };
        let tall = (foot - r.bottom()).clamp(120.0, 420.0);
        let rows: Vec<(f32, f32)> = (0..=ROWS).map(|i| i as f32 / ROWS as f32).map(|t| (r.bottom() + tall * t, 1.0 - 0.9 * smooth(t))).collect();
        self.glow.strip(painter, r.x_range(), &rows, c);
        // Text has to be read on it.
        let shade = egui::Shape::rect_filled(Rect::from_min_max(r.left_bottom(), pos2(r.right(), foot)), 0.0, Color32::from_black_alpha((90.0 * self.glow.shown) as u8));
        painter.add(shade);
    }

    /// Over the wide picture's own foot: it gives way to what's under it, so there's no edge.
    pub(super) fn glow_melt(&self, painter: &egui::Painter, r: Rect) {
        const ROWS: usize = 16;
        let Some(c) = &self.glow.now else { return };
        if self.glow.shown <= 0.004 {
            return;
        }
        let row = |i: usize| i as f32 / ROWS as f32;
        // As dark at the edge as the page is there.
        let dim = c.map(|c| c.map(|v| v * (1.0 - 90.0 / 255.0)));
        let rows: Vec<(f32, f32)> = (0..=ROWS).map(|i| (r.bottom() - MELT * (1.0 - row(i)), smooth(row(i)))).collect();
        self.glow.strip(painter, r.x_range(), &rows, &dim);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_run_into_each_other() {
        let c: Colours = std::array::from_fn(|i| [(i % ACROSS) as f32 * 30.0, (i / ACROSS) as f32 * 50.0, 7.0]);
        assert_eq!((at(&c, 0.0, 0.0), at(&c, 1.0, 1.0)), ([0.0, 0.0, 7.0], [210.0, 200.0, 7.0]));
        let mut before = -1.0;
        for i in 0..=200 {
            let red = at(&c, i as f32 / 200.0, 0.5)[0];
            assert!(red >= before && red - before < 4.0, "a step at {i}");
            before = red;
        }
        assert_eq!(mix(&c, &c, 0.4), c);
    }

    #[test]
    fn the_line_round_the_picture_is_as_far_from_it_all_the_way() {
        let r = Rect::from_min_size(pos2(50.0, 40.0), vec2(640.0, 360.0));
        for (p, uv) in ring(r, 20.0, 12.0) {
            let off = p - p.clamp(r.shrink(12.0).min, r.shrink(12.0).max);
            assert!((off.length() - 32.0).abs() < 0.1, "{p:?}");
            assert!((0.0..=1.0).contains(&uv.x) && (0.0..=1.0).contains(&uv.y));
        }
    }
}
