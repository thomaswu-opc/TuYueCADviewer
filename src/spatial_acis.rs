//! Bounded, typed access to the source modeler records. Coordinates stay
//! local to the modeler until an instance is selected. Catalog indices
//! are the actual SAT/SAB record numbers, never display triangle indices.
use crate::{
    geo::{Frame, cross, vec3},
    spatial::{Model, V, dot, len, valid},
};
use acadrust::entities::acis::*;
use std::collections::HashMap;

pub const DOCUMENT_LIMIT: usize = 240_000;
pub const DEFINITION_LIMIT: usize = 65_536;

pub struct Feature {
    pub index: i32,
    pub kind: Box<str>,
    pub fields: Fields,
}
pub enum Fields {
    Links {
        to: Box<[(&'static str, i32)]>,
        reversed: Option<bool>,
        interval: Option<(f64, f64)>,
    },
    Vertex {
        point: i32,
        position: Option<V>,
    },
    Line {
        origin: V,
        direction: V,
    },
    Ellipse {
        center: V,
        normal: V,
        major: V,
        ratio: f64,
    },
    Plane {
        origin: V,
        normal: V,
        u: Option<V>,
    },
    Cone {
        center: V,
        axis: V,
        major: V,
        ratio: f64,
        sin_half: f64,
        cos_half: f64,
        radius: Option<f64>,
    },
    Sphere {
        center: V,
        radius: f64,
    },
    Torus {
        center: V,
        axis: V,
        major: f64,
        minor: f64,
    },
    Untyped,
}
fn sense(s: Sense) -> Option<bool> {
    Some(matches!(s, Sense::Reversed))
}
fn links(
    fields: &[(&'static str, SatPointer)],
    reversed: Option<bool>,
    interval: Option<(f64, f64)>,
) -> Fields {
    Fields::Links {
        to: fields
            .iter()
            .filter(|(_, p)| !p.is_null())
            .map(|&(name, p)| (name, p.0))
            .collect(),
        reversed,
        interval: interval.filter(|(s, e)| s.is_finite() && e.is_finite()),
    }
}
fn number(r: &SatRecord, k: usize) -> Option<f64> {
    r.token_float(k).filter(|v| v.is_finite())
}
fn triple(r: &SatRecord, k: usize) -> Option<V> {
    let v = vec3(number(r, k)?, number(r, k + 1)?, number(r, k + 2)?);
    valid(v).then_some(v)
}
fn vector(r: &SatRecord, k: usize) -> Option<V> {
    triple(r, k).filter(|&q| len(q) > 1e-15)
}
fn geometry(r: &SatRecord) -> Option<Fields> {
    // Do not invent coordinates or radii for absent numeric tokens.
    let v = |n| vector(r, n);
    let value = |n| number(r, n);
    let p = triple(r, 1)?;
    Some(match r.entity_type.as_str() {
        "straight-curve" => Fields::Line {
            origin: p,
            direction: v(4)?,
        },
        "ellipse-curve" => Fields::Ellipse {
            center: p,
            normal: v(4)?,
            major: v(7)?,
            ratio: value(10)?,
        },
        "plane-surface" => Fields::Plane {
            origin: p,
            normal: v(4)?,
            u: v(7),
        },
        "cone-surface" => Fields::Cone {
            center: p,
            axis: v(4)?,
            major: v(7)?,
            ratio: value(10)?,
            sin_half: value(13)?,
            cos_half: value(14)?,
            radius: value(15),
        },
        "sphere-surface" => Fields::Sphere {
            center: p,
            radius: value(4)?,
        },
        "torus-surface" => Fields::Torus {
            center: p,
            axis: v(4)?,
            major: value(7)?,
            minor: value(8)?,
        },
        _ => return None,
    })
}
pub fn read(doc: &SatDocument, r: &SatRecord) -> Option<Feature> {
    let fields = if let Some(t) = SatFace::from_record(r) {
        links(
            &[
                ("nextFace", t.next_face()),
                ("firstLoop", t.first_loop()),
                ("shell", t.shell()),
                ("surface", t.surface()),
            ],
            sense(t.sense()),
            None,
        )
    } else if let Some(t) = SatLoop::from_record(r) {
        links(
            &[
                ("nextLoop", t.next_loop()),
                ("firstCoedge", t.first_coedge()),
                ("face", t.face()),
            ],
            None,
            None,
        )
    } else if let Some(t) = SatCoedge::from_record(r) {
        links(
            &[
                ("next", t.next()),
                ("prev", t.prev()),
                ("partner", t.partner()),
                ("edge", t.edge()),
                ("ownerLoop", t.owner_loop()),
            ],
            sense(t.sense()),
            None,
        )
    } else if let Some(t) = SatEdge::from_record(r) {
        links(
            &[
                ("start", t.start_vertex()),
                ("end", t.end_vertex()),
                ("curve", t.curve()),
                ("coedge", t.coedge()),
            ],
            sense(t.sense()),
            t.parameters(),
        )
    } else if let Some(t) = SatVertex::from_record(r) {
        let point = t.point();
        let position = doc
            .resolve(point)
            .filter(|q| q.entity_type == "point")
            .and_then(|p| triple(p, 1));
        Fields::Vertex {
            point: point.0,
            position,
        }
    } else if let Some(t) = SatBody::from_record(r) {
        links(
            &[
                ("nextBody", t.next_body()),
                ("lump", t.lump()),
                ("wire", t.wire_body()),
                ("transform", t.transform()),
            ],
            None,
            None,
        )
    } else if let Some(t) = SatLump::from_record(r) {
        links(
            &[
                ("nextLump", t.next_lump()),
                ("shell", t.shell()),
                ("body", t.body()),
            ],
            None,
            None,
        )
    } else if let Some(t) = SatShell::from_record(r) {
        links(
            &[
                ("nextShell", t.next_shell()),
                ("face", t.face()),
                ("lump", t.lump()),
                ("wire", t.wire()),
            ],
            None,
            None,
        )
    } else if r.entity_type.ends_with("-curve") || r.entity_type.ends_with("-surface") {
        geometry(r).unwrap_or(Fields::Untyped)
    } else {
        return None;
    };
    Some(Feature {
        index: r.index,
        kind: r
            .entity_type
            .chars()
            .take(80)
            .collect::<String>()
            .into_boxed_str(),
        fields,
    })
}
impl Feature {
    fn link(&self, key: &str) -> Option<i32> {
        let Fields::Links { to, .. } = &self.fields else {
            return None;
        };
        to.iter().find(|(name, _)| *name == key).map(|(_, v)| *v)
    }
    fn reversed(&self) -> bool {
        matches!(
            self.fields,
            Fields::Links {
                reversed: Some(true),
                ..
            }
        )
    }
}
// Recover only explicit straight edges with two resolved source vertices,
// and single-loop planar faces whose directed coedges close exactly. Never
// fill holes, fit curved boundaries, or join open chains by proximity.
#[derive(Default)]
pub struct Recovery {
    pub edges: Vec<[V; 2]>,
    pub rings: Vec<Vec<V>>,
}
impl Recovery {
    pub fn build(records: &[Feature]) -> Self {
        let map = records
            .iter()
            .map(|t| (t.index, t))
            .collect::<HashMap<_, _>>();
        if records.len() != map.len() {
            return Self::default();
        }
        let follow = |t: &Feature, key: &str| map.get(&t.link(key)?).copied();
        let mut lines = HashMap::new();
        let mut out = Self::default();
        let vertex = |t: &Feature| match t.fields {
            Fields::Vertex {
                position: Some(p), ..
            } => Some(p),
            _ => None,
        };
        for e in records {
            if e.kind.as_ref() != "edge" {
                continue;
            }
            if let Some(c) = follow(e, "curve")
                && matches!(c.fields, Fields::Line { .. })
                && let Some(a) = follow(e, "start")
                && let Some(b) = follow(e, "end")
                && let (Some(pa), Some(pb)) = (vertex(a), vertex(b))
                && len(pa - pb) > 1e-12
            {
                lines.insert(e.index, (a.index, b.index, pa, pb));
                out.edges.push([pa, pb]);
            }
        }
        let mut work = records.len().saturating_mul(3);
        for face in records {
            if face.kind.as_ref() != "face" || work == 0 {
                continue;
            }
            let parse_ring = |work: &mut usize| -> Option<Vec<V>> {
                let surface = follow(face, "surface")?;
                let Fields::Plane { origin, normal, .. } = surface.fields else {
                    return None;
                };
                let l = follow(face, "firstLoop")?;
                if l.kind.as_ref() != "loop"
                    || l.link("nextLoop").is_some()
                    || l.link("face") != Some(face.index)
                {
                    return None;
                }
                let first = follow(l, "firstCoedge")?;
                let mut ce = first;
                let mut start = None;
                let mut last = None;
                let mut ring = Vec::new();
                loop {
                    if *work == 0 || ring.len() >= 16_384 {
                        return None;
                    }
                    *work -= 1;
                    if ce.kind.as_ref() != "coedge" || ce.link("ownerLoop") != Some(l.index) {
                        return None;
                    }
                    let &(a, b, pa, pb) = lines.get(&ce.link("edge")?)?;
                    let (a, b, p) = if ce.reversed() {
                        (b, a, pb)
                    } else {
                        (a, b, pa)
                    };
                    if last.is_some_and(|v| v != a) {
                        return None;
                    }
                    start.get_or_insert(a);
                    last = Some(b);
                    ring.push(p);
                    ce = follow(ce, "next")?;
                    if ce.index == first.index {
                        break;
                    }
                }
                if ring.len() < 3 || last != start {
                    return None;
                }
                let extent = ring.iter().map(|&q| len(q - ring[0])).fold(1., f64::max);
                if ring
                    .iter()
                    .any(|&p| dot(p - origin, normal).abs() > 1e-7 * extent * len(normal))
                {
                    return None;
                }
                let n = ring[1..].windows(2).fold(V::ZERO, |sum, w| {
                    sum + cross(w[0] - ring[0], w[1] - ring[0])
                });
                if (dot(n, normal) < 0.) != face.reversed() {
                    ring.reverse()
                }
                Some(ring)
            };
            if let Some(r) = parse_ring(&mut work) {
                out.rings.push(r)
            }
        }
        out
    }
    pub fn emit(&self, model: &mut Model, key: u32, f: Frame, need_edges: bool) {
        let mirrored = dot(cross(f.x, f.y), f.z) < 0.;
        let old = (model.faces.len(), model.lines.len());
        if need_edges {
            for &[a, b] in &self.edges {
                if model.truncated {
                    break;
                }
                model.line(key, f.at(a), f.at(b));
            }
        }
        for ring in &self.rings {
            if model.truncated {
                break;
            }
            let mut pts = ring.iter().map(|&q| f.at(q)).collect::<Vec<_>>();
            if mirrored {
                pts.reverse()
            }
            crate::spatial_mesh::polygon(model, key, &[pts]);
        }
        if old != (model.faces.len(), model.lines.len()) {
            model.parts[key as usize].source = "acis_topology_recovery";
            model.bodies.recovered += 1;
        }
    }
}
