use crate::{geo::*, measure::*, reader::Res, scene::*};
use std::path::PathBuf;
pub const GOLD: u32 = 0xffbd52;
pub const COLORS: [u32; 5] = [GOLD, 0xff695e, 0x53d8af, 0x58b8ff, 0xe99bea];
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pane {
    #[default]
    Layers,
    Properties,
    History,
    Search,
    Issues,
    Help,
    More,
    Mcp,
    Report,
}
#[derive(Clone, Debug)]
pub enum Prompt {
    LayerFilter,
    Search,
    Note(Pt),
    Calibrate(f64),
    Leader(Pt, Pt),
    CadText(Pt),
    Extra(crate::studio::Cmd, String),
}
pub struct Page {
    pub studio: crate::studio::Studio,
    pub s: Scene,
    pub cam: Cam,
    pub orbit: crate::orbit::Orbit,
    pub journal: Journal,
    pub tool: Tool,
    pub pending: Vec<Knot>,
    pub sel: Option<usize>,
    pub highlighted: Option<usize>,
    pub snap: bool,
    pub snap_hint: String,
    pub cursor: Pt,
    pub nearest: Option<Hit>,
    pub panel: Pane,
    pub offset: usize,
    pub filter: String,
    pub search: String,
    pub results: Vec<usize>,
    pub color: u32,
    pub solo: Option<(usize, Vec<(bool, bool)>)>,
    pub visible: usize,
    pub annotation: Option<PathBuf>,
    pub previous: Vec<Cam>,
    pub next: Vec<Cam>,
    pub bookmark: Option<Cam>,
    pub revision: u64,
}
impl Page {
    pub fn new(mut s: Scene, size: Pt) -> Self {
        let mut cam = Cam::default();
        cam.fit(s.focus, size, 30.);
        let mut journal = Journal::for_scene(&s);
        if let Some(doc) = s.attached.take() {
            journal.saved = doc.clone();
            journal.doc = doc;
        }
        let visible = s.items.iter().filter(|e| e.visible(&s.layers)).count();
        let empty = s.items.is_empty() && !s.model.has_geometry();
        let locked = s
            .layers
            .iter()
            .enumerate()
            .filter_map(|(idx, l)| l.source_locked.then_some(idx))
            .collect();
        Self {
            s,
            studio: crate::studio::Studio {
                note_size: 1.,
                locked,
                ..Default::default()
            },
            cam,
            orbit: Default::default(),
            journal,
            tool: Tool::Select,
            pending: vec![],
            sel: None,
            highlighted: None,
            snap: true,
            snap_hint: String::new(),
            cursor: cam.center,
            nearest: None,
            panel: if empty { Pane::Issues } else { Pane::Layers },
            offset: 0,
            filter: String::new(),
            search: String::new(),
            results: vec![],
            color: GOLD,
            solo: None,
            visible,
            annotation: None,
            previous: vec![],
            next: vec![],
            bookmark: None,
            revision: 1,
        }
    }
    pub fn scale(&self) -> Scale {
        self.journal.doc.scale
    }
    pub fn mm_override(&self) -> bool {
        self.scale().mm != self.s.unit().1
    }
    pub fn pane(&mut self, mode: Pane) {
        self.panel = mode;
        self.offset = 0;
    }
    pub fn set_tool(&mut self, mode: Tool) {
        self.studio.picking = None;
        if mode != Tool::Photo {
            self.studio.photo = None;
        }
        self.pending.clear();
        self.snap_hint.clear();
        self.nearest = None;
        self.tool = mode;
        if !matches!(mode, Tool::Select | Tool::Pan | Tool::Window) {
            self.sel = None;
            self.pane(Pane::History);
        } else if mode == Tool::Select && self.panel == Pane::History {
            self.pane(Pane::Layers);
        }
    }
    pub fn remember(&mut self) {
        if self.previous.last() != Some(&self.cam) {
            self.previous.push(self.cam);
            if self.previous.len() > 64 {
                self.previous.remove(0);
            }
            self.next.clear();
        }
    }
    pub fn back(&mut self, forward: bool) {
        if forward {
            if let Some(c) = self.next.pop() {
                self.previous.push(self.cam);
                self.cam = c;
            }
        } else if let Some(c) = self.previous.pop() {
            self.next.push(self.cam);
            self.cam = c;
        }
    }
    pub fn fit(&mut self, size: Pt, all: bool) {
        self.remember();
        let b = if all {
            self.s.visible_bounds()
        } else {
            self.s.focus
        };
        self.cam
            .fit(if b.valid() { b } else { self.s.focus }, size, 30.);
    }
    pub fn focus(&mut self, b: Bounds, size: Pt) {
        self.remember();
        let pad = (b.span() * 0.35).max(self.s.all.span() / 85.).max(1e-5);
        self.cam.fit(b.grow(pad), size, 35.);
    }
    pub fn layer_change(&mut self) {
        self.studio.compare = None;
        self.studio.matches.clear();
        self.revision += 1;
        self.orbit.visible = self
            .s
            .model
            .parts
            .iter()
            .filter(|g| g.visible(&self.s.layers))
            .count();
        if self.orbit.ruler.iter().any(|q| {
            self.s
                .model
                .parts
                .get(q.index)
                .is_none_or(|g| !g.visible(&self.s.layers))
        }) {
            self.orbit.ruler.clear();
        }
        if self.orbit.selected.is_some_and(|q| {
            self.s
                .model
                .parts
                .get(q.index)
                .is_none_or(|e| !e.visible(&self.s.layers))
        }) {
            self.orbit.selected = None;
        }
        self.visible = self
            .s
            .items
            .iter()
            .filter(|e| e.visible(&self.s.layers))
            .count();
        if self
            .sel
            .is_some_and(|i| !self.s.items[i].visible(&self.s.layers))
        {
            self.sel = None;
        }
        self.nearest = None;
        self.snap_hint.clear();
    }
    pub fn toggle(&mut self, i: usize) {
        self.solo = None;
        let l = &mut self.s.layers[i];
        if l.frozen {
            l.show();
        } else {
            l.on = !l.on;
        }
        self.layer_change();
    }
    pub fn all_layers(&mut self, value: Option<bool>) {
        self.solo = None;
        for l in &mut self.s.layers {
            match value {
                Some(true) => l.show(),
                Some(false) => l.on = false,
                None => {
                    l.on = !l.source_off;
                    l.frozen = l.source_frozen;
                }
            }
        }
        self.layer_change();
    }
    pub fn isolate(&mut self, i: usize) {
        if let Some((active, saved)) = &self.solo
            && *active == i
        {
            for (l, &v) in self.s.layers.iter_mut().zip(saved) {
                (l.on, l.frozen) = v;
            }
            self.solo = None;
        } else {
            let saved = self
                .solo
                .take()
                .map(|s| s.1)
                .unwrap_or_else(|| self.s.layers.iter().map(|l| (l.on, l.frozen)).collect());
            self.solo = Some((i, saved));
            for (j, l) in self.s.layers.iter_mut().enumerate() {
                if j == i {
                    l.show();
                } else {
                    l.on = false;
                }
            }
            for e in &self.s.model.parts {
                if e.layer == i {
                    for &k in &e.parents {
                        self.s.layers[k].show();
                    }
                }
            }
            for e in &self.s.items {
                if e.meta.layer == i {
                    for &k in &e.meta.parents {
                        self.s.layers[k].show();
                    }
                }
            }
        }
        self.layer_change();
    }
    pub fn locate(&mut self, i: usize, size: Pt, stay: bool) {
        if i >= self.s.items.len() {
            return;
        }
        let it = &self.s.items[i];
        let b = it.bounds;
        if !it.visible(&self.s.layers) {
            self.solo = None;
            self.s.layers[it.meta.layer].show();
            for &j in &it.meta.parents {
                self.s.layers[j].show();
            }
            self.layer_change();
        }
        self.pending.clear();
        self.sel = Some(i);
        self.highlighted = None;
        self.tool = Tool::Select;
        self.snap_hint.clear();
        self.focus(b, size);
        if !stay {
            self.pane(Pane::Properties);
        }
    }
    pub fn navigate_mark(&mut self, i: usize, size: Pt) {
        if let Some(m) = self.journal.doc.marks.get(i) {
            let b = m.bounds();
            self.highlighted = Some(i);
            self.focus(b, size);
        }
    }
    pub fn undo(&mut self) {
        if self.pending.pop().is_some() {
            if let Some(k) = self.pending.last_mut() {
                k.bulge = 0.
            }
        } else {
            self.journal.undo();
        }
        self.highlighted = None;
        self.offset = 0;
    }
    pub fn redo(&mut self) {
        if self.pending.is_empty() {
            self.journal.redo();
            self.offset = 0;
        }
    }
    pub fn escape(&mut self) {
        if self.tool == Tool::Pick {
            self.set_tool(Tool::Select);
            return;
        }
        if self.tool == Tool::Select && self.studio.region.take().is_some() {
            return;
        }
        if !self.pending.is_empty() {
            self.pending.clear();
            self.snap_hint.clear();
            return;
        }
        if self.tool != Tool::Select {
            self.set_tool(Tool::Select);
        } else {
            self.sel = None;
            self.highlighted = None;
            self.pane(Pane::Layers);
        }
    }
    pub fn point(&mut self, raw: Pt, alt: bool, shift: bool, ctrl: bool) {
        let tol = 10. / self.cam.scale;
        self.cursor = raw;
        self.snap_hint.clear();
        self.nearest = None;
        if matches!(self.tool, Tool::Select | Tool::Pan | Tool::Window) {
            return;
        }
        if self.tool == Tool::Pick && self.studio.picking == Some(crate::studio::Cmd::AngleLines) {
            if let Some(h) = self.s.hit(raw, tol, true) {
                let item = &self.s.items[h.item];
                let path = &item.paths[h.track];
                if !item.approx && path.knots.len() > 1 {
                    let k = path.knots[h.seg];
                    let b = path.knots[(h.seg + 1) % path.knots.len()].pt;
                    if k.bulge.abs() < 1e-12
                        && k.pt.dist(b) > 1e-10
                        && project(k.pt, b, raw, true).dist(raw) < tol
                    {
                        self.cursor = h.pt;
                        self.nearest = Some(h);
                        self.snap_hint = "直线".into();
                    }
                }
            }
            return;
        }
        let perp = self.tool == Tool::Perpendicular && !self.pending.is_empty();
        if perp
            || self.tool == Tool::Trace
            || ctrl && matches!(self.tool, Tool::Area | Tool::Length)
        {
            self.nearest = self.s.hit(raw, 8. / self.cam.scale, true);
            if let Some(h) = self.nearest {
                let e = &self.s.items[h.item];
                let t = &e.paths[h.track];
                if t.knots.len() > 1 {
                    if perp {
                        let a = t.knots[h.seg];
                        let b = t.knots[(h.seg + 1) % t.knots.len()].pt;
                        if a.bulge.abs() < 1e-12 && !e.approx && a.pt.dist(b) > 1e-10 {
                            self.cursor = project(a.pt, b, self.pending[0].pt, false);
                            self.snap_hint = "垂足".into();
                        } else {
                            self.nearest = None;
                        }
                    } else {
                        self.cursor = h.pt;
                        if self.tool != Tool::Trace {
                            let seg = Segment2::from_knot(
                                t.knots[h.seg],
                                t.knots[(h.seg + 1) % t.knots.len()].pt,
                            );
                            if seg.nearest(raw).dist(raw) > tol {
                                self.nearest = None;
                                return;
                            }
                            if self.snap
                                && !alt
                                && let Some((name, q)) = self.snap_with_guides(raw, tol)
                                && seg.parameter(q).is_some()
                            {
                                self.cursor = q;
                                self.snap_hint = name;
                                return;
                            }
                        }
                        self.snap_hint = if self.tool == Tool::Trace {
                            if t.closed {
                                "闭合轮廓"
                            } else {
                                "量取长度"
                            }
                        } else {
                            "沿图元"
                        }
                        .into();
                    }
                    return;
                }
            }
            if perp || self.tool == Tool::Trace {
                return;
            }
        }
        if self.snap
            && !alt
            && let Some((name, q)) = self.snap_with_guides(raw, tol)
        {
            self.cursor = q;
            self.snap_hint = name;
        }
        if self.tool == Tool::Area
            && self.pending.len() >= 2
            && raw.dist(self.pending[0].pt) < tol
            && !alt
        {
            self.cursor = self.pending[0].pt;
            self.snap_hint = "闭合".into();
        } else if shift && let Some(k) = self.pending.last() {
            let d = self.cursor - k.pt;
            if d.x.abs() > d.y.abs() {
                self.cursor.y = k.pt.y
            } else {
                self.cursor.x = k.pt.x
            }
            self.snap_hint = "正交".into();
        }
    }
    fn record(&mut self, mut m: Mark) -> Res<()> {
        self.mark_default(&mut m);
        self.journal.add(m)?;
        self.after_mark();
        Ok(())
    }
    pub fn finish(&mut self) -> Res<()> {
        if self.pending.is_empty() {
            return Ok(());
        }
        if !matches!(self.tool, Tool::Area | Tool::Length | Tool::Sketch) {
            return Err("请按提示继续取点。".into());
        }
        self.record(Mark::new(self.tool, self.pending.clone(), self.color))
    }
    fn follow(&mut self, h: Hit) -> Res<()> {
        let it = &self.s.items[h.item];
        let t = &it.paths[h.track];
        if t.knots.len() < 2 {
            return Err("请选取一段直线或圆弧。".into());
        }
        if self.tool == Tool::Trace {
            let mut marks = crate::quantity::measure_shape(it, self.color)?;
            if marks.len() == 1 {
                return self.record(marks.remove(0));
            }
            return self.add_marks(marks);
        }
        if it.approx {
            return Err("只支持沿直线或圆弧取点。".into());
        }
        let a = t.knots[h.seg];
        let mut b = t.knots[(h.seg + 1) % t.knots.len()].pt;
        if let Some(prev) = self.pending.last_mut() {
            let seg = Segment2::from_knot(a, b);
            let from = seg
                .parameter(prev.pt)
                .ok_or("上一个点不在这条曲线上。请先吸附到端点、中点或交点。")?;
            let picked = seg
                .parameter(self.cursor)
                .ok_or("请在相连的直线或圆弧上取点。")?;
            // Ctrl-click inside a segment continues to its end, unless the click
            // explicitly snapped to an intermediate node or intersection.
            let explicit = self.snap_hint != "沿图元" && (picked - from).abs() > 1e-10;
            let to = if explicit {
                picked
            } else if from <= 1e-10 {
                1.
            } else if from >= 1. - 1e-10 || picked < from {
                0.
            } else {
                1.
            };
            b = if to == 0. {
                a.pt
            } else if to == 1. {
                b
            } else {
                self.cursor
            };
            if b.dist(prev.pt) < 1e-9 {
                return Err("请选取该段上的另一个点。".into());
            }
            prev.bulge = seg
                .arc
                .map_or(0., |arc| ((to - from) * arc.sweep * 0.25).tan());
        } else {
            self.pending.push(a)
        }
        if self.tool == Tool::Area && self.pending.len() >= 2 && b.dist(self.pending[0].pt) < 1e-7 {
            if let Err(e) = self.finish() {
                self.pending.last_mut().unwrap().bulge = 0.;
                return Err(e);
            }
        } else {
            self.pending.push(b.into());
        }
        Ok(())
    }
    pub fn click(&mut self, ctrl: bool) -> Res<Option<Prompt>> {
        let q = self.cursor;
        if !q.valid() {
            return Err("坐标超出有效范围。".into());
        }
        if self.pending.len() >= 4096 {
            return Err("取点过多，请分段测量。".into());
        }
        if self.tool == Tool::Select {
            let h = self.s.hit(q, 6. / self.cam.scale, false);
            if ctrl && let Some(h) = h {
                if self.studio.region.is_some() {
                    if self.studio.matches.is_empty() {
                        self.studio.matches = self.scope()
                    }
                    self.studio.region = None;
                }
                if let Some(at) = self.studio.matches.iter().position(|&j| j == h.item) {
                    self.studio.matches.remove(at);
                } else {
                    self.studio.matches.push(h.item);
                }
                self.sel = Some(h.item);
                self.highlighted = None;
                return Ok(None);
            }
            self.sel = h.map(|x| x.item);
            self.highlighted = None;
            if h.is_some() {
                self.pane(Pane::Properties)
            }
            return Ok(None);
        }
        if self.tool == Tool::Pan || self.tool == Tool::Window {
            return Ok(None);
        }
        if self.tool == Tool::Pick {
            return self.pick_point();
        }
        if self.tool == Tool::Photo {
            let (name, data) = self.studio.photo.clone().ok_or("请先选择照片。")?;
            let mut m = Mark::new(Tool::Photo, vec![q.into()], self.color);
            m.text = name;
            m.photo = Some(data);
            self.record(m)?;
            self.tool = Tool::Select;
            self.studio.photo = None;
            return Ok(None);
        }
        if self.tool == Tool::Note {
            return Ok(Some(Prompt::Note(q)));
        }
        if self.tool == Tool::Count {
            let mut m = Mark::new(Tool::Count, vec![q.into()], self.color);
            m.text = (self
                .journal
                .doc
                .marks
                .iter()
                .filter(|m| m.tool == Tool::Count)
                .filter_map(|m| m.text.parse::<usize>().ok())
                .max()
                .unwrap_or(0)
                .saturating_add(1))
            .to_string();
            self.record(m)?;
            return Ok(None);
        }
        if self.tool == Tool::Trace || ctrl && matches!(self.tool, Tool::Area | Tool::Length) {
            let h = self.nearest.ok_or("请点选一条可见线段或轮廓。")?;
            self.follow(h)?;
            return Ok(None);
        }
        if self.tool == Tool::Perpendicular && !self.pending.is_empty() {
            if self.nearest.is_none() || self.snap_hint != "垂足" {
                return Err("请选择一条直线。".into());
            }
            let mut m = Mark::new(self.tool, vec![self.pending[0], q.into()], self.color);
            m.source = self.s.items[self.nearest.unwrap().item].meta.id.clone();
            self.record(m)?;
            return Ok(None);
        }
        if self.pending.last().is_some_and(|k| k.pt.dist(q) < 1e-10) {
            return Ok(None);
        }
        if self.tool == Tool::Area && self.pending.len() >= 2 && self.pending[0].pt.dist(q) < 1e-9 {
            self.finish()?;
            return Ok(None);
        }
        self.pending.push(q.into());
        if self.tool.fixed() > 0 && self.pending.len() == self.tool.fixed() {
            if self.tool == Tool::Calibrate {
                let d = self.pending[0].pt.dist(q);
                self.pending.clear();
                return Ok(Some(Prompt::Calibrate(d)));
            }
            if let Err(e) = self.record(Mark::new(self.tool, self.pending.clone(), self.color)) {
                self.pending.pop();
                return Err(e);
            }
        }
        Ok(None)
    }
    pub fn accept(&mut self, prompt: &Prompt, input: &str, size: Pt) -> Res<()> {
        let value = input.trim();
        match prompt {
            Prompt::Extra(c, _) => self.accept_extra(*c, value, size)?,
            Prompt::CadText(pt) => self.insert_text(*pt, value)?,
            Prompt::Leader(tip, end) => {
                let mut m = Mark::new(Tool::Leader, vec![(*tip).into(), (*end).into()], self.color);
                m.text = value.into();
                self.record(m)?;
            }
            Prompt::Note(q) => {
                let mut m = Mark::new(Tool::Note, vec![(*q).into()], self.color);
                m.text = value.to_string();
                self.record(m)?;
            }
            Prompt::Calibrate(length) => {
                let actual = value
                    .trim_end_matches("mm")
                    .trim()
                    .parse::<f64>()
                    .map_err(|_| "请输入大于零的毫米数。")?;
                self.journal.calibrate(Some(actual / length))?;
                self.set_tool(Tool::Distance);
            }
            Prompt::LayerFilter => {
                self.filter = value.to_owned();
                self.pane(Pane::Layers);
            }
            Prompt::Search => {
                self.search = value.to_owned();
                self.results = self.s.search(value);
                self.pane(Pane::Search);
                if let Some(&i) = self.results.first() {
                    self.locate(i, size, true)
                }
            }
        }
        Ok(())
    }
}
