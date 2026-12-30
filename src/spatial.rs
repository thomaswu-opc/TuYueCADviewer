//! Read-only WCS geometry for the orbit viewport. This never replaces the
//! original two-dimensional paths used by measurements and BIM handoff.
use crate::{
    geo::*,
    scene::{Layer, Meta, Shape},
};
pub use acadrust::Vector3 as V;
use std::collections::HashMap;

pub fn dot(a: V, b: V) -> f64 {
    a.x * b.x + a.y * b.y + a.z * b.z
}
pub fn len(a: V) -> f64 {
    dot(a, a).sqrt()
}
pub fn valid(a: V) -> bool {
    a.x.abs() < 1e15 && a.y.abs() < 1e15 && a.z.abs() < 1e15
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Box3 {
    pub lo: V,
    pub hi: V,
}
impl Default for Box3 {
    fn default() -> Self {
        Self {
            lo: vec3(f64::INFINITY, f64::INFINITY, f64::INFINITY),
            hi: vec3(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY),
        }
    }
}
impl Box3 {
    pub fn ok(self) -> bool {
        valid(self.lo)
            && valid(self.hi)
            && self.lo.x <= self.hi.x
            && self.lo.y <= self.hi.y
            && self.lo.z <= self.hi.z
    }
    pub fn add(&mut self, p: V) {
        if !valid(p) {
            return;
        }
        self.lo = vec3(self.lo.x.min(p.x), self.lo.y.min(p.y), self.lo.z.min(p.z));
        self.hi = vec3(self.hi.x.max(p.x), self.hi.y.max(p.y), self.hi.z.max(p.z));
    }
    pub fn merge(&mut self, b: Self) {
        if b.ok() {
            self.add(b.lo);
            self.add(b.hi)
        }
    }
    pub fn center(self) -> V {
        if self.ok() {
            self.lo + (self.hi - self.lo) * 0.5
        } else {
            V::ZERO
        }
    }
    pub fn range(self) -> f64 {
        if self.ok() {
            len(self.hi - self.lo).max(1e-8)
        } else {
            1.
        }
    }
    pub fn spatial(self) -> bool {
        self.ok() && (self.hi.z - self.lo.z) > 1e-9 * self.range().max(1.)
    }
    pub fn corners(self) -> [V; 8] {
        std::array::from_fn(|i| {
            vec3(
                if i & 1 == 0 { self.lo.x } else { self.hi.x },
                if i & 2 == 0 { self.lo.y } else { self.hi.y },
                if i & 4 == 0 { self.lo.z } else { self.hi.z },
            )
        })
    }
}
pub struct Part {
    pub source: &'static str,
    pub id: String,
    pub kind: String,
    pub proxy: bool,
    pub layer: usize,
    pub parents: Vec<usize>,
    pub color: u32,
    pub tones: [u32; 4],
    pub bounds: Box3,
    pub edges: usize,
    pub faces: usize,
}
impl Part {
    pub fn representation(&self) -> &'static str {
        match (self.proxy, self.faces > 0, self.source) {
            (true, true, _) => "proxy_mesh",
            (true, false, _) => "proxy_edges",
            (_, _, "acis_wire_cache") => "cached_wire",
            (false, true, _) => "triangulated_faces",
            _ => "edges",
        }
    }
    pub fn description(&self) -> &'static str {
        match self.source {
            "acis_topology_recovery" => {
                return if self.faces > 0 {
                    "原生平面边界恢复"
                } else {
                    "原生直边恢复"
                };
            }
            "mesh_connectivity" => return "原网格面恢复",
            "acis_alternate" => {
                return if self.faces > 0 {
                    "备用实体编码面"
                } else {
                    "备用实体编码边线"
                };
            }
            "nurbs" => return "原生样条曲线",
            _ => (),
        }
        match self.representation() {
            "proxy_mesh" => "代理缓存面",
            "proxy_edges" => "代理缓存线",
            "cached_wire" => "实体缓存线框",
            "triangulated_faces" => "三角面",
            _ => "仅边线",
        }
    }
    pub fn visible(&self, layers: &[Layer]) -> bool {
        self.bounds.ok()
            && layers.get(self.layer).is_some_and(Layer::active)
            && self
                .parents
                .iter()
                .all(|&i| layers.get(i).is_some_and(Layer::active))
    }
}
pub struct Edge {
    pub a: V,
    pub b: V,
    pub key: u32,
}
pub struct Face {
    pub p: [V; 3],
    pub key: u32,
}
#[derive(Default)]
pub struct Model {
    pub sampling: crate::spatial_curve::Sampling,
    pub bodies: crate::spatial_solid::BodyStats,
    pub parts: Vec<Part>,
    pub lines: Vec<Edge>,
    pub faces: Vec<Face>,
    pub bounds: Box3,
    pub layer_counts: Vec<usize>,
    pub instances: Vec<(acadrust::Handle, Frame, Meta)>,
    pub arrays: std::collections::HashSet<acadrust::Handle>,
    pub placements: std::collections::BTreeMap<String, crate::spatial_instances::Placement>,
    pub placement_limit: bool,
    pub array_limit: bool,
    pub requested: bool,
    pub automatic: bool,
    pub truncated: bool,
    pub instance_limit: bool,
    pub missing: usize,
    pub wire_only: usize,
    pub planar_copy: bool,
    registry: HashMap<(String, usize, u32), u32>,
}
pub const NO_KEY: u32 = u32::MAX;
const MAX_PARTS: usize = 750_000;
const MAX_PRIMITIVES: usize = 4_000_000;
impl Model {
    pub fn proxy_stage(mm: Option<f64>) -> Self {
        let mut sampling = crate::spatial_curve::Sampling::default();
        sampling.set_unit(mm);
        Self {
            sampling,
            requested: true,
            ..Self::default()
        }
    }
    // Stage each proxy separately. Discard class-label envelopes and invalid
    // caches before their coordinates can affect fit, selection or exports.
    pub fn commit_proxy(&mut self, stage: Self) {
        if self.truncated || !stage.has_geometry() {
            return;
        }
        self.sampling.merge(&stage.sampling);
        self.requested |= stage.bounds.lo.z.abs() > 1e-9
            || stage.bounds.hi.z.abs() > 1e-9
            || !stage.faces.is_empty();
        let mapping = stage
            .parts
            .into_iter()
            .map(|part| {
                self.piece(
                    &Meta {
                        id: part.id,
                        proxy: if part.proxy {
                            part.kind.clone()
                        } else {
                            String::new()
                        },
                        layer: part.layer,
                        color: part.color,
                        parents: part.parents,
                        ..Default::default()
                    },
                    &part.kind,
                )
            })
            .collect::<Vec<_>>();
        for edge in stage.lines {
            if self.truncated {
                break;
            }
            self.line(mapping[edge.key as usize], edge.a, edge.b);
        }
        for tri in stage.faces {
            if self.truncated {
                break;
            }
            self.face(mapping[tri.key as usize], tri.p);
        }
        self.truncated |= stage.truncated;
    }
    pub fn has_geometry(&self) -> bool {
        self.bounds.ok() && (!self.lines.is_empty() || !self.faces.is_empty())
    }
    pub fn visible(&self, layers: &[Layer]) -> Box3 {
        let mut b = Box3::default();
        for obj in &self.parts {
            if obj.visible(layers) {
                b.merge(obj.bounds)
            }
        }
        b
    }
    pub fn finish(&mut self, layers: &[Layer]) {
        self.registry = HashMap::new();
        self.layer_counts = vec![0; layers.len()];
        // Layer-name classification is intentionally outside the drag loop.
        let mut palette = HashMap::<(usize, u32), [u32; 4]>::new();
        for part in &mut self.parts {
            if let Some(layer) = layers.get(part.layer) {
                part.tones = *palette.entry((part.layer, part.color)).or_insert_with(|| {
                    std::array::from_fn(|i| {
                        crate::render::layer_ink(&layer.name, part.color, i & 1 != 0, i & 2 != 0)
                    })
                });
            }
            if part.bounds.ok()
                && let Some(count) = self.layer_counts.get_mut(part.layer)
            {
                *count += 1
            }
        }
    }
    pub fn piece(&mut self, m: &Meta, kind: &str) -> u32 {
        if self.truncated {
            return NO_KEY;
        }
        let key = (m.id.clone(), m.layer, m.color);
        if let Some(&k) = self.registry.get(&key) {
            return k;
        }
        if self.parts.len() >= MAX_PARTS {
            self.truncated = true;
            return NO_KEY;
        }
        let k = self.parts.len() as u32;
        self.registry.insert(key, k);
        self.parts.push(Part {
            source: if !m.proxy.is_empty() {
                "proxy_graphics"
            } else if self.planar_copy {
                "planar_copy"
            } else {
                "cad_display"
            },
            id: m.id.clone(),
            kind: kind.to_string(),
            proxy: !m.proxy.is_empty(),
            layer: m.layer,
            parents: m.parents.clone(),
            color: m.color,
            tones: [0; 4],
            bounds: Box3::default(),
            edges: 0,
            faces: 0,
        });
        k
    }
    fn full(&mut self) -> bool {
        if self.faces.len() + self.lines.len() >= MAX_PRIMITIVES {
            self.truncated = true
        }
        self.truncated
    }
    pub fn line(&mut self, key: u32, a: V, b: V) {
        if !valid(a) || !valid(b) || self.full() {
            return;
        }
        let Some(g) = self.parts.get_mut(key as usize) else {
            return;
        };
        g.bounds.add(a);
        g.bounds.add(b);
        g.edges += 1;
        self.bounds.add(a);
        self.bounds.add(b);
        self.lines.push(Edge { a, b, key });
    }
    pub fn face(&mut self, key: u32, p: [V; 3]) {
        if self.full()
            || !p.iter().copied().all(valid)
            || len(cross(p[1] - p[0], p[2] - p[0])) <= 1e-20
        {
            return;
        }
        let Some(g) = self.parts.get_mut(key as usize) else {
            return;
        };
        for q in p {
            g.bounds.add(q);
            self.bounds.add(q)
        }
        g.faces += 1;
        self.faces.push(Face { key, p });
    }
    pub fn path(&mut self, k: u32, pts: &[V], closed: bool) {
        if pts.len() == 1 {
            self.line(k, pts[0], pts[0]);
            return;
        }
        for v in pts.windows(2) {
            if self.truncated {
                break;
            }
            self.line(k, v[0], v[1])
        }
        if closed && pts.len() > 2 && pts.first() != pts.last() {
            self.line(k, *pts.last().unwrap(), pts[0])
        }
    }
    pub fn ellipse(&mut self, k: u32, c: V, u: V, v: V, start: f64, span: f64) {
        if self.truncated || k == NO_KEY {
            return;
        }
        if !start.is_finite() || !valid(c) {
            self.sampling.unverified += 1;
            return;
        }
        let n = self.sampling.ellipse_steps(u, v, span);
        let full = (span.abs() - std::f64::consts::TAU).abs() < 1e-10;
        let at = |t: f64| c + u * t.cos() + v * t.sin();
        let mut prior = at(start);
        for i in 1..=n {
            if self.truncated {
                break;
            }
            let q = if full && i == n {
                at(start)
            } else {
                at(start + span * i as f64 / n as f64)
            };
            self.line(k, prior, q);
            prior = q;
        }
    }
    pub fn planar(items: &[Shape], layers: &[Layer], mm: Option<f64>) -> Self {
        let mut model = Self {
            planar_copy: true,
            ..Self::default()
        };
        model.sampling.set_unit(mm);
        for shape in items {
            if shape.suppressed || shape.raster.is_some() || shape.label.is_some() {
                continue;
            }
            if model.truncated {
                break;
            }
            if shape.approx {
                model.sampling.unverified += 1;
            }
            let k = model.piece(&shape.meta, &shape.kind);
            for path in &shape.paths {
                let to_v = |q: Pt| vec3(q.x, q.y, 0.);
                if path.knots.len() == 1 {
                    let q = to_v(path.knots[0].pt);
                    model.line(k, q, q)
                }
                for (a, b) in edges(&path.knots, path.closed) {
                    if let Some(arc) = Arc2::between(a.pt, b, a.bulge) {
                        model.ellipse(
                            k,
                            to_v(arc.c),
                            vec3(arc.r, 0., 0.),
                            vec3(0., arc.r, 0.),
                            arc.start,
                            arc.sweep,
                        )
                    } else {
                        model.line(k, to_v(a.pt), to_v(b))
                    }
                }
            }
        }
        model.finish(layers);
        model
    }
}
