//! Shared desktop workspace. Each tab owns its selection, reports and editing history.
use crate::{
    app::Action,
    geo::*,
    measure::*,
    page::{Page, Pane, Prompt},
    reader::Res,
    scene::*,
};
use std::{
    collections::{BTreeSet, HashSet},
    sync::Arc,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cmd {
    Recent(usize),
    RecentMenu,
    ClearRecent,
    OpenPdf,
    Info,
    Gray,
    ProxyAll,
    ProxyProblems,
    Fonts,
    FontOverride,
    Lineweights,
    Regenerate,
    RotateBy,
    SaveView,
    Views,
    View(usize),
    DeleteView(usize),
    Compact,
    Shortcuts,
    Region,
    Polygon,
    ClearRegion,
    FindInRegion,
    FindNotes,
    Text,
    Table,
    Similar,
    SameSize,
    Pattern,
    MirrorPattern,
    Frames,
    AddFrame,
    RemoveFrame,
    ClearFrames,
    ShowFrames,
    UseFrame(usize),
    MeasureAll,
    MeasureLayer,
    MeasureGuides,
    MeasureCircle,
    AngleLines,
    Side,
    Offset,
    Segments,
    Stats,
    StatsColor,
    StatsGroup,
    Group,
    ManageGroups,
    SetGroup(usize),
    HideGroup(usize),
    ToggleAllNotes,
    EditNote,
    NoteSize,
    ChangeGroup,
    NoteColor,
    GroupStyle,
    GroupSize,
    GroupMove,
    MoveNote,
    LabelPoint,
    CopyGroup,
    CopyRegion,
    GroupFactor,
    RecordFactor,
    DuplicateNote,
    Photo,
    NewLeader,
    MergeMarks,
    Bundle,
    ProjectCreate,
    ProjectAppend,
    ProjectList,
    ProjectRevision(usize),
    Pin,
    ClearPin,
    CompareMenu,
    Compare(usize),
    DiffMode,
    DiffReport,
    ExportDiff,
    StopDiff,
    ToggleAreaUnit,
    FreezePanel,
    ToggleFreeze(usize),
    ThawAll,
    LayerStates,
    ToggleLock(usize),
    RestoreLocks,
    LockLayer,
    UnlockLayers,
    EditText,
    ReplaceText,
    NumberText,
    Move,
    Copy,
    Mirror,
    Scale,
    Rotate,
    Delete,
    Explode,
    Break,
    DrawLine,
    DrawPoly,
    DrawRect,
    DrawCircle,
    DrawArc,
    DrawText,
    CopyGeometry,
    PasteGeometry,
    Audit,
    CleanGeometry,
    UndoEdit,
    RedoEdit,
    CopyNote,
    PasteNote,
    ExportDxf,
    ExportDwg,
    ExportFlat,
    T3Menu,
    T3Audit,
    T3Export,
    T3Tangent,
    T3Reader,
    T3Zwcad,
    T3Check,
    T3Sibling,
    T3Batch,
    T3Open,
    T3Stop,
    VersionMenu,
    Version(u16),
    ExportFrames,
    ExportFramesDwg,
    PdfBatch,
    ExportPdf,
    ExportAllPdf,
    ExportFramesPdf,
    ExportFramesSeparate,
    MonoPrint,
    ExportXlsx,
    References,
    LoadRef(usize),
    DetachRef(usize),
    Layouts,
    ReadLayout(usize),
    ImportRef,
    PictureList,
    BindImage(usize),
    PickOrigin,
    CopyReport,
    LocateRow(usize),
    Report,
    ResetProfile,
}
#[derive(Clone, Debug)]
pub struct Region {
    pub points: Vec<Pt>,
    pub bounds: Bounds,
}
impl Region {
    pub fn rect(b: Bounds) -> Self {
        Self {
            points: vec![b.lo, p(b.hi.x, b.lo.y), b.hi, p(b.lo.x, b.hi.y)],
            bounds: b,
        }
    }
    pub fn new(ps: Vec<Pt>) -> Res<Self> {
        let mut b = Bounds::default();
        for &q in &ps {
            b.extend(q)
        }
        if !b.valid() || b.size().x < 1e-9 || b.size().y < 1e-9 {
            return Err("范围没有宽度或高度，请重新取点。".into());
        }
        if ps.len() == 2 {
            return Ok(Self::rect(b));
        }
        if ps.len() > 1024
            || ps.len() < 3
            || !simple(&ps.iter().copied().map(Knot::from).collect::<Vec<_>>())
        {
            return Err("选区需要至少三个顶点且不能自交。".into());
        }
        Ok(Self {
            points: ps,
            bounds: b,
        })
    }
    pub fn contains(&self, q: Pt) -> bool {
        if !self.bounds.contains(q) {
            return false;
        }
        let mut inside = false;
        for (&a, &b) in self.points.iter().zip(self.points.iter().cycle().skip(1)) {
            if project(a, b, q, true).dist(q) <= 1e-9 {
                return true;
            }
            if (a.y > q.y) != (b.y > q.y) && q.x < (b.x - a.x) * (q.y - a.y) / (b.y - a.y) + a.x {
                inside = !inside
            }
        }
        inside
    }
    pub fn covers(&self, s: &Shape) -> bool {
        if let Some(text) = &s.label {
            return self.contains(text.origin);
        }
        crate::clip::entirely_inside(s, self)
    }
}
#[derive(Clone, Debug)]
pub enum Cell {
    Text(String),
    Number(f64),
    Empty,
}
impl Cell {
    pub fn string(&self) -> String {
        match self {
            Self::Text(s) => s.clone(),
            Self::Number(x) => num(*x),
            Self::Empty => String::new(),
        }
    }
}
impl From<&str> for Cell {
    fn from(s: &str) -> Self {
        Self::Text(s.to_owned())
    }
}
impl From<&String> for Cell {
    fn from(s: &String) -> Self {
        Self::Text(s.clone())
    }
}
impl From<String> for Cell {
    fn from(s: String) -> Self {
        Self::Text(s)
    }
}
impl From<f64> for Cell {
    fn from(x: f64) -> Self {
        if x.is_finite() {
            Self::Number(x)
        } else {
            Self::Empty
        }
    }
}
impl From<usize> for Cell {
    fn from(x: usize) -> Self {
        Self::Number(x as f64)
    }
}
impl From<Option<f64>> for Cell {
    fn from(v: Option<f64>) -> Self {
        v.map_or(Self::Empty, Self::from)
    }
}
#[derive(Default, Clone, Debug)]
pub struct Sheet {
    pub title: String,
    pub headers: Vec<String>,
    pub rows: Vec<Vec<Cell>>,
    pub merges: Vec<(usize, usize, usize, usize)>,
}
impl Sheet {
    pub fn new(title: &str, headers: &[&str]) -> Self {
        Self {
            title: title.to_owned(),
            headers: headers.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        }
    }
    pub fn push(&mut self, row: Vec<Cell>) {
        self.rows.push(row);
    }
    pub fn tsv(&self) -> String {
        let safe = |s: String| {
            let mut v = s.replace(['\t', '\n', '\r'], " ");
            if v.trim_start().starts_with(['=', '+', '-', '@']) && v.parse::<f64>().is_err() {
                v.insert(0, '\'')
            }
            v
        };
        let mut s = self
            .headers
            .iter()
            .cloned()
            .map(safe)
            .collect::<Vec<_>>()
            .join("\t");
        for row in &self.rows {
            if !s.is_empty() {
                s.push_str("\r\n")
            }
            s.push_str(
                &row.iter()
                    .map(|v| safe(v.string()))
                    .collect::<Vec<_>>()
                    .join("\t"),
            );
        }
        s
    }
}
#[derive(Clone, Debug)]
pub enum Jump {
    Shape(usize),
    Record(usize),
    Focus(Bounds),
    Command(Cmd),
    None,
}
#[derive(Clone, Debug)]
pub struct Row {
    pub title: String,
    pub hint: String,
    pub jump: Jump,
    pub color: u32,
}
#[derive(Default, Clone)]
pub struct Report {
    pub title: String,
    pub subtitle: String,
    pub rows: Vec<Row>,
    pub sheets: Vec<Sheet>,
}
impl Report {
    pub fn new(title: &str, subtitle: impl Into<String>) -> Self {
        Self {
            title: title.to_owned(),
            subtitle: subtitle.into(),
            ..Default::default()
        }
    }
    pub fn row(&mut self, title: impl Into<String>, hint: impl Into<String>, jump: Jump) {
        self.rows.push(Row {
            title: title.into(),
            hint: hint.into(),
            jump,
            color: 0,
        })
    }
    pub fn color(&mut self, ink: u32) {
        if let Some(row) = self.rows.last_mut() {
            row.color = ink
        }
    }
    pub fn table(&mut self, table: Sheet) {
        self.sheets.push(table)
    }
    pub fn tsv(&self) -> String {
        if !self.sheets.is_empty() {
            return self
                .sheets
                .iter()
                .map(Sheet::tsv)
                .collect::<Vec<_>>()
                .join("\r\n\r\n");
        }
        let mut sh = Sheet::new(&self.title, &["项目", "说明"]);
        for row in &self.rows {
            sh.push(vec![(&row.title).into(), (&row.hint).into()])
        }
        sh.tsv()
    }
}
#[derive(Default)]
pub struct Studio {
    pub gray: bool,
    pub font: String,
    pub widths: bool,
    pub hide_notes: bool,
    pub hidden: BTreeSet<String>,
    pub group: String,
    pub note_size: f64,
    pub region: Option<Region>,
    pub picking: Option<Cmd>,
    pub angle_first: Option<(Pt, Pt, Pt)>,
    pub report: Arc<Report>,
    pub t3_candidate: Option<(std::path::PathBuf, String)>,
    pub matches: Vec<usize>,
    pub frames: Vec<Bounds>,
    pub frame_sources: Vec<(Bounds, usize, bool)>,
    pub photo: Option<(String, Arc<str>)>,
    pub locked: HashSet<usize>,
    pub registration: Vec<Pt>,
    pub origin: Option<Pt>,
    pub compare: Option<crate::compare::Diff>,
    pub editor: crate::edit::Editor,
    pub movable: Vec<Mark>,
    pub shapes: Vec<crate::edit::Clip>,
}
impl Page {
    pub fn report(&mut self, r: Report) {
        self.studio.report = Arc::new(r);
        self.pane(Pane::Report)
    }
    pub fn within(&self, s: &Shape) -> bool {
        self.studio
            .region
            .as_ref()
            .is_none_or(|region| region.covers(s))
    }
    pub fn scope(&self) -> Vec<usize> {
        if let Some(region) = &self.studio.region {
            self.s
                .range(region.bounds)
                .into_iter()
                .filter(|&i| region.covers(&self.s.items[i]))
                .collect()
        } else {
            self.s
                .items
                .iter()
                .enumerate()
                .filter(|(_, s)| s.visible(&self.s.layers))
                .map(|(i, _)| i)
                .collect()
        }
    }
    pub fn selection(&self) -> Res<Vec<usize>> {
        let ids = if self.studio.region.is_some() {
            self.scope()
        } else {
            self.sel.into_iter().collect()
        };
        if ids.is_empty() {
            return Err("请先单击图元，或在“选区”菜单中划定范围。".into());
        }
        Ok(ids)
    }
    pub fn shown_mark(&self, m: &Mark) -> bool {
        !self.studio.hide_notes && !self.studio.hidden.contains(m.category())
    }
    pub fn mark_index(&self) -> Res<usize> {
        self.highlighted
            .filter(|&i| i < self.journal.doc.marks.len())
            .ok_or_else(|| "请在“测量标注”中点选一条记录。".to_string())
    }
    pub fn mark_default(&self, m: &mut Mark) {
        m.group = self.studio.group.clone();
        m.size = self.studio.note_size.max(0.5);
    }
    pub fn add_marks(&mut self, mut marks: Vec<Mark>) -> Res<()> {
        for m in &mut marks {
            self.mark_default(m)
        }
        self.journal.add_many(marks)?;
        self.after_mark();
        Ok(())
    }
    pub fn after_mark(&mut self) {
        self.studio.hide_notes = false;
        if let Some(m) = self.journal.doc.marks.last() {
            self.studio.hidden.remove(m.category());
        }
        self.pending.clear();
        self.highlighted = self.journal.doc.marks.len().checked_sub(1);
        self.sel = None;
        self.snap_hint.clear();
        self.nearest = None;
        self.pane(Pane::History);
    }
    pub fn entry(cmd: Cmd, value: impl Into<String>) -> Prompt {
        Prompt::Extra(cmd, value.into())
    }
    pub fn start_pick(&mut self, c: Cmd) {
        self.pending.clear();
        self.nearest = None;
        self.snap_hint.clear();
        self.studio.angle_first = None;
        self.studio.picking = Some(c);
        self.tool = Tool::Pick;
    }
    pub fn finish_pick(&mut self) -> Res<Option<Prompt>> {
        use Cmd::*;
        let cmd = self.studio.picking.ok_or("没有取点操作。")?;
        let ps = self.pending.iter().map(|v| v.pt).collect::<Vec<_>>();
        if ps.is_empty() {
            return Err("请在图纸上取点。".into());
        }
        let mut pr = None;
        match cmd {
            Region | Polygon => {
                if cmd == Polygon && ps.len() < 3 {
                    return Err("多边形范围至少需要三个点。".into());
                }
                let scope = crate::studio::Region::new(ps)?;
                self.studio.region = Some(scope);
                self.sel = None;
                self.studio.matches.clear();
            }
            AngleLines => return Err("请选择第二条直线以完成角度测量。".into()),
            Pin => {
                if ps.len() != 2 || ps[0].dist(ps[1]) < 1e-9 {
                    return Err("请在图中指定两个不同的基准点。".into());
                }
                self.studio.registration = ps;
            }
            PickOrigin => {
                self.studio.origin = Some(ps[0]);
            }
            MoveNote | DuplicateNote | PasteNote | LabelPoint => self.place_mark(cmd, ps[0])?,
            NewLeader => {
                if ps.len() < 2 {
                    return Err("请点击文字位置。".into());
                }
                pr = Some(Prompt::Leader(ps[0], ps[1]))
            }
            DrawText => pr = Some(Prompt::CadText(ps[0])),
            _ => self.complete_draw(cmd, &ps)?,
        }
        self.pending.clear();
        self.tool = Tool::Select;
        self.studio.picking = None;
        self.snap_hint.clear();
        Ok(pr)
    }
    pub fn pick_point(&mut self) -> Res<Option<Prompt>> {
        use Cmd::*;
        let c = self.studio.picking.ok_or("请选择工具。")?;
        if c == AngleLines {
            let h = self
                .nearest
                .ok_or("请在直线或多段线的直边上单击，避开交点。")?;
            let t = &self.s.items[h.item].paths[h.track];
            let start = t.knots[h.seg].pt;
            let end = t.knots[(h.seg + 1) % t.knots.len()].pt;
            if let Some((a, b, first)) =
                self.studio.angle_first.filter(|_| !self.pending.is_empty())
            {
                let u = b - a;
                let v = end - start;
                let den = u.cross(v);
                if den.abs() < u.len() * v.len() * 1e-10 {
                    return Err("两直线平行或重合，请选择其他直线。".into());
                }
                let center = a + u * ((start - a).cross(v) / den);
                if !center.valid() || center.dist(first) < 1e-8 || center.dist(h.pt) < 1e-8 {
                    return Err("请在夹角两侧取点，避开交点。".into());
                }
                let m = Mark::new(
                    Tool::Angle,
                    vec![first.into(), center.into(), h.pt.into()],
                    self.color,
                );
                self.add_marks(vec![m])?;
                self.tool = Tool::Select;
                self.studio.picking = None;
                self.studio.angle_first = None;
            } else {
                self.studio.angle_first = Some((start, end, h.pt));
                self.pending.push(h.pt.into());
            }
            return Ok(None);
        }
        if self
            .pending
            .last()
            .is_some_and(|k| k.pt.dist(self.cursor) < 1e-10)
        {
            return Ok(None);
        }
        if c == Polygon
            && self.pending.len() > 2
            && self.pending[0].pt.dist(self.cursor) < 8. / self.cam.scale
        {
            return self.finish_pick();
        }
        self.pending.push(self.cursor.into());
        let need = match c {
            Polygon | DrawPoly => 0,
            DrawArc => 3,
            MoveNote | DuplicateNote | PasteNote | LabelPoint | PickOrigin | DrawText
            | PasteGeometry | Break => 1,
            _ => 2,
        };
        if need > 0 && self.pending.len() >= need {
            match self.finish_pick() {
                Ok(pr) => return Ok(pr),
                Err(e) => {
                    self.pending.pop();
                    return Err(e);
                }
            }
        }
        Ok(None)
    }
    pub fn tips(&self) -> &'static str {
        use Cmd::*;
        if self.tool == Tool::Pick {
            return match self.studio.picking {
                Some(AngleLines) if self.pending.is_empty() => {
                    "点选第一条直线，点选位置决定夹角的方向"
                }
                Some(AngleLines) => "在夹角另一侧点选第二条直线，避开两线交点",
                Some(Region) => "点选矩形范围的两个对角    选区内图元参与提取、统计、编辑与导出",
                Some(Polygon) => "多边形选区    左键加点    右键或 Enter 完成",
                Some(Pin) => "在两张图分别选相同的两个基准点    第一处定位，第二处确定方向",
                Some(PickOrigin) => "指定旋转、缩放或跨图粘贴的基点",
                Some(DrawPoly) => "绘制多段线    单击加点    右键或 Enter 结束",
                Some(DrawCircle) => "点选圆心，再点圆周上的一点",
                Some(DrawArc) => "绘制三点弧    依次点起点、弧上点、终点",
                Some(Break) => "点击已选线段或弧上的打断点",
                Some(Move | Copy) => "依次点选基点和目标位置    Esc 取消",
                Some(Mirror) => "点选定义镜像轴的两个点",
                Some(NewLeader) => "先点选箭头，再点选文字位置",
                Some(
                    DrawText | MoveNote | DuplicateNote | PasteNote | LabelPoint | PasteGeometry,
                ) => "点选放置位置    Esc 取消",
                _ => "依次点选两个位置    Esc 取消",
            };
        }
        self.tool.tips(self.pending.len())
    }
    pub fn row_action(&mut self, i: usize, size: Pt) -> Res<Option<Action>> {
        let Some(row) = self.studio.report.rows.get(i) else {
            return Ok(None);
        };
        match row.jump.clone() {
            Jump::Command(c) => return Ok(Some(Action::Do(c))),
            Jump::Shape(i) if i < self.s.items.len() => self.locate(i, size, true),
            Jump::Record(i) => self.navigate_mark(i, size),
            Jump::Focus(b) => self.focus(b, size),
            _ => {}
        }
        Ok(None)
    }
}
pub fn value(text: &str) -> Res<f64> {
    let x = text
        .trim()
        .trim_end_matches("mm")
        .trim_end_matches('°')
        .trim()
        .parse::<f64>()
        .map_err(|_| "请输入有效数值。")?;
    if !x.is_finite() || x.abs() > 1e12 {
        return Err("数值超出范围。".into());
    }
    Ok(x)
}
