use crate::{draw::*, geo::*, measure::*, page::*, reader::Res, scene::*};
use std::{path::PathBuf, time::Instant};
pub const HEADER: f64 = 48.;
pub const COMMANDS: f64 = 98.;
pub const STATUS: f64 = 31.;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Menu(usize),
    Spatial(crate::orbit::Command),
    Do(crate::studio::Cmd),
    Open,
    Switch(usize),
    Close(usize),
    NextTab,
    Save,
    SaveAs,
    LoadNotes,
    Csv,
    Snapshot,
    Print,
    Help,
    More,
    TogglePane,
    ToggleFull,
    Pane(Pane),
    Tool(Tool),
    Fit,
    Initial,
    ZoomIn,
    ZoomOut,
    Undo,
    Redo,
    ToggleSnap,
    Paper,
    Colors,
    ToggleUnit,
    ResetScale,
    Previous,
    Next,
    Rotate,
    North,
    Bookmark,
    Recall,
    Layer(usize),
    Solo(usize),
    Layers(Option<bool>),
    Filter,
    ClearFilter,
    Search,
    Result(usize),
    Locate(usize),
    Record(usize),
    Remove(usize),
    Clear,
    Color(u32),
    Copy(usize),
    CopyAll,
    CopyId,
    CopyMcp {
        notes: bool,
        format: crate::mcp::ConfigFormat,
    },
    Issues,
    CancelInput,
    AcceptInput,
    PageUp,
    PageDown,
    HideLayer,
    KeepLayer,
}
#[derive(Clone)]
pub struct Target {
    pub rect: R,
    pub action: Action,
    pub tip: String,
    pub face: Option<[Pt; 4]>,
}
impl Target {
    pub fn contains(&self, q: Pt) -> bool {
        if !self.rect.inside(q) {
            return false;
        }
        self.face.is_none_or(|v| {
            let signs: [f64; 4] = std::array::from_fn(|i| (v[(i + 1) % 4] - v[i]).cross(q - v[i]));
            signs.iter().all(|&s| s >= -0.01) || signs.iter().all(|&s| s <= 0.01)
        })
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Drag {
    Pan(Pt, Cam),
    Orbit(Pt, crate::orbit::Camera, bool, bool),
    Box(Pt),
    Click(Pt),
    Scroll(f64, usize),
}
#[derive(Clone, Copy, Debug)]
pub struct Layout {
    pub view: R,
    pub pane: R,
    pub status: R,
}
impl Layout {
    pub fn at(size: Pt, sidebar: bool, full: bool) -> Self {
        let w = size.x;
        let side = if sidebar {
            if w < 1100. {
                248.
            } else if w > 1700. {
                316.
            } else {
                286.
            }
        } else {
            0.
        };
        let top = if full { 0. } else { HEADER + COMMANDS };
        let bottom = if full { 0. } else { STATUS };
        let h = size.y - top - bottom;
        Self {
            view: r(0., top, w - side, h),
            pane: r(w - side, top, side, h),
            status: r(0., size.y - bottom, w, bottom),
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CacheKey {
    pub doc: usize,
    pub revision: u64,
    pub cam: Cam,
    pub orbit: Option<crate::orbit::RenderKey>,
    pub view: R,
    pub paper: bool,
    pub plain: bool,
}
#[derive(Default)]
pub struct App {
    pub clip_marks: Option<(Vec<Mark>, Option<f64>)>,
    pub clip_geometry: Option<(Vec<crate::edit::Clip>, Option<f64>)>,
    pub preferences: crate::menus::Preferences,
    pub pages: Vec<Page>,
    pub current: usize,
    pub sidebar: bool,
    pub paper: bool,
    pub original: bool,
    pub full: bool,
    pub busy: Option<String>,
    pub notice: Option<(String, Instant)>,
    pub prompt: Option<Prompt>,
    pub mouse: Pt,
    pub drag: Option<Drag>,
    pub targets: Vec<Target>,
    pub size: Pt,
    pub max_scroll: usize,
    pub scrollbar: Option<R>,
    pub last_hover: Option<(Action, Instant)>,
    pub last_wheel: Option<Instant>,
    pub show_tip: bool,
    pub latest: Vec<PathBuf>,
}
impl App {
    pub fn new(size: Pt) -> Self {
        Self {
            sidebar: true,
            size,
            mouse: p(-500., -500.),
            ..Self::default()
        }
    }
    pub fn doc(&self) -> Option<&Page> {
        self.pages.get(self.current)
    }
    pub fn active(&mut self) -> Option<&mut Page> {
        self.pages.get_mut(self.current)
    }
    pub fn layout(&self) -> Layout {
        let mut lay = Layout::at(
            self.size,
            self.sidebar && !self.full && (self.doc().is_some() || self.show_tip),
            self.full,
        );
        if !self.full && self.preferences.compact {
            lay.view.y -= 24.;
            lay.view.h += 24.;
            lay.pane.y -= 24.;
            lay.pane.h += 24.;
        }
        lay
    }
    pub fn target(&self, pt: Pt) -> Option<&Target> {
        self.targets.iter().rev().find(|t| t.contains(pt))
    }
    pub fn key(&self) -> Option<CacheKey> {
        self.doc().map(|d| CacheKey {
            doc: self.current,
            revision: d.revision,
            cam: d.cam,
            orbit: d
                .orbit
                .key(matches!(self.drag, Some(Drag::Orbit(_, _, _, true)))),
            view: self.layout().view,
            paper: self.paper,
            plain: !self.original,
        })
    }
    pub fn say(&mut self, s: impl Into<String>) {
        self.notice = Some((s.into(), Instant::now()));
    }
    pub fn add_page(&mut self, s: Scene) {
        self.show_tip = false;
        self.sidebar = true;
        self.prompt = None;
        self.drag = None;
        let size = Layout::at(self.size, !self.full, self.full).view.size();
        let mut d = Page::new(s, size);
        self.last_wheel = None;
        if d.s.model.automatic {
            d.orbit.start(&d.s.model, &d.s.layers, size);
            self.say("已进入三维视口。左键拖动旋转，中键平移，F4 返回二维图纸。");
        } else if d.s.missing > 0 {
            self.say(format!(
                "{} 个代理显示缓存不完整，详见读取信息。",
                d.s.missing
            ));
        } else if d.s.unit().1.is_none() {
            self.say("原图没有指定单位，可用比例校准设定实际长度。")
        } else {
            self.notice = None
        }
        d.revision = 1 + self.pages.iter().map(|e| e.revision).max().unwrap_or(0);
        if !d.s.src.as_os_str().is_empty() {
            self.latest.retain(|p| p != &d.s.src);
            self.latest.insert(0, d.s.src.clone());
            self.latest.truncate(20);
        }
        if d.s.project.is_some() && d.s.space.is_none() {
            self.sidebar = true;
            let _ = d.project_report();
        }
        self.pages.push(d);
        self.current = self.pages.len() - 1;
    }
    pub fn resize(&mut self, size: Pt) {
        let old = self.layout().view;
        self.size = size;
        let v = self.layout().view;
        if let Some(d) = self.active() {
            let mut init = d.cam;
            init.fit(d.s.focus, old.size(), 30.);
            if (d.cam.scale - init.scale).abs() < init.scale * 0.001
                && d.cam.center.dist(init.center) < 1e-6
            {
                d.cam.fit(d.s.focus, v.size(), 30.);
            }
        }
    }
    pub fn caption(&self) -> String {
        if let Some(d) = self.doc() {
            format!(
                "{}{}    —    图阅 CAD",
                if d.journal.dirty() || d.studio.editor.dirty() {
                    "* "
                } else {
                    ""
                },
                d.s.name
            )
        } else {
            "图阅 CAD".into()
        }
    }
    pub fn remove_page(&mut self, i: usize) {
        if i >= self.pages.len() {
            return;
        }
        self.pages.remove(i);
        if i < self.current || self.current >= self.pages.len() {
            self.current = self.current.saturating_sub(1);
        }
        self.drag = None;
        self.prompt = None;
        self.notice = None;
    }
    pub fn cancel(&mut self) {
        if self.prompt.is_some() {
            self.prompt = None;
        } else if self.drag.take().is_some() {
        } else if self.full {
            self.full = false;
        } else if self.show_tip {
            self.show_tip = false;
        } else if let Some(d) = self.active() {
            d.escape();
        }
        self.notice = None;
    }
    pub fn submit(&mut self, input: &str) -> Res<()> {
        let size = self.layout().view.size();
        let Some(prompt) = self.prompt.clone() else {
            return Ok(());
        };
        if let Some(d) = self.active() {
            d.accept(&prompt, input, size)?;
        }
        self.prompt = None;
        if matches!(prompt, Prompt::Calibrate(_)) {
            self.say("比例已更新，测量记录已按新比例重算。")
        }
        Ok(())
    }
    pub fn begin_prompt(&mut self, pr: Prompt) {
        self.drag = None;
        self.prompt = Some(pr);
        self.notice = None;
    }
    pub fn perform(&mut self, a: Action) -> Res<()> {
        use Action::*;
        self.notice = None;
        self.drag = None;
        match a {
            Switch(i) if i < self.pages.len() => {
                self.current = i;
                self.last_wheel = None;
                self.prompt = None;
                return Ok(());
            }
            NextTab if !self.pages.is_empty() => {
                self.current = (self.current + 1) % self.pages.len();
                self.last_wheel = None;
                self.prompt = None;
                return Ok(());
            }
            Paper => {
                self.paper = !self.paper;
                return Ok(());
            }
            Colors => {
                self.original = !self.original;
                self.say(if self.original {
                    "CAD 原色"
                } else {
                    "清晰配色"
                });
                return Ok(());
            }
            TogglePane => {
                self.sidebar = !self.sidebar;
                return Ok(());
            }
            ToggleFull => {
                self.full = !self.full;
                return Ok(());
            }
            Help if self.pages.is_empty() => {
                self.sidebar = true;
                self.show_tip = !self.show_tip;
                return Ok(());
            }
            Search | Filter if !self.pages.is_empty() => {
                self.sidebar = true;
                self.begin_prompt(if a == Search {
                    Prompt::Search
                } else {
                    Prompt::LayerFilter
                });
                return Ok(());
            }
            CancelInput => {
                self.prompt = None;
                return Ok(());
            }
            _ => {}
        }
        if matches!(
            a,
            Pane(_)
                | Help
                | More
                | Issues
                | Result(_)
                | Record(_)
                | Tool(
                    crate::measure::Tool::Distance
                        | crate::measure::Tool::Angle
                        | crate::measure::Tool::Length
                        | crate::measure::Tool::Area
                        | crate::measure::Tool::Perpendicular
                        | crate::measure::Tool::Trace
                )
        ) {
            self.sidebar = true;
        }
        let v = self.layout().view;
        let size = v.size();
        let max_scroll = self.max_scroll;
        let Some(d) = self.active() else {
            return Ok(());
        };
        match a {
            Pane(mode) => d.pane(mode),
            Help => d.pane(crate::page::Pane::Help),
            More => d.pane(crate::page::Pane::More),
            Issues => d.pane(crate::page::Pane::Issues),
            Tool(t) => d.set_tool(t),
            Fit => d.fit(size, true),
            Initial => {
                d.cam.angle = 0.;
                d.fit(size, false)
            }
            ZoomIn | ZoomOut => {
                d.remember();
                d.cam
                    .zoom(v.mid(), v.mid(), if a == ZoomIn { 1.25 } else { 0.8 })
            }
            Undo => d.undo(),
            Redo => d.redo(),
            ToggleSnap => {
                d.snap = !d.snap;
                d.snap_hint.clear();
            }
            ToggleUnit => d.journal.toggle_units(false)?,
            ResetScale => {
                d.journal.calibrate(d.s.unit().1)?;
                self.say("已恢复原图单位。")
            }
            Previous | Next => d.back(a == Next),
            Rotate => {
                d.remember();
                d.cam.angle =
                    (d.cam.angle + std::f64::consts::FRAC_PI_2).rem_euclid(std::f64::consts::TAU);
                d.fit(size, true);
            }
            North => {
                d.remember();
                d.cam.angle = 0.;
                d.fit(size, true)
            }
            Bookmark => {
                d.bookmark = Some(d.cam);
                self.say("已记住本张图的当前视图。")
            }
            Recall => {
                let Some(cam) = d.bookmark else {
                    return Err("请先记住一个视图。".into());
                };
                d.remember();
                d.cam = cam;
            }
            Layer(i) if i < d.s.layers.len() => d.toggle(i),
            Solo(i) if i < d.s.layers.len() => d.isolate(i),
            Layers(value) => d.all_layers(value),
            HideLayer | KeepLayer => {
                let Some(i) = d.sel else {
                    return Err("请先选择图元。".into());
                };
                let k = d.s.items[i].meta.layer;
                if a == HideLayer {
                    d.toggle(k)
                } else {
                    d.isolate(k)
                }
                d.pane(crate::page::Pane::Layers);
            }
            ClearFilter => {
                d.filter.clear();
                d.offset = 0
            }
            Result(i) => d.locate(i, size, true),
            Locate(i) => d.locate(i, size, false),
            Record(i) => d.navigate_mark(i, size),
            Remove(i) => {
                d.journal.remove(i);
                d.highlighted = None;
                d.offset = 0;
            }
            Clear => {
                d.journal.clear();
                d.pending.clear();
                d.highlighted = None;
                d.offset = 0;
            }
            Color(c) => d.color = c,
            PageDown => d.offset = (d.offset + 6).min(max_scroll),
            PageUp => d.offset = d.offset.saturating_sub(6),
            _ => {}
        }
        Ok(())
    }
    pub fn wheel(&mut self, q: Pt, f: f64) {
        let l = self.layout();
        let max = self.max_scroll;
        self.mouse = q;
        if l.pane.inside(q) {
            if let Some(d) = self.active() {
                let k = if d.panel == Pane::History { 1 } else { 3 };
                d.offset =
                    (d.offset as isize - (f.signum() as isize) * k).clamp(0, max as isize) as usize;
            }
            return;
        }
        if !l.view.inside(q) {
            return;
        }
        if matches!(self.drag, Some(Drag::Orbit(..))) {
            return;
        }
        let first = self
            .last_wheel
            .is_none_or(|t| t.elapsed().as_millis() > 400);
        self.last_wheel = Some(Instant::now());
        if let Some(d) = self.active() {
            if d.orbit.active {
                if first {
                    d.orbit.remember()
                }
                d.orbit.camera.zoom(q, l.view, 1.23f64.powf(f));
                return;
            }
            if first {
                d.remember()
            }
            d.cam.zoom(q, l.view.mid(), 1.23f64.powf(f));
            d.point(d.cam.world(q, l.view.mid()), false, false, false);
        }
    }
    pub fn motion(&mut self, q: Pt, alt: bool, shift: bool, ctrl: bool) {
        self.mouse = q;
        let v = self.layout().view;
        let max = self.max_scroll;
        let scroll = self.scrollbar;
        let mut drag = self.drag;
        let mut pane = false;
        if let Some(d) = self.active() {
            if let Some(Drag::Click(at)) = drag
                && at.dist(q) > 3.
                && d.tool == Tool::Select
            {
                d.remember();
                drag = Some(Drag::Pan(at, d.cam));
            }
            if let Some(Drag::Orbit(at, mut base, pan, moved)) = drag {
                if moved || q.dist(at) > 2.5 {
                    if !moved {
                        d.orbit.remember();
                        if !pan {
                            d.orbit.prepare_turn(&d.s.model, &d.s.layers, v, Some(at));
                            base = d.orbit.camera;
                        }
                    }
                    d.orbit.camera = base;
                    d.orbit.camera.drag(q - at, pan, v);
                    drag = Some(Drag::Orbit(at, base, pan, true));
                }
            } else if let Some(Drag::Pan(at, base)) = drag {
                d.cam = base;
                d.cam.pan(q - at);
                d.snap_hint.clear();
            } else if let Some(Drag::Scroll(y, start)) = drag
                && let Some(track) = scroll
            {
                d.offset = (start as f64 + (q.y - y) * max as f64 / track.h.max(1.))
                    .round()
                    .clamp(0., max as f64) as usize;
                pane = true;
            } else if v.inside(q) && !d.orbit.active {
                d.point(d.cam.world(q, v.mid()), alt, shift, ctrl);
            } else {
                d.snap_hint.clear();
                d.nearest = None;
            }
        }
        self.drag = drag;
        if !pane {
            let key = self.target(q).map(|t| t.action);
            if key != self.last_hover.map(|x| x.0) {
                self.last_hover = key.map(|a| (a, Instant::now()));
            }
        }
    }
    pub fn down(&mut self, q: Pt, pan: bool, force_orbit: bool) {
        self.mouse = q;
        let view = self.layout().view;
        if let Some(track) = self.scrollbar
            && track.inside(q)
        {
            self.drag = Some(Drag::Scroll(q.y, self.doc().map_or(0, |d| d.offset)));
            return;
        }
        if !view.inside(q) {
            return;
        }
        if let Some(d) = self.active() {
            self.drag = Some(if d.orbit.active {
                Drag::Orbit(
                    q,
                    d.orbit.camera,
                    !force_orbit && (pan || d.orbit.pan),
                    false,
                )
            } else if pan || d.tool == Tool::Pan {
                d.remember();
                Drag::Pan(q, d.cam)
            } else if d.tool == Tool::Window {
                Drag::Box(q)
            } else {
                Drag::Click(q)
            });
        }
    }
    pub fn up(&mut self, q: Pt, alt: bool, shift: bool, ctrl: bool) -> Res<()> {
        let v = self.layout().view;
        let drag = self.drag.take();
        self.mouse = q;
        let Some(d) = self.active() else {
            return Ok(());
        };
        match drag {
            Some(Drag::Orbit(at, mut base, pan, moved)) if d.orbit.active => {
                if moved || q.dist(at) > 2.5 {
                    if !moved {
                        d.orbit.remember();
                        if !pan {
                            d.orbit.prepare_turn(&d.s.model, &d.s.layers, v, Some(at));
                            base = d.orbit.camera;
                        }
                    }
                    d.orbit.camera = base;
                    d.orbit.camera.drag(q - at, pan, v);
                } else if !pan && v.inside(q) {
                    let hit = crate::orbit_draw::pick(
                        &d.s.model,
                        &d.s.layers,
                        d.orbit.camera,
                        d.orbit.style,
                        v,
                        q,
                    );
                    if d.orbit.measuring {
                        let point = hit.ok_or("没有拾取到可见的面或边线，请放大后再点。")?;
                        let point =
                            crate::orbit_draw::snap_vertex(&d.s.model, d.orbit.camera, v, q, point);
                        if d.orbit.ruler.len() >= 2 {
                            d.orbit.ruler.clear();
                        }
                        d.orbit.ruler.push(point);
                    } else {
                        d.orbit.selected = hit;
                    }
                }
            }
            Some(Drag::Box(a)) => {
                d.remember();
                let b = Bounds::new(a, q);
                if b.size().x > 4. && b.size().y > 4. {
                    let mid = d.cam.world(b.center(), v.mid());
                    let factor = (v.w / b.size().x).min(v.h / b.size().y);
                    d.cam.center = mid;
                    d.cam.scale = (d.cam.scale * factor).min(1e10);
                } else {
                    d.cam.zoom(q, v.mid(), 1.8)
                }
                d.set_tool(Tool::Select);
            }
            Some(Drag::Click(_)) if v.inside(q) => {
                d.point(d.cam.world(q, v.mid()), alt, shift, ctrl);
                if let Some(pr) = d.click(ctrl)? {
                    self.begin_prompt(pr);
                }
            }
            Some(Drag::Pan(_, _)) => d.point(d.cam.world(q, v.mid()), alt, shift, ctrl),
            _ => {}
        }
        Ok(())
    }
    pub fn finish_or_escape(&mut self) -> Res<()> {
        if let Some(d) = self.active()
            && matches!(
                d.tool,
                Tool::Length | Tool::Area | Tool::Sketch | Tool::Pick
            )
            && !d.pending.is_empty()
        {
            if d.tool == Tool::Pick {
                if matches!(
                    d.studio.picking,
                    Some(crate::studio::Cmd::Polygon | crate::studio::Cmd::DrawPoly)
                ) {
                    d.finish_pick()?;
                } else {
                    d.escape()
                }
            } else {
                d.finish()?
            }
        } else {
            self.cancel()
        }
        Ok(())
    }
}
