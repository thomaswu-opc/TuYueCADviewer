use crate::geo::*;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap},
    f64::consts::{PI, TAU},
    path::PathBuf,
};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Layer {
    pub name: String,
    pub color: u32,
    pub initial: bool,
    #[serde(default)]
    pub source_off: bool,
    #[serde(default)]
    pub source_frozen: bool,
    #[serde(default)]
    pub source_locked: bool,
    pub on: bool,
    #[serde(default)]
    pub frozen: bool,
    pub count: usize,
}
impl Layer {
    pub fn active(&self) -> bool {
        self.on && !self.frozen
    }
    pub fn show(&mut self) {
        self.on = true;
        self.frozen = false;
    }
    pub fn short(&self) -> &str {
        self.name.split("$0$").last().unwrap_or(&self.name)
    }
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Meta {
    pub id: String,
    pub layer: usize,
    pub parents: Vec<usize>,
    pub block: String,
    pub color: u32,
    pub proxy: String,
    #[serde(skip)]
    pub reference: Option<(usize, std::sync::Arc<PathBuf>)>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Label {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub family: String,
    pub value: String,
    pub origin: Pt,
    pub angle: f64,
    pub size: f64,
    pub width: f64,
    pub align: i8,
    pub valign: i8,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Track {
    pub knots: Vec<Knot>,
    pub closed: bool,
}
impl Track {
    pub fn line(a: Pt, b: Pt) -> Self {
        Self::new(vec![a, b], false)
    }
    pub fn new(ps: Vec<Pt>, closed: bool) -> Self {
        Self {
            knots: ps.into_iter().map(Knot::from).collect(),
            closed,
        }
    }
    pub fn bounds(&self) -> Bounds {
        let mut b = Bounds::default();
        for k in &self.knots {
            b.extend(k.pt)
        }
        for (a, e) in edges(&self.knots, self.closed) {
            if let Some(arc) = Arc2::between(a.pt, e, a.bulge) {
                arc.bound(&mut b);
            }
        }
        b
    }

    pub fn from_arc(arc: Arc2) -> Self {
        let circle = arc.sweep.abs() >= TAU - 1e-9;
        let n = if circle { 4 } else { 1 };
        let bulge = (arc.sweep / (4. * n as f64)).tan();
        let mut knots: Vec<Knot> = (0..n)
            .map(|i| Knot {
                pt: arc.at(i as f64 / n as f64),
                bulge,
            })
            .collect();
        if !circle {
            knots.push(arc.at(1.).into())
        }
        Self {
            knots,
            closed: circle,
        }
    }
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Shape {
    #[serde(skip)]
    pub proxy_origin: Option<usize>,
    #[serde(skip)]
    pub raster: Option<std::sync::Arc<crate::raster::Picture>>,
    #[serde(skip)]
    pub image_name: String,
    #[serde(default)]
    pub suppressed: bool,
    #[serde(default)]
    pub stroke: f64,
    pub meta: Meta,
    pub kind: String,
    pub paths: Vec<Track>,
    pub label: Option<Label>,
    pub filled: bool,
    pub radius: Option<f64>,
    pub bounds: Bounds,
    pub anchors: Vec<(String, Pt)>,
    pub approx: bool,
    pub actual: Option<f64>,
    pub hatch: Option<(f64, f64)>,
    #[serde(default)]
    pub hatch_style: u8,
    #[serde(default)]
    pub hatch_uncertain: bool,
    #[serde(default)]
    pub hatch_ignored_loops: usize,
}
impl Shape {
    pub fn name(&self) -> &str {
        match self.kind.as_str() {
            "IMAGE" => "外链图片",
            "OLE2FRAME" => "嵌入对象",
            "PDF_IMAGE" => "PDF 位图",
            "LINE" => "直线",
            "ARC" => "圆弧",
            "CIRCLE" => "圆",
            "ELLIPSE" => "椭圆",
            "LWPOLYLINE" | "POLYLINE" | "POLYLINE3D" => "多段线",
            "SOLID" => "实心面",
            "3DFACE" => "三维面",
            "TEXT" => "文字",
            "MTEXT" => "多行文字",
            "POINT" => "点",
            "HATCH" => "填充",
            "DIMENSION" => "标注",
            "ATTRIB" => "属性文字",
            "SPLINE" => "样条曲线",
            other => other,
        }
    }
    pub fn short_id(&self) -> &str {
        self.meta.id.rsplit('/').next().unwrap_or(&self.meta.id)
    }
    pub fn new(m: &Meta, kind: &str) -> Self {
        Self {
            kind: kind.to_string(),
            meta: m.clone(),
            ..Default::default()
        }
    }
    pub fn path(m: &Meta, kind: &str, t: Track) -> Self {
        let mut s = Self::new(m, kind);
        s.paths.push(t);
        s
    }
    pub fn text(m: &Meta, kind: &str, l: Label) -> Self {
        let mut s = Self::new(m, kind);
        let h = l.size.abs().max(0.01);
        let n = l.value.lines().count().max(1);
        let w = l
            .value
            .lines()
            .map(|t| {
                t.chars()
                    .map(|c| if c.is_ascii() { 0.60 } else { 1.0 })
                    .sum::<f64>()
            })
            .fold(1., f64::max)
            * h
            * l.width;
        let height = n as f64 * h * 1.30;
        for x in [0., 1.] {
            for y in [0., 1.] {
                s.bounds.extend(
                    l.origin
                        + p(
                            (x - 0.5 * l.align as f64) * w,
                            (y - 0.5 * l.valign as f64) * height,
                        )
                        .rotate(l.angle),
                );
            }
        }
        s.anchors.push(("插入点".into(), l.origin));
        s.label = Some(l);
        s
    }
    pub fn ellipse(m: &Meta, kind: &str, c: Pt, u: Pt, v: Pt, start: f64, sweep: f64) -> Self {
        let whole = sweep.abs() >= TAU - 1e-9;
        let mut s = Self::new(m, kind);
        let r = u.len();
        let equal = (r - v.len()).abs() <= 1e-9 * r && u.dot(v).abs() <= 1e-9 * r * r;
        let q = |t: f64| c + u * t.cos() + v * t.sin();
        if equal && r > 1e-10 {
            let arc = Arc2 {
                c,
                r,
                start: (q(start) - c).angle(),
                sweep: sweep * u.cross(v).signum(),
            };
            s.radius = Some(r);
            s.paths.push(Track::from_arc(arc));
            for i in 0..4 {
                let t = i as f64 * PI / 2.;
                if arc.covers(t) {
                    s.anchors.push(("象限点".into(), c + Pt::polar(t, r)));
                }
            }
        } else {
            let steps = ((sweep.abs() * ((u.len().max(v.len()) / 0.08).sqrt()).clamp(32., 768.))
                .ceil() as usize)
                .clamp(12, 4096);
            let pts = (0..steps + usize::from(!whole))
                .map(|i| q(start + sweep * i as f64 / steps as f64))
                .collect();
            s.paths.push(Track::new(pts, whole));
            s.approx = true;
        }
        if !whole {
            s.anchors.push(("端点".into(), q(start)));
            s.anchors.push(("端点".into(), q(start + sweep)));
            s.anchors.push(("中点".into(), q(start + sweep * 0.5)));
        }
        s.anchors.push(("圆心".into(), c));
        s
    }
    pub fn visible(&self, layers: &[Layer]) -> bool {
        if self.suppressed {
            return false;
        }
        layers[self.meta.layer].active() && self.meta.parents.iter().all(|&j| layers[j].active())
    }
    pub fn finish(&mut self) -> bool {
        let generate = self.anchors.is_empty() && self.kind != "HATCH";
        for t in &self.paths {
            if t.knots
                .iter()
                .any(|k| !k.pt.valid() || !k.bulge.is_finite())
            {
                return false;
            }
            self.bounds.union(t.bounds());
            if !generate {
                continue;
            }
            if self.approx {
                if let Some(k) = t.knots.first() {
                    self.anchors.push(("端点".into(), k.pt));
                }
                if let Some(k) = t.knots.last() {
                    self.anchors.push(("端点".into(), k.pt));
                }
                continue;
            }
            for k in &t.knots {
                self.anchors.push((
                    (if self.kind == "POINT" {
                        "点"
                    } else {
                        "端点"
                    })
                    .into(),
                    k.pt,
                ));
            }
            for (a, b) in edges(&t.knots, t.closed) {
                if let Some(arc) = Arc2::between(a.pt, b, a.bulge) {
                    self.anchors.push(("圆心".into(), arc.c));
                    self.anchors.push(("中点".into(), arc.at(0.5)));
                } else {
                    self.anchors.push(("中点".into(), (a.pt + b) * 0.5));
                }
            }
        }
        self.anchors.retain(|(_, p)| p.valid());
        self.bounds.valid()
    }
    pub fn length(&self) -> f64 {
        self.paths
            .iter()
            .map(|t| measures(&t.knots, t.closed).0)
            .sum()
    }
    pub fn nearest(&self, q: Pt, tol: f64) -> Option<Hit> {
        let mut best = None;
        let mut d = tol;
        if let Some(l) = &self.label
            && self.bounds.contains(q)
        {
            d = tol * 0.55;
            best = Some(Hit {
                distance: d,
                pt: l.origin,
                ..Default::default()
            });
        }
        let mut inside = false;
        for (j, t) in self.paths.iter().enumerate() {
            if t.knots.len() == 1 && q.dist(t.knots[0].pt) < d {
                d = q.dist(t.knots[0].pt);
                best = Some(Hit {
                    distance: d,
                    pt: t.knots[0].pt,
                    track: j,
                    ..Default::default()
                });
            }
            for (k, (a, b)) in edges(&t.knots, t.closed).enumerate() {
                let h = if let Some(arc) = Arc2::between(a.pt, b, a.bulge) {
                    arc.nearest(q)
                } else {
                    project(a.pt, b, q, true)
                };
                if h.dist(q) < d {
                    d = h.dist(q);
                    best = Some(Hit {
                        distance: d,
                        pt: h,
                        track: j,
                        seg: k,
                        ..Default::default()
                    });
                }
                if self.filled
                    && (a.pt.y > q.y) != (b.y > q.y)
                    && q.x < (b.x - a.pt.x) * (q.y - a.pt.y) / (b.y - a.pt.y) + a.pt.x
                {
                    inside = !inside;
                }
            }
        }
        if inside && best.is_none() {
            best = Some(Hit {
                distance: tol * 0.95,
                pt: q,
                ..Default::default()
            });
        }
        best
    }
}
#[derive(Clone, Copy, Debug, Default)]
pub struct Hit {
    pub item: usize,
    pub track: usize,
    pub seg: usize,
    pub pt: Pt,
    pub distance: f64,
}
#[derive(Default, Clone)]
pub(crate) struct Index {
    nodes: Vec<(Bounds, usize, usize, usize)>,
    ids: Vec<usize>,
}
impl Index {
    fn create(shapes: &[Shape]) -> Self {
        let mut s = Self {
            nodes: Vec::new(),
            ids: (0..shapes.len()).collect(),
        };
        s.build(shapes, 0, shapes.len());
        s
    }
    fn build(&mut self, shapes: &[Shape], start: usize, end: usize) {
        let mut b = Bounds::default();
        for &idx in &self.ids[start..end] {
            b.union(shapes[idx].bounds)
        }
        let at = self.nodes.len();
        self.nodes.push((b, start, end, 0));
        if end - start > 20 {
            let size = b.size();
            let half = (end - start) / 2;
            let val = |&i: &usize| {
                let mid = shapes[i].bounds.center();
                if size.x >= size.y { mid.x } else { mid.y }
            };
            self.ids[start..end].select_nth_unstable_by(half, |a, b| val(a).total_cmp(&val(b)));
            self.build(shapes, start, start + half);
            self.build(shapes, start + half, end);
        }
        self.nodes[at].3 = self.nodes.len();
    }
    fn find(&self, s: &Scene, q: Bounds, mut action: impl FnMut(usize)) {
        let mut i = 0;
        while i < self.nodes.len() {
            let (b, l, r, after) = self.nodes[i];
            if !b.touches(q) {
                i = after;
                continue;
            }
            if after == i + 1 {
                for &j in &self.ids[l..r] {
                    let e = &s.items[j];
                    if e.bounds.touches(q) && e.visible(&s.layers) {
                        action(j)
                    }
                }
            }
            i += 1;
        }
    }
}
/// One expanded proxy occurrence. A partially decoded cache can also supply display shapes.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyRecord {
    pub id: String,
    pub class: String,
    pub layer: String,
    pub status: &'static str,
    pub reason: &'static str,
    pub first_index: Option<usize>,
    pub shape_count: usize,
    pub ignored_records: usize,
    pub details: ProxyAudit,
}
#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyAudit {
    pub cache_bytes: usize,
    pub record_count: usize,
    pub unapplied: BTreeMap<u32, usize>,
    pub other_unapplied: usize,
    pub text_encoding_issues: usize,
    pub framing_error: Option<String>,
    pub extent_hint: Option<Bounds>,
}
#[derive(Clone, Debug)]
pub struct Reference {
    pub name: String,
    pub path: String,
    pub frame: Frame,
    pub parent: Meta,
    pub loaded: Option<std::sync::Arc<PathBuf>>,
}
#[derive(Default)]
pub struct Scene {
    pub model: crate::spatial::Model,
    pub fonts: Vec<(String, String, String, String)>,
    pub project: Option<crate::project::OpenProject>,
    pub image_bytes: usize,
    pub references: Vec<Reference>,
    pub layouts: Vec<(String, String, usize)>,
    pub space: Option<String>,
    pub attached: Option<crate::measure::Review>,
    pub source_hash: Option<String>,
    pub proxy_log: Vec<ProxyRecord>,
    pub code_page: String,
    pub proxy_occurrences: usize,
    pub src: PathBuf,
    pub name: String,
    pub hash: String,
    pub version: String,
    pub unit_code: i16,
    pub raw: usize,
    pub inserts: usize,
    pub proxy: usize,
    pub missing: usize,
    pub shown: usize,
    pub issues: BTreeMap<String, usize>,
    pub details: Vec<String>,
    pub layers: Vec<Layer>,
    pub items: Vec<Shape>,
    pub all: Bounds,
    pub focus: Bounds,
    pub ms: f64,
    pub read_ms: f64,
    pub layer_ids: HashMap<String, usize>,
    pub(crate) idx: Index,
    pub(crate) centers: Vec<(usize, Pt)>,
    pub(crate) points: usize,
}
impl Scene {
    pub fn unit(&self) -> (&'static str, Option<f64>) {
        match self.unit_code {
            1 => ("in", Some(25.4)),
            2 => ("ft", Some(304.8)),
            3 => ("mi", Some(1609344.)),
            4 => ("mm", Some(1.)),
            5 => ("cm", Some(10.)),
            6 => ("m", Some(1000.)),
            7 => ("km", Some(1e6)),
            8 => ("μin", Some(0.0000254)),
            9 => ("mil", Some(0.0254)),
            10 => ("yd", Some(914.4)),
            11 => ("Å", Some(1e-7)),
            12 => ("nm", Some(1e-6)),
            13 => ("μm", Some(0.001)),
            14 => ("dm", Some(100.)),
            15 => ("dam", Some(1e4)),
            16 => ("hm", Some(1e5)),
            21 => ("US ft", Some(1200000. / 3937.)),
            _ => ("图纸单位", None),
        }
    }
    pub fn note(&mut self, why: &str, detail: String) {
        *self.issues.entry(why.to_string()).or_default() += 1;
        if !detail.is_empty() && self.details.len() < 160 {
            self.details.push(detail);
        }
    }
    pub fn layer(&mut self, name: &str, ink: u32, on: bool) -> usize {
        if let Some(&n) = self.layer_ids.get(name) {
            return n;
        }
        let i = self.layers.len();
        self.layers.push(Layer {
            name: name.into(),
            color: ink,
            initial: on,
            source_off: !on,
            source_frozen: false,
            source_locked: false,
            frozen: false,
            on,
            count: 0,
        });
        self.layer_ids.insert(name.to_owned(), i);
        i
    }
    pub fn push(&mut self, mut item: Shape) -> Result<(), String> {
        self.points += item.paths.iter().map(|p| p.knots.len()).sum::<usize>();
        if self.points > 7_000_000 || self.items.len() >= 1_500_000 {
            return Err("展开后图元过多，请分图后查看。".into());
        }
        if !item.finish() {
            self.note("无效或空几何", item.meta.id);
            return Ok(());
        }
        if let Some(img) = &item.raster {
            let n = img.pixels.len();
            if self.image_bytes + n > 256 * 1024 * 1024 {
                self.note("图像预览超出 256 MiB，仅保留位置", item.meta.id.clone());
                item.raster = None;
            } else {
                self.image_bytes += n
            }
        }
        self.layers[item.meta.layer].count += 1;
        for (kind, p) in &item.anchors {
            if kind == "圆心" && !item.bounds.contains(*p) {
                self.centers.push((self.items.len(), *p));
            }
        }
        self.items.push(item);
        Ok(())
    }
    pub fn visible_bounds(&self) -> Bounds {
        let mut b = Bounds::default();
        for item in &self.items {
            if item.visible(&self.layers) {
                b.union(item.bounds)
            }
        }
        b
    }
    pub fn finish(&mut self) {
        self.all = self.visible_bounds();
        if !self.all.valid() {
            for item in &self.items {
                self.all.union(item.bounds)
            }
        }
        if !self.all.valid() {
            self.all = Bounds::new(p(-50., -50.), p(50., 50.))
        }
        self.focus = self.all;
        let mut xs = Vec::new();
        let mut ys = Vec::new();
        for item in &self.items {
            if item.visible(&self.layers) {
                let c = item.bounds.center();
                xs.push(c.x);
                ys.push(c.y);
            }
        }
        if xs.len() > 250 {
            xs.sort_unstable_by(f64::total_cmp);
            ys.sort_unstable_by(f64::total_cmp);
            let k = xs.len() / 100;
            let main = Bounds::new(
                p(xs[k], ys[k]),
                p(xs[xs.len() - 1 - k], ys[ys.len() - 1 - k]),
            );
            if main.span() > 0. && self.all.span() > 1.7 * main.span() {
                let clip = main.grow(main.span() * 0.14);
                let mut b = Bounds::default();
                for it in &self.items {
                    if it.visible(&self.layers)
                        && clip.contains(it.bounds.lo)
                        && clip.contains(it.bounds.hi)
                    {
                        b.union(it.bounds);
                    }
                }
                if b.valid() && b.span() > 0. {
                    self.focus = b
                }
            }
        }
        self.idx = Index::create(&self.items);
    }
    pub fn range(&self, b: Bounds) -> Vec<usize> {
        let mut ids = Vec::new();
        self.idx.find(self, b, |i| ids.push(i));
        ids.sort_unstable();
        ids
    }
    pub fn hit(&self, q: Pt, tol: f64, geometry_only: bool) -> Option<Hit> {
        let mut h = None;
        let mut d = tol;
        self.idx.find(self, Bounds::new(q, q).grow(tol), |i| {
            let it = &self.items[i];
            if geometry_only && (it.paths.is_empty() || it.kind == "POINT") {
                return;
            }
            if let Some(mut n) = it.nearest(q, d) {
                n.item = i;
                d = n.distance;
                h = Some(n);
            }
        });
        h
    }
    pub fn snap(&self, q: Pt, r: f64) -> Option<(String, Pt)> {
        let query = Bounds::new(q, q).grow(r);
        let mut result = None;
        let mut best = r;
        let mut segs = Vec::new();
        let mut test = |name: &str, pt: Pt| {
            let d = q.dist(pt);
            let weighted = if name == "端点" || name == "交点" {
                d * 0.90
            } else {
                d
            };
            if d <= r && weighted < best {
                best = weighted;
                result = Some((name.to_string(), pt));
            }
        };
        self.idx.find(self, query, |i| {
            let it = &self.items[i];
            for (name, pt) in &it.anchors {
                test(name, *pt);
            }
            if !it.approx && it.kind != "HATCH" {
                for t in &it.paths {
                    for (a, b) in edges(&t.knots, t.closed) {
                        if segs.len() >= 40 {
                            break;
                        }
                        let seg = Segment2::from_knot(a, b);
                        if (seg.arc.is_some() || Bounds::new(a.pt, b).touches(query))
                            && seg.nearest(q).dist(q) < r
                        {
                            segs.push(seg);
                        }
                    }
                }
            }
        });
        for (i, &first) in segs.iter().enumerate() {
            for &second in &segs[i + 1..] {
                first.intersections(second, |x| test("交点", x))
            }
        }
        for &(i, c) in &self.centers {
            if self.items[i].visible(&self.layers) {
                test("圆心", c)
            }
        }
        result
    }
    pub fn search(&self, query: &str) -> Vec<usize> {
        let key = query.trim().trim_start_matches('#').to_lowercase();
        if key.is_empty() {
            return vec![];
        }
        let mut hits = Vec::new();
        for (i, s) in self.items.iter().enumerate() {
            if s.suppressed {
                continue;
            }
            let rank = if s.meta.id.eq_ignore_ascii_case(&key)
                || s.short_id().eq_ignore_ascii_case(&key)
            {
                0
            } else if s.meta.id.split('/').any(|v| v.eq_ignore_ascii_case(&key)) {
                1
            } else if s
                .label
                .as_ref()
                .is_some_and(|l| l.value.to_lowercase().contains(&key))
            {
                2
            } else if s.meta.block.to_lowercase().contains(&key)
                || s.meta.proxy.to_lowercase().contains(&key)
            {
                3
            } else {
                continue;
            };
            hits.push((rank, !s.visible(&self.layers), i));
        }
        hits.sort_unstable();
        hits.into_iter().map(|x| x.2).collect()
    }
}
