//! CPU depth buffer shared by the window, snapshots and printing. Works
//! without a graphics device, including remote sessions and headless PCs.
use crate::{
    draw::{Canvas, R, r},
    geo::*,
    orbit::{Camera, Pick, Projection, Style},
    page::Page,
    render,
    spatial::*,
};

fn mix(a: u32, b: u32, t: f64) -> u32 {
    let t = t.clamp(0., 1.);
    let chan = |s: u32| {
        let x = ((a >> s) & 255) as f64;
        let y = ((b >> s) & 255) as f64;
        (x + (y - x) * t + 0.5) as u32
    };
    chan(16) << 16 | chan(8) << 8 | chan(0)
}
fn shade(base: u32, tri: [V; 3], pr: &Projection, paper: bool, selected: bool) -> u32 {
    let mut n = unit(cross(tri[1] - tri[0], tri[2] - tri[0]));
    if dot(n, pr.toward) < 0. {
        n = n * (-1.)
    }
    let light = pr.toward * 0.58 + pr.up * 0.70 - pr.right * 0.41;
    let lambert = dot(n, light).max(0.);
    let level = 0.32 + 0.54 * lambert + 0.11 * dot(n, pr.toward).abs();
    let low = if paper { 0x566977 } else { 0x162b3d };
    let face = if selected {
        0x47d6b0
    } else if paper {
        mix(base, 0xffffff, 0.58)
    } else {
        base
    };
    mix(low, face, level)
}
struct Raster {
    w: usize,
    h: usize,
    bgra: Vec<u8>,
    z: Vec<f32>,
    bias: f64,
}
impl Raster {
    fn new(w: usize, h: usize, background: u32, scale: f64) -> Self {
        let mut bgra = vec![0u8; w * h * 4];
        let pixel = (0xff000000 | background).to_le_bytes();
        for q in bgra.chunks_exact_mut(4) {
            q.copy_from_slice(&pixel)
        }
        Self {
            w,
            h,
            bgra,
            z: vec![f32::NEG_INFINITY; w * h],
            bias: 1.15 / scale.max(1e-15),
        }
    }
    #[inline(always)]
    fn put(&mut self, i: usize, color: u32) {
        self.bgra[4 * i..4 * i + 4].copy_from_slice(&(0xff000000 | color).to_le_bytes())
    }
    #[inline(always)]
    fn ink(&mut self, x: i32, y: i32, z: f64, color: u32, cover: f64) {
        if x < 0 || y < 0 || x as usize >= self.w || y as usize >= self.h || cover <= 0.01 {
            return;
        }
        let i = y as usize * self.w + x as usize;
        if z + self.bias < self.z[i] as f64 {
            return;
        }
        if cover > 0.65 {
            self.z[i] = self.z[i].max(z as f32);
        }
        if cover >= 0.995 {
            self.put(i, color)
        } else {
            let j = i * 4;
            let old = u32::from_le_bytes([self.bgra[j], self.bgra[j + 1], self.bgra[j + 2], 0]);
            self.put(i, mix(old, color, cover));
        }
    }
    fn face(&mut self, [a, b, c]: [V; 3], color: u32) {
        let ab = b - a;
        let ac = c - a;
        let d = ab.x * ac.y - ab.y * ac.x;
        if d.abs() < 1e-9 || !d.is_finite() {
            return;
        }
        let min_y = a.y.min(b.y).min(c.y).ceil().max(0.) as i32;
        let max_y = a.y.max(b.y).max(c.y).floor().min((self.h - 1) as f64) as i32;
        if max_y < min_y || a.x.max(b.x).max(c.x) < 0. || a.x.min(b.x).min(c.x) >= self.w as f64 {
            return;
        }
        let dz_x = (ab.z * ac.y - ac.z * ab.y) / d;
        let dz_y = (ac.z * ab.x - ab.z * ac.x) / d;
        let mut corners = [a, b, c];
        corners.sort_by(|a, b| a.y.total_cmp(&b.y));
        let [lo, mid, hi] = corners;
        let interp = |v: V, w: V, y: f64| {
            if (w.y - v.y).abs() < 1e-14 {
                v.x
            } else {
                v.x + (w.x - v.x) * ((y - v.y) / (w.y - v.y))
            }
        };
        for y in min_y..=max_y {
            let yf = y as f64;
            let left = interp(lo, hi, yf);
            let right = if yf < mid.y {
                interp(lo, mid, yf)
            } else {
                interp(mid, hi, yf)
            };
            let from = left.min(right).ceil().max(0.) as i32;
            let to = left.max(right).floor().min((self.w - 1) as f64) as i32;
            if from > to {
                continue;
            }
            let mut depth = a.z + (from as f64 - a.x) * dz_x + (yf - a.y) * dz_y;
            let off = y as usize * self.w;
            for x in from..=to {
                let index = off + x as usize;
                if (depth as f32) > self.z[index] {
                    self.z[index] = depth as f32;
                    self.put(index, color)
                }
                depth += dz_x;
            }
        }
    }
    fn line(&mut self, a: V, b: V, color: u32, strong: bool) {
        let Some([a, b]) = clip(a, b, self.w as f64, self.h as f64) else {
            return;
        };
        let v = b - a;
        let extent = v.x.abs().max(v.y.abs());
        if extent < 0.65 {
            let x = a.x.round() as i32;
            let y = a.y.round() as i32;
            for j in -1..=1 {
                for i in -1..=1 {
                    self.ink(
                        x + i,
                        y + j,
                        a.z.max(b.z),
                        color,
                        if i == 0 || j == 0 { 1. } else { 0.35 },
                    )
                }
            }
            return;
        }
        let steps = (extent.ceil() as usize).clamp(1, self.w.max(self.h) + 8);
        let inc = v * (1. / steps as f64);
        let across = v.x.abs() >= v.y.abs();
        let mut pt = a;
        for _ in 0..=steps {
            let (x, y) = if across { (pt.x, pt.y) } else { (pt.y, pt.x) };
            let xi = x.round() as i32;
            let yi = y.floor() as i32;
            let f = y - y.floor();
            let mut stroke = |off: i32, alpha: f64| {
                let (i, j) = if across {
                    (xi, yi + off)
                } else {
                    (yi + off, xi)
                };
                self.ink(i, j, pt.z, color, alpha)
            };
            if strong {
                stroke(-1, 1. - f);
                stroke(0, 1.);
                stroke(1, 1.);
                stroke(2, f);
            } else {
                stroke(0, (1.14 - f).min(1.));
                stroke(1, (0.14 + f).min(1.));
            }
            pt = pt + inc;
        }
    }
}
// Clip in projected space before stepping. A close zoom on a survey
// drawing can otherwise put a segment millions of pixels outside the view.
fn clip(a: V, b: V, w: f64, h: f64) -> Option<[V; 2]> {
    let v = b - a;
    let mut lo = 0f64;
    let mut hi = 1f64;
    for (p, d, max) in [(a.x, v.x, w), (a.y, v.y, h)] {
        if !p.is_finite() || !d.is_finite() {
            return None;
        }
        if d.abs() < 1e-14 {
            if p < -2. || p > max + 2. {
                return None;
            }
        } else {
            let t = (-2. - p) / d;
            let s = (max + 2. - p) / d;
            lo = lo.max(t.min(s));
            hi = hi.min(t.max(s));
            if lo > hi {
                return None;
            }
        }
    }
    Some([a + v * lo, a + v * hi])
}

pub fn draw(
    c: &Canvas,
    d: &Page,
    area: R,
    paper: bool,
    plain: bool,
    dragging: bool,
    selection: bool,
) {
    if area.w <= 1. || area.h <= 1. {
        return;
    }
    let model = &d.s.model;
    let selected = d.orbit.selected.filter(|_| selection).map(|hit| hit.index);
    let mode = d.orbit.style;
    let bg = if paper { render::PAPER } else { render::NIGHT };
    // Idle views use a denser buffer for antialiasing. Only pixel density
    // changes while orbiting; geometry is never replaced by a flat bitmap.
    let budget = if dragging {
        870_000.
    } else if selection {
        5_400_000.
    } else {
        13_000_000.
    };
    let factor = (budget / (area.w * area.h))
        .sqrt()
        .min(c.dpi * if dragging { 0.86 } else { 1.28 });
    let w = (area.w * factor).round().clamp(2., 16384.) as usize;
    let h = (area.h * factor).round().clamp(2., 16384.) as usize;
    let pr = d.orbit.camera.projector(r(0., 0., w as f64, h as f64));
    let mut pixels = Raster::new(w, h, bg, pr.scale);
    let colors = model
        .parts
        .iter()
        .enumerate()
        .map(|(i, g)| {
            if !g.visible(&d.s.layers) {
                return None;
            }
            let ink = g.tones[usize::from(paper) + 2 * usize::from(plain)];
            Some(if selected == Some(i) {
                if paper { 0x008469 } else { 0x66f4c9 }
            } else {
                ink
            })
        })
        .collect::<Vec<_>>();
    if mode != Style::Wire {
        for f in &model.faces {
            let id = f.key as usize;
            let Some(rgb) = colors[id] else { continue };
            let t = f.p.map(|p| pr.project(p));
            let ink = if mode == Style::Hidden {
                bg
            } else {
                shade(rgb, f.p, &pr, paper, selected == Some(id))
            };
            pixels.face(t, ink);
        }
    }
    // Retain a meaningful wire representation for a body with triangles
    // but no edge records. Faces that do supply CAD edges keep those edges.
    for tri in &model.faces {
        let i = tri.key as usize;
        let Some(rgb) = colors[i] else { continue };
        if model.parts[i].edges != 0 || mode == Style::Shaded && selected != Some(i) {
            continue;
        }
        let [a, b, c] = tri.p.map(|p| pr.project(p));
        let col = if mode == Style::Shaded {
            mix(rgb, bg, 0.4)
        } else {
            rgb
        };
        for (u, v) in [(a, b), (b, c), (c, a)] {
            pixels.line(u, v, col, false)
        }
    }
    for edge in &model.lines {
        let i = edge.key as usize;
        let Some(rgb) = colors[i] else { continue };
        let active = selected == Some(i);
        let ink = if !active && mode == Style::Shaded && model.parts[i].faces > 0 {
            if paper {
                mix(rgb, 0x101820, 0.4)
            } else {
                mix(rgb, 0xffffff, 0.26)
            }
        } else {
            rgb
        };
        pixels.line(pr.project(edge.a), pr.project(edge.b), ink, active);
    }
    let saved = c.state();
    c.clip(area);
    c.place_bgra(&pixels.bgra, w as u32, h as u32, area);
    c.restore(saved);
}

fn depth_at(point: Pt, [a, b, c]: [V; 3]) -> Option<f64> {
    let u = xy(b) - xy(a);
    let v = xy(c) - xy(a);
    let t = point - xy(a);
    let den = u.cross(v);
    if den.abs() < 1e-12 {
        return None;
    }
    let s = t.cross(v) / den;
    let r = u.cross(t) / den;
    if s < -1e-8 || r < -1e-8 || s + r > 1.00000001 {
        return None;
    }
    Some(a.z + (b.z - a.z) * s + (c.z - a.z) * r)
}
pub fn pick(
    model: &Model,
    layers: &[crate::scene::Layer],
    cam: Camera,
    mode: Style,
    view: R,
    pt: Pt,
) -> Option<Pick> {
    probe(model, layers, cam, mode, view, &[pt], false)
}

struct Ray {
    pt: Pt,
    foot: Pt,
    winner: Option<u32>,
    depth: f64,
    closest: f64,
}
impl Ray {
    fn new(pt: Pt) -> Self {
        Self {
            pt,
            foot: pt,
            winner: None,
            depth: f64::NEG_INFINITY,
            closest: 6.5,
        }
    }
    fn hit(&self, pr: &Projection) -> Option<Pick> {
        let index = self.winner? as usize;
        let point = pr.world(self.foot, self.depth);
        valid(point).then_some(Pick { index, point })
    }
}
// Project each candidate primitive just once for the cursor, last zoom
// focus and viewport center. Ordinary selections never use the soft radius.
pub fn probe(
    model: &Model,
    layers: &[crate::scene::Layer],
    cam: Camera,
    mode: Style,
    view: R,
    sites: &[Pt],
    soft: bool,
) -> Option<Pick> {
    let pr = cam.projector(view);
    let mut rays = sites.iter().copied().map(Ray::new).collect::<Vec<_>>();
    if rays.is_empty() {
        return None;
    }
    let radius = if soft {
        (view.w.min(view.h) * 0.12).clamp(12., 120.)
    } else {
        6.5
    };
    let intersects = |a: Pt, b: Pt| {
        sites.iter().any(|q| {
            q.x >= a.x - radius && q.x <= b.x + radius && q.y >= a.y - radius && q.y <= b.y + radius
        })
    };
    let shown = model
        .parts
        .iter()
        .map(|p| {
            if !p.visible(layers) {
                return false;
            }
            if p.faces + p.edges < 32 {
                return true;
            }
            let mut b = Bounds::default();
            for corner in p.bounds.corners() {
                b.extend(xy(pr.project(corner)))
            }
            intersects(b.lo, b.hi)
        })
        .collect::<Vec<_>>();
    let bias = 1.5 / pr.scale;
    if mode != Style::Wire {
        for tri in &model.faces {
            if !shown[tri.key as usize] {
                continue;
            }
            let t = tri.p.map(|q| pr.project(q));
            for ray in &mut rays {
                if let Some(z) = depth_at(ray.pt, t)
                    && z > ray.depth
                {
                    ray.depth = z;
                    ray.winner = Some(tri.key)
                }
            }
        }
    }
    let mut near_edge = None;
    let mut nearest = radius;
    let mut consider = |id: u32, a: V, b: V| {
        let min = p(a.x.min(b.x), a.y.min(b.y));
        let max = p(a.x.max(b.x), a.y.max(b.y));
        if !intersects(min, max) {
            return;
        }
        let v = xy(b) - xy(a);
        let den = v.dot(v);
        for ray in &mut rays {
            let pt = ray.pt;
            let t = if den > 1e-15 {
                (pt - xy(a)).dot(v) / den
            } else if a.z >= b.z {
                0.
            } else {
                1.
            };
            let near = a + (b - a) * t.clamp(0., 1.);
            let distance = xy(near).dist(pt);
            if distance > 6.5 {
                if soft && distance < nearest && view.inside(xy(near)) {
                    let point = pr.world(xy(near), near.z);
                    if valid(point) {
                        nearest = distance;
                        near_edge = Some(Pick {
                            index: id as usize,
                            point,
                        })
                    }
                }
                continue;
            }
            if near.z + bias < ray.depth {
                continue;
            }
            if near.z > ray.depth + bias || distance < ray.closest {
                ray.depth = near.z;
                ray.winner = Some(id);
                ray.foot = xy(near);
                ray.closest = distance;
            }
        }
    };
    for line in &model.lines {
        if shown[line.key as usize] {
            consider(line.key, pr.project(line.a), pr.project(line.b))
        }
    }
    if mode == Style::Wire {
        for tri in &model.faces {
            let id = tri.key as usize;
            if !shown[id] || model.parts[id].edges != 0 {
                continue;
            }
            let [a, b, c] = tri.p.map(|p| pr.project(p));
            for (p, q) in [(a, b), (b, c), (c, a)] {
                consider(tri.key, p, q)
            }
        }
    }
    rays.iter().find_map(|r| r.hit(&pr)).or(near_edge)
}

// Favor an actual edge endpoint within four logical pixels. Do not snap
// through a surface to a distant rear vertex of the same CAD part.
pub fn snap_vertex(m: &Model, cam: Camera, view: R, q: Pt, hit: Pick) -> Pick {
    let pr = cam.projector(view);
    let mut best = hit;
    let mut nearest = 4.0;
    let hit_z = pr.project(hit.point).z;
    let mut consider = |p: V| {
        let pt = pr.project(p);
        let dist = xy(pt).dist(q);
        if dist < nearest && (pt.z - hit_z).abs() * pr.scale <= 5.0 {
            nearest = dist;
            best.point = p;
        }
    };
    for e in &m.lines {
        if e.key as usize == hit.index {
            consider(e.a);
            consider(e.b);
        }
    }
    if m.parts[hit.index].edges == 0 {
        for f in &m.faces {
            if f.key as usize == hit.index {
                for p in f.p {
                    consider(p)
                }
            }
        }
    }
    best
}
pub fn guide(a: Pt, b: Pt, view: R) -> Option<[Pt; 2]> {
    let corner = p(view.x, view.y);
    let to = |q: Pt| vec3(q.x - view.x, q.y - view.y, 0.);
    clip(to(a), to(b), view.w, view.h).map(|line| line.map(|v| xy(v) + corner))
}
