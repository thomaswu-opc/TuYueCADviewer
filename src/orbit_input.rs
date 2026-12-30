//! Translate familiar CAD navigation commands without ever feeding a
//! projected 3D cursor into a two-dimensional measuring or editing tool.
use crate::{
    app::{Action as A, App},
    geo::*,
    measure::Tool,
    orbit::{Command as O, Preset},
    reader::Res,
    spatial::Model,
    studio::Cmd as C,
};

impl App {
    pub fn is_spatial(&self) -> bool {
        self.doc().is_some_and(|d| d.orbit.active)
    }
    pub fn route_view(&mut self, a: A) -> Res<A> {
        if !self.is_spatial() {
            return Ok(a);
        }
        let op = match a {
            A::Fit => O::Fit,
            A::Initial => O::Home,
            A::ZoomIn => O::ZoomIn,
            A::ZoomOut => O::ZoomOut,
            A::Previous => O::Prior,
            A::Next => O::Next,
            A::Rotate => O::Turn(9, 0),
            A::North => O::View(Preset::Top),
            A::Bookmark => O::Mark,
            A::Recall => O::Recall,
            A::Tool(Tool::Select) => O::Orbit,
            A::Tool(Tool::Pan) => O::Pan,
            A::KeepLayer => O::Solo,
            A::HideLayer => O::HideLayer,
            A::CopyId => O::CopyId,
            A::Spatial(_)
            | A::Menu(_)
            | A::Open
            | A::Switch(_)
            | A::NextTab
            | A::Close(_)
            | A::Save
            | A::SaveAs
            | A::Snapshot
            | A::Print
            | A::Help
            | A::More
            | A::TogglePane
            | A::ToggleFull
            | A::Paper
            | A::Colors
            | A::Pane(_)
            | A::Issues
            | A::PageUp
            | A::PageDown
            | A::Layer(_)
            | A::Solo(_)
            | A::Layers(_)
            | A::Filter
            | A::ClearFilter
            | A::CopyMcp { .. }
            | A::CancelInput
            | A::AcceptInput
            | A::Copy(_)
            | A::CopyAll
            | A::Csv => return Ok(a),
            A::Do(
                C::Recent(_)
                | C::RecentMenu
                | C::ClearRecent
                | C::OpenPdf
                | C::Info
                | C::Compact
                | C::Shortcuts
                | C::ResetProfile
                | C::Regenerate
                | C::FreezePanel
                | C::ToggleFreeze(_)
                | C::ThawAll
                | C::LayerStates
                | C::ToggleLock(_)
                | C::RestoreLocks
                | C::UnlockLayers
                | C::MonoPrint
                | C::ExportPdf
                | C::ExportAllPdf
                | C::CopyReport
                | C::Report
                | C::Layouts
                | C::ReadLayout(_)
                | C::ProjectList
                | C::ProjectRevision(_)
                | C::T3Menu
                | C::T3Audit
                | C::T3Export
                | C::T3Tangent
                | C::T3Reader
                | C::T3Zwcad
                | C::T3Check
                | C::T3Sibling
                | C::T3Batch
                | C::T3Open
                | C::T3Stop,
            ) => return Ok(a),
            A::Tool(_) | A::Search | A::Locate(_) | A::Result(_) | A::Record(_) | A::ToggleSnap => {
                self.spatial(O::Toggle)?;
                self.say("已切回二维图纸，按原图 XY 坐标操作。");
                return Ok(a);
            }
            _ => return Err("该命令只作用于二维图纸。请先按 F4 返回二维，再执行命令。".into()),
        };
        Ok(A::Spatial(op))
    }
    pub fn spatial(&mut self, cmd: O) -> Res<()> {
        use O::*;
        let view = self.layout().view;
        self.last_wheel = None;
        self.notice = None;
        self.drag = None;
        let d = self.active().ok_or("请先打开 DWG 或 DXF 图纸。")?;
        if cmd == Toggle && d.orbit.active {
            d.orbit.reset_measure();
            d.orbit.active = false;
            d.snap_hint.clear();
            d.nearest = None;
            self.say("已返回二维图纸。按 F4 可恢复刚才的三维视角。");
            return Ok(());
        }
        if !d.orbit.active {
            if d.s.space.is_some()
                || d.s
                    .src
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
            {
                return Err("三维视口需要 CAD 模型空间，请打开原始 DWG 或 DXF。".into());
            }
            if d.studio.editor.changed() {
                return Err(
                    "当前有二维几何编辑。请先另存图纸并重新打开，或撤销编辑后再进入三维。".into(),
                );
            }
            if !d.pending.is_empty() || d.tool == Tool::Pick {
                return Err("请先完成当前操作，或按 Esc 取消后再进入三维。".into());
            }
            if !d.s.model.has_geometry() {
                let mut model = Model::planar(&d.s.items, &d.s.layers, d.s.unit().1);
                model.missing = d.s.model.missing;
                model.wire_only = d.s.model.wire_only;
                model.array_limit = d.s.model.array_limit;
                model.placement_limit = d.s.model.placement_limit;
                model.instance_limit = d.s.model.instance_limit;
                model.truncated |= d.s.model.truncated;
                if !model.has_geometry() {
                    return Err(
                        "图中没有可旋转的线或面。请检查三维实体与代理图形的读取信息。".into(),
                    );
                }
                model.placements = std::mem::take(&mut d.s.model.placements);
                model.bodies = std::mem::take(&mut d.s.model.bodies);
                d.s.model = model;
            }
            d.orbit.start(&d.s.model, &d.s.layers, view.size());
            d.snap_hint.clear();
            d.nearest = None;
        }
        let o = &mut d.orbit;
        let mut message = None;
        match cmd {
            Toggle => {
                message = Some(if !d.s.model.bounds.spatial() {
                    "当前几何共面。可以旋转查看，未添加高度。"
                } else {
                    "左键拖动旋转，中键平移，滚轮缩放。双击构件设置旋转中心。"
                })
            }
            Orbit | Pan => {
                o.pan = cmd == Pan;
                o.reset_measure();
            }
            Distance => {
                o.pan = false;
                o.measuring = !o.measuring;
                o.selected = None;
                o.ruler.clear();
                if o.measuring {
                    message = Some("在模型上单击两点。可拖动旋转后再取第二点，Esc 退出。");
                }
            }
            CopyDistance => return Err("请先在三维视口点取两点。".into()),
            Mode(m) => {
                o.style = m;
                if d.s.model.faces.is_empty() {
                    message = Some("当前模型只有边线，没有可着色或遮挡的面。")
                }
            }
            Mark => {
                o.saved = Some(o.camera);
                message = Some("已记住本页的三维视角。")
            }
            Recall => {
                let saved = o.saved.ok_or("请先记住一个三维视角。")?;
                o.remember();
                o.camera = saved
            }
            Prior | Next => o.history(cmd == Next),
            Clear => {
                o.reset_measure();
                o.selected = None;
                o.pan = false;
            }
            CopyId => return Err("请先单击一个三维对象。".into()),
            Focus | Center | HideLayer | Solo => {
                let hit = o.selected.ok_or("请先单击图中的三维对象。")?;
                let part =
                    d.s.model
                        .parts
                        .get(hit.index)
                        .ok_or("对象已不可用，请重新选择。")?;
                let layer = part.layer;
                match cmd {
                    HideLayer => d.toggle(layer),
                    Solo => d.isolate(layer),
                    Focus => {
                        o.remember();
                        o.camera.fit(part.bounds, d.s.model.bounds, view.size());
                        o.camera.pinned = true;
                        o.pan = false;
                    }
                    _ => {
                        o.remember();
                        o.camera.point_at(hit.point, d.s.model.bounds);
                        o.camera.pinned = true;
                        o.pan = false;
                        message = Some("已将拾取点设为旋转中心。按 F 显示全图。")
                    }
                }
            }
            AutoPivot => {
                o.remember();
                o.camera.pinned = false;
                o.prepare_turn(&d.s.model, &d.s.layers, view, None);
                message = Some("已启用动态旋转中心。拖动时优先围绕按下位置的几何旋转。");
            }
            Fit | Home => {
                o.remember();
                if cmd == Home {
                    o.reset_measure();
                    (o.camera.yaw, o.camera.pitch) = Preset::Iso.angles();
                    o.camera.perspective = false;
                    o.selected = None;
                    o.pan = false;
                }
                o.fit(&d.s.model, &d.s.layers, view.size());
            }
            View(preset) => {
                o.remember();
                o.prepare_turn(&d.s.model, &d.s.layers, view, None);
                (o.camera.yaw, o.camera.pitch) = preset.angles();
            }
            Turn(dx, dy) => {
                o.remember();
                o.prepare_turn(&d.s.model, &d.s.layers, view, None);
                o.camera
                    .rotate(p(dx as f64, dy as f64) * 10f64.to_radians());
            }
            ZoomIn | ZoomOut => {
                o.remember();
                o.camera
                    .zoom(view.mid(), view, if cmd == ZoomIn { 1.25 } else { 0.8 });
            }
            Perspective => {
                o.remember();
                o.camera.toggle_projection(view, d.s.model.bounds);
            }
        }
        if let Some(msg) = message {
            self.say(msg)
        }
        Ok(())
    }
    pub fn spatial_focus_at(&mut self, q: Pt) -> Res<()> {
        let view = self.layout().view;
        let Some(d) = self.active() else {
            return Ok(());
        };
        let hit = crate::orbit_draw::pick(
            &d.s.model,
            &d.s.layers,
            d.orbit.camera,
            d.orbit.style,
            view,
            q,
        );
        d.orbit.selected = hit;
        self.spatial(if hit.is_some() { O::Center } else { O::Fit })
    }
}
