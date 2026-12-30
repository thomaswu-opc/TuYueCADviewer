//! Per-document orbit state. All coordinates are world-space doubles,
//! rebased to a local pivot before projection, including at survey scales.
use crate::{draw::R, geo::*, scene::Layer, spatial::*};
use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI, TAU};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preset {
    Iso,
    Top,
    Bottom,
    Front,
    Back,
    Left,
    Right,
}
impl Preset {
    pub fn angles(self) -> (f64, f64) {
        match self {
            Self::Iso => (FRAC_PI_4, (1. / 3_f64.sqrt()).asin()),
            Self::Top => (0., FRAC_PI_2),
            Self::Bottom => (0., -FRAC_PI_2),
            Self::Front => (0., 0.),
            Self::Back => (PI, 0.),
            Self::Right => (FRAC_PI_2, 0.),
            Self::Left => (-FRAC_PI_2, 0.),
        }
    }
    pub fn title(self) -> &'static str {
        match self {
            Self::Iso => "等轴测",
            Self::Top => "俯视",
            Self::Bottom => "仰视",
            Self::Front => "前视",
            Self::Back => "后视",
            Self::Right => "右视",
            Self::Left => "左视",
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Style {
    #[default]
    Shaded,
    Hidden,
    Wire,
}
impl Style {
    pub fn name(self) -> &'static str {
        match self {
            Self::Shaded => "着色带边",
            Self::Hidden => "消隐",
            Self::Wire => "线框",
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Toggle,
    View(Preset),
    Mode(Style),
    Perspective,
    Orbit,
    Pan,
    Distance,
    CopyDistance,
    Fit,
    Home,
    ZoomIn,
    ZoomOut,
    Prior,
    Next,
    Focus,
    Center,
    AutoPivot,
    Clear,
    CopyId,
    HideLayer,
    Solo,
    Mark,
    Recall,
    Turn(i8, i8),
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub pivot: V,
    // Pan in the focal plane is independent of the optical axis. This
    // offset lets us change the orbit target without shifting the image.
    lateral: Pt,
    pub pinned: bool,
    zoom_hint: Option<Pt>,
    pub yaw: f64,
    pub pitch: f64,
    // Scale and pan are expressed relative to the shorter window side,
    // so changing DPI or maximizing the viewport does not distort geometry.
    pub span: f64,
    pub shift: Pt,
    pub perspective: bool,
    pub distance: f64,
}
impl Default for Camera {
    fn default() -> Self {
        let (yaw, pitch) = Preset::Iso.angles();
        Self {
            pivot: V::ZERO,
            lateral: Pt::default(),
            pinned: false,
            zoom_hint: None,
            yaw,
            pitch,
            span: 1.,
            distance: 1.,
            shift: Pt::default(),
            perspective: false,
        }
    }
}
pub fn side(width: f64, height: f64) -> f64 {
    width.min(height).max(1.)
}
fn angle(v: f64) -> f64 {
    (v + PI).rem_euclid(TAU) - PI
}
impl Camera {
    pub fn preset(self) -> Option<Preset> {
        [
            Preset::Iso,
            Preset::Top,
            Preset::Bottom,
            Preset::Front,
            Preset::Back,
            Preset::Left,
            Preset::Right,
        ]
        .into_iter()
        .find(|d| {
            let (yaw, pitch) = d.angles();
            angle(self.yaw - yaw).abs() < 1e-7 && angle(self.pitch - pitch).abs() < 1e-7
        })
    }
    pub fn axes(self) -> [V; 3] {
        let (a, b) = self.yaw.sin_cos();
        let (c, d) = self.pitch.sin_cos();
        let right = vec3(b, a, 0.);
        let forward = vec3(a * d, -b * d, c);
        [right, cross(forward, right), forward]
    }
    pub fn point_at(&mut self, q: V, overall: Box3) {
        self.pivot = q;
        self.lateral = Pt::default();
        self.pinned = false;
        self.zoom_hint = None;
        self.shift = Pt::default();
        // The eye is beyond the entire drawing, even after re-pivoting on
        // an extreme vertex. Zoom changes the lens, never the clipping plane.
        self.distance = (overall.range() * 0.5 + len(overall.center() - q)).max(1e-8) * 3.4;
    }
    pub fn fit(&mut self, focus: Box3, overall: Box3, size: Pt) {
        if !focus.ok() {
            return;
        }
        self.point_at(focus.center(), overall);
        let mut box2 = Bounds::default();
        let [x, y, z] = self.axes();
        for q in focus.corners() {
            let r = q - self.pivot;
            let k = if self.perspective {
                1. / (1. - dot(z, r) / self.distance)
            } else {
                1.
            };
            box2.extend(p(dot(x, r), -dot(y, r)) * k)
        }
        let dim = box2.size();
        let span = focus.range();
        let w = (size.x - 100.).max(size.x * 0.62).max(1.);
        let h = (size.y - 104.).max(size.y * 0.6).max(1.);
        let scale = (w / dim.x.max(span * 1e-4)).min(h / dim.y.max(span * 1e-4));
        self.span = if scale.is_finite() && scale > 0. && dim.x.max(dim.y) > span * 1e-6 {
            (side(size.x, size.y) / scale).clamp(1e-10, 1e18)
        } else {
            span.max(1.)
        };
        self.shift = -box2.center() / self.span;
    }
    pub fn rotate(&mut self, delta: Pt) {
        self.yaw = angle(self.yaw + delta.x);
        self.pitch = angle(self.pitch + delta.y);
    }
    pub fn drag(&mut self, delta: Pt, pan: bool, view: R) {
        let w = side(view.w, view.h);
        if pan {
            self.zoom_hint = None;
            self.shift = self.shift + delta / w
        } else {
            self.rotate(p(-delta.x, delta.y) * (PI / w.clamp(320., 1200.)))
        }
    }
    pub fn zoom(&mut self, mouse: Pt, view: R, factor: f64) {
        if !factor.is_finite() || factor <= 0. {
            return;
        }
        let zoomed = (self.span / factor).clamp(
            (self.distance * 1e-11).max(1e-10),
            (self.distance * 1e6).max(1e5),
        );
        let cursor = (mouse - view.mid()) / side(view.w, view.h);
        self.shift = cursor + (self.shift - cursor) * (self.span / zoomed);
        self.span = zoomed;
        self.zoom_hint = Some(cursor);
    }
    pub fn pivot_screen(self, view: R) -> Pt {
        xy(self.projector(view).project(self.pivot))
    }
    // Rebase at constant eye position and focal length. For perspective the
    // focal plane moves by z, so distance and span must change together.
    fn rebase(&mut self, point: V, view: R, overall: Box3) {
        if !valid(point) {
            return;
        }
        let pr = self.projector(view);
        let delta = point - pr.center;
        let on_screen = xy(pr.project(point));
        let size = side(view.w, view.h);
        if !on_screen.valid() {
            return;
        }
        let reach = (overall.range() * 0.5 + len(overall.center() - point)).max(1e-8);
        if self.perspective {
            let next = self.distance - dot(delta, pr.toward);
            if !next.is_finite() || next <= 1e-12 {
                return;
            }
            let span = self.span * (next / self.distance);
            if !span.is_finite() || span <= 1e-12 {
                return;
            }
            self.span = span;
            self.lateral = p(-dot(delta, pr.right), -dot(delta, pr.up));
            // Several consecutive off-axis rotations can move the eye too
            // close to the drawing. Retain the anchor and a safe near plane.
            self.distance = next.max(1.08 * reach);
        } else {
            self.lateral = Pt::default();
            self.shift = (on_screen - view.mid()) / size;
            self.distance = 3.4 * reach;
        }
        self.pivot = point;
        self.zoom_hint = None;
    }
    pub fn toggle_projection(&mut self, view: R, overall: Box3) {
        let target = self.pivot_screen(view);
        let was_pinned = self.pinned;
        self.point_at(self.pivot, overall);
        self.pinned = was_pinned;
        self.shift = (target - view.mid()) / side(view.w, view.h);
        self.perspective = !self.perspective;
    }
    pub fn projector(self, view: R) -> Projection {
        let unit = side(view.w, view.h);
        let [right, up, toward] = self.axes();
        Projection {
            right,
            up,
            toward,
            center: self.pivot + right * self.lateral.x + up * self.lateral.y,
            scale: unit / self.span,
            focus: view.mid() + self.shift * unit,
            inv: if self.perspective {
                1. / self.distance
            } else {
                0.
            },
        }
    }
}
#[derive(Debug, Copy, Clone)]
pub struct Projection {
    pub right: V,
    pub up: V,
    pub toward: V,
    pub center: V,
    pub scale: f64,
    pub focus: Pt,
    pub inv: f64,
}
impl Projection {
    pub fn project(&self, q: V) -> V {
        let v = q - self.center;
        let z = dot(v, self.toward);
        let k = 1. / (1. - z * self.inv).max(1e-8);
        vec3(
            self.focus.x + dot(v, self.right) * (self.scale * k),
            self.focus.y - dot(v, self.up) * (self.scale * k),
            z * k,
        )
    }
    // Interpolate projected z, then reverse the projective divide at the cursor.
    pub fn world(&self, screen: Pt, z: f64) -> V {
        let delta = (screen - self.focus) / self.scale;
        let gain = (1. + z * self.inv).max(1e-8);
        self.center + (self.right * delta.x - self.up * delta.y + self.toward * z) * (1. / gain)
    }
}
#[derive(Debug, Copy, Clone, PartialEq)]
pub struct RenderKey {
    pub cam: Camera,
    pub style: Style,
    pub selected: Option<usize>,
    pub dragging: bool,
}
#[derive(Debug, Copy, Clone)]
pub struct Pick {
    pub index: usize,
    pub point: V,
}
#[derive(Default)]
pub struct Orbit {
    pub active: bool,
    pub camera: Camera,
    pub style: Style,
    pub pan: bool,
    pub selected: Option<Pick>,
    pub measuring: bool,
    pub ruler: Vec<Pick>,
    pub saved: Option<Camera>,
    pub initialized: bool,
    pub visible: usize,
    previous: Vec<Camera>,
    next: Vec<Camera>,
}
impl Orbit {
    // Called once per orbit gesture (never once per mouse move). With the
    // cursor on empty space, prefer the most recent zoom target, then the
    // viewport center, finally the old focal plane at the viewport center.
    pub fn prepare_turn(&mut self, model: &Model, layers: &[Layer], view: R, down: Option<Pt>) {
        let cam = self.camera;
        if cam.pinned && view.inside(cam.pivot_screen(view)) {
            return;
        }
        let prior = cam.pivot_screen(view);
        let hint = cam
            .zoom_hint
            .map(|uv| view.mid() + uv * side(view.w, view.h));
        if down.is_none() && hint.is_none() && view.inside(prior) && prior.dist(view.mid()) < 2. {
            return;
        }
        let mut visited = Vec::<Pt>::new();
        for q in [down, hint, Some(view.mid())].into_iter().flatten() {
            if !view.inside(q) || visited.iter().any(|v| v.dist(q) < 2.) {
                continue;
            }
            visited.push(q);
        }
        let at = crate::orbit_draw::probe(model, layers, cam, self.style, view, &visited, true)
            .map(|h| h.point);
        let aim = at.unwrap_or_else(|| {
            let pr = cam.projector(view);
            if hint.is_none()
                && view.inside(prior)
                && prior.dist(view.mid()) < side(view.w, view.h) * 0.18
            {
                cam.pivot
            } else {
                pr.world(view.mid(), pr.project(cam.pivot).z)
            }
        });
        self.camera.pinned = false;
        self.camera.rebase(aim, view, model.bounds);
    }
    pub fn reset_measure(&mut self) {
        self.measuring = false;
        self.ruler.clear();
    }
    pub fn key(&self, dragging: bool) -> Option<RenderKey> {
        self.active.then_some(RenderKey {
            cam: self.camera,
            style: self.style,
            selected: self.selected.map(|v| v.index),
            dragging,
        })
    }
    pub fn start(&mut self, model: &Model, layers: &[Layer], size: Pt) {
        if !self.initialized {
            self.style = if model.faces.is_empty() {
                Style::Wire
            } else {
                Style::Shaded
            };
            self.fit(model, layers, size);
            self.initialized = true
        }
        self.visible = model.parts.iter().filter(|g| g.visible(layers)).count();
        self.active = true;
        self.pan = false;
    }
    pub fn fit(&mut self, model: &Model, layers: &[Layer], size: Pt) {
        let b = model.visible(layers);
        self.camera
            .fit(if b.ok() { b } else { model.bounds }, model.bounds, size)
    }
    pub fn remember(&mut self) {
        if self.previous.last() != Some(&self.camera) {
            if self.previous.len() >= 80 {
                self.previous.remove(0);
            }
            self.previous.push(self.camera);
        }
        self.next.clear();
    }
    pub fn history(&mut self, forward: bool) {
        let (before, after) = if forward {
            (&mut self.next, &mut self.previous)
        } else {
            (&mut self.previous, &mut self.next)
        };
        while let Some(target) = before.pop() {
            if target != self.camera {
                after.push(self.camera);
                self.camera = target;
                break;
            }
        }
    }
}
