//! One command catalog backs the toolbar, native context menus and keyboard preferences.
use crate::{
    app::{Action as A, App},
    measure::{Tool as T, write_checked},
    page::Pane,
    reader::Res,
    studio::Cmd::{self, *},
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf};
pub const CATEGORIES: [&str; 10] = [
    "文件", "视图", "选区", "测量", "批注", "识别", "对比", "编辑", "转换", "设置",
];
pub const CONTEXT: usize = 20;
pub const RECENT: usize = 21;
pub const COMPARE: usize = 22;
pub const VERSIONS: usize = 23;
pub const T3: usize = 24;
pub const SPATIAL: usize = 25;
pub const DIRECTIONS: usize = 26;
use crate::orbit::{Command as O, Preset as P, Style as M};

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub recent: Vec<PathBuf>,
    pub keys: BTreeMap<String, String>,
    pub compact: bool,
    pub paper: bool,
    pub original: bool,
}
impl Preferences {
    pub fn path() -> Option<PathBuf> {
        Some(
            std::env::current_exe()
                .ok()?
                .parent()?
                .join("TuYueCAD.settings.json"),
        )
    }
    pub fn load() -> Self {
        Self::path()
            .and_then(|p| {
                if std::fs::metadata(&p).ok()?.len() > 512 * 1024 {
                    return None;
                }
                let mut v: Self = serde_json::from_slice(&std::fs::read(p).ok()?).ok()?;
                v.recent.truncate(20);
                v.keys.retain(|k, v| k.len() < 20 && v.len() < 100);
                Some(v)
            })
            .unwrap_or_default()
    }
    pub fn save(app: &App) -> Res<()> {
        let data=serde_json::to_vec_pretty(&serde_json::json!({"keys":app.preferences.keys,"recent":app.latest,"compact":app.preferences.compact,"paper":app.paper,"original":app.original})).map_err(|e|e.to_string())?;
        write_checked(&Self::path().ok_or("无法确定程序目录。")?, &data, "json")
    }
}
pub struct Item {
    pub label: String,
    pub action: Option<A>,
    pub check: bool,
}
fn def(index: usize) -> Vec<(&'static str, A)> {
    use A::{Do as D, Spatial as S, Tool};
    let sep = ("", A::Help);
    match index {
        0 => vec![
            ("打开图纸或分享包\tCtrl+O", A::Open),
            ("最近打开…", D(RecentMenu)),
            ("打开 PDF…", D(OpenPdf)),
            sep,
            ("保存标注\tCtrl+S", A::Save),
            ("标注另存为…", A::SaveAs),
            ("载入标注…", A::LoadNotes),
            ("合并同图标注…", D(MergeMarks)),
            ("图纸和标注打包…", D(Bundle)),
            ("将打开的图纸另存为项目…", D(ProjectCreate)),
            ("把当前图加入项目修订…", D(ProjectAppend)),
            ("项目修订清单", D(ProjectList)),
            sep,
            ("当前视图 PNG…", A::Snapshot),
            ("当前视图或选区 PDF…", D(ExportPdf)),
            ("全部页签合并 PDF…", D(ExportAllPdf)),
            ("打印选区或视图\tCtrl+P", A::Print),
            ("纯黑打印选区或视图…", D(MonoPrint)),
        ],
        1 => vec![
            ("三维视口\tF4", S(O::Toggle)),
            ("三维方向与投影…", A::Menu(DIRECTIONS)),
            sep,
            ("显示全图\tF", A::Fit),
            ("框选放大\tZ", Tool(T::Window)),
            ("上一视图\tAlt+←", A::Previous),
            ("下一视图\tAlt+→", A::Next),
            ("命名视点…", D(SaveView)),
            ("视点管理", D(Views)),
            sep,
            ("旋转 90°", A::Rotate),
            ("指定旋转角度…", D(RotateBy)),
            ("恢复方向", A::North),
            sep,
            ("灰色显示", D(Gray)),
            ("显示多段线线宽", D(Lineweights)),
            ("文字样式与字体替代", D(Fonts)),
            ("为本图指定显示字体…", D(FontOverride)),
            ("明暗背景\tB", A::Paper),
            ("CAD 原色", A::Colors),
            ("图层管理", A::Pane(Pane::Layers)),
            ("原图层状态与编辑锁", D(LayerStates)),
            ("冻结与解冻图层", D(FreezePanel)),
            ("解冻全部图层", D(ThawAll)),
            ("重生成", D(Regenerate)),
            ("全屏\tF11", A::ToggleFull),
        ],
        2 => vec![
            ("矩形选区\tCtrl+R", D(Region)),
            ("多边形选区", D(Polygon)),
            ("清除选区和高亮", D(ClearRegion)),
            sep,
            ("查找选区图元…", D(FindInRegion)),
            ("提取文字", D(Text)),
            ("提取表格", D(Table)),
            ("范围批量测量", D(MeasureAll)),
            sep,
            ("加入图框列表", D(AddFrame)),
            ("分割选区为 DXF…", D(ExportDxf)),
            ("选区另存 PDF…", D(ExportPdf)),
        ],
        3 => vec![
            ("测距\tD", Tool(T::Distance)),
            ("连续长度\tL", Tool(T::Length)),
            ("点到直线\tP", Tool(T::Perpendicular)),
            ("三点角度\tG", Tool(T::Angle)),
            ("点选两条直线量角", D(AngleLines)),
            ("量图元、弧长或填充净面积\tQ", Tool(T::Trace)),
            ("圆与弧详情", D(MeasureCircle)),
            ("面积与周长\tA", Tool(T::Area)),
            ("批量测量选区或点选集", D(MeasureAll)),
            ("批量测量所选图层", D(MeasureLayer)),
            ("量取辅助线和闭合区域", D(MeasureGuides)),
            sep,
            ("选中记录的分段长度", D(Segments)),
            ("计算侧面积…", D(Side)),
            ("面积内外偏移…", D(Offset)),
            sep,
            ("按类型统计", D(Stats)),
            ("按颜色统计", D(StatsColor)),
            ("按分类统计", D(StatsGroup)),
            ("导出测量 CSV\tCtrl+E", A::Csv),
            sep,
            ("校准比例\tK", Tool(T::Calibrate)),
            ("恢复原图比例", A::ResetScale),
            ("长度使用米", A::ToggleUnit),
            ("面积使用平方毫米", D(ToggleAreaUnit)),
            ("吸附开关\tF3", A::ToggleSnap),
        ],
        4 => vec![
            ("文字\tT", Tool(T::Note)),
            ("箭头\tR", Tool(T::Arrow)),
            ("带文字引线", D(NewLeader)),
            ("辅助线", Tool(T::Line)),
            ("矩形\tM", Tool(T::Rect)),
            ("椭圆", Tool(T::Ellipse)),
            ("云线", Tool(T::Cloud)),
            ("任意线", Tool(T::Sketch)),
            ("照片…", D(Photo)),
            ("顺序计数\tC", Tool(T::Count)),
            sep,
            ("分类管理", D(ManageGroups)),
            ("新建或切换分类…", D(Group)),
            ("隐藏所有标注", D(ToggleAllNotes)),
            ("查找标注…", D(FindNotes)),
            ("修改选中标注文字…", D(EditNote)),
            ("修改选中标注分类…", D(ChangeGroup)),
            ("修改选中标注颜色…", D(NoteColor)),
            ("标注字号…", D(NoteSize)),
            ("移动选中标注", D(MoveNote)),
            ("仅移动测量数值", D(LabelPoint)),
            ("单条测量比例…", D(RecordFactor)),
            ("复制到新位置", D(DuplicateNote)),
            ("复制标注到其他图纸", D(CopyNote)),
            ("复制当前分类的标注", D(CopyGroup)),
            ("复制选区内的标注", D(CopyRegion)),
            ("粘贴标注", D(PasteNote)),
            ("当前分类批量改比例…", D(GroupFactor)),
            ("当前分类批量改色…", D(GroupStyle)),
            ("当前分类批量改字号…", D(GroupSize)),
            ("当前分类移到…", D(GroupMove)),
        ],
        5 => vec![
            ("点选同形或同名块", D(Similar)),
            ("同名且同尺寸的块", D(SameSize)),
            ("按选区识别组合图形", D(Pattern)),
            ("识别组合并包含镜像", D(MirrorPattern)),
            ("代理缓存明细", D(ProxyAll)),
            ("仅看待核对代理", D(ProxyProblems)),
            ("查文字、块名和句柄\tCtrl+F", A::Search),
            ("范围查找…", D(FindInRegion)),
            ("提取文字", D(Text)),
            ("提取表格", D(Table)),
            sep,
            ("识别图框", D(Frames)),
            ("查看图框清单", D(ShowFrames)),
            ("加入当前矩形选区", D(AddFrame)),
            ("移除已选图框", D(RemoveFrame)),
            ("清空图框", D(ClearFrames)),
            sep,
            ("查看最近结果", D(Report)),
            ("复制结果", D(CopyReport)),
            ("导出 Excel…", D(ExportXlsx)),
        ],
        6 => vec![
            ("图纸对比", D(CompareMenu)),
            ("指定两点基准", D(Pin)),
            ("清除本图基准", D(ClearPin)),
            sep,
            ("切换显示模式", D(DiffMode)),
            ("退出对比", D(StopDiff)),
            ("查看差异结果", D(DiffReport)),
            ("导出对比表…", D(ExportDiff)),
        ],
        7 => vec![
            ("图纸检查与清理", D(Audit)),
            ("撤销图元修改\tCtrl+Alt+Z", D(UndoEdit)),
            ("重做图元修改\tCtrl+Alt+Y", D(RedoEdit)),
            sep,
            ("修改选中文字…", D(EditText)),
            ("查找替换…", D(ReplaceText)),
            ("选区文字顺序编号…", D(NumberText)),
            ("指定变换基点", D(PickOrigin)),
            ("移动", D(Move)),
            ("复制", D(Copy)),
            ("镜像", D(Mirror)),
            ("旋转…", D(Rotate)),
            ("缩放…", D(Scale)),
            ("打断单段图元", D(Break)),
            ("分解所选块", D(Explode)),
            ("删除所选图元", D(Delete)),
            sep,
            ("跨图复制图元", D(CopyGeometry)),
            ("粘贴图元", D(PasteGeometry)),
            ("锁定或解锁所选图层", D(LockLayer)),
            ("解除全部编辑锁", D(UnlockLayers)),
            ("恢复原图编辑锁", D(RestoreLocks)),
            sep,
            ("绘制直线", D(DrawLine)),
            ("绘制多段线", D(DrawPoly)),
            ("绘制矩形", D(DrawRect)),
            ("绘制圆", D(DrawCircle)),
            ("绘制三点弧", D(DrawArc)),
            ("添加 CAD 文字", D(DrawText)),
            ("另存二维 DWG…", D(ExportDwg)),
        ],
        8 => vec![
            ("二维 DWG 副本…", D(ExportDwg)),
            ("二维 DXF 副本…", D(ExportDxf)),
            ("天正 T3 转换…", D(T3Menu)),
            ("展开代理显示图形…", D(ExportFlat)),
            ("原图版本转换…", D(VersionMenu)),
            sep,
            ("布局与 PDF 页", D(Layouts)),
            ("外部参照管理", D(References)),
            ("影像与嵌入对象", D(PictureList)),
            ("手动附着参照…", D(ImportRef)),
            ("打开 PDF 提取图元…", D(OpenPdf)),
            ("当前 PDF 各页转 DXF…", D(PdfBatch)),
            sep,
            ("识别图框", D(Frames)),
            ("按图框分割 DXF…", D(ExportFrames)),
            ("按图框分割 DWG…", D(ExportFramesDwg)),
            ("多图框合并 PDF…", D(ExportFramesPdf)),
            ("每个图框一份 PDF（ZIP）…", D(ExportFramesSeparate)),
            ("多页签合并 PDF…", D(ExportAllPdf)),
        ],
        9 => vec![
            ("精简工具栏", D(Compact)),
            ("快捷键设置…", D(Shortcuts)),
            ("恢复默认设置", D(ResetProfile)),
            ("使用帮助\tF1", A::Help),
            ("图纸读取信息", A::Issues),
            ("MCP 接入", A::Pane(Pane::Mcp)),
            ("关于图阅", D(Info)),
        ],
        T3 => vec![
            ("预检天正对象与缓存", D(T3Audit)),
            ("离线转普通 DWG（T3 兼容）…", D(T3Export)),
            ("批量离线转换和清单…", D(T3Batch)),
            sep,
            ("天正原生导出 TSAVEAS…", D(T3Tangent)),
            ("用 CAD 快速看图转 T3…", D(T3Reader)),
            ("中望 CAD 天正导出…", D(T3Zwcad)),
            sep,
            ("核对同目录的 _t3.dwg", D(T3Sibling)),
            ("核对已有 T3 与原图…", D(T3Check)),
            ("打开已核对的候选图纸", D(T3Open)),
            ("停止等待外部结果", D(T3Stop)),
        ],
        SPATIAL => vec![
            ("环绕旋转\tV", S(O::Orbit)),
            ("平移\tH", S(O::Pan)),
            ("显示全图\tF", S(O::Fit)),
            ("恢复等轴测全图\tHome", S(O::Home)),
            ("方向与投影…", A::Menu(DIRECTIONS)),
            sep,
            ("动态旋转中心", S(O::AutoPivot)),
            ("以选中点为旋转中心", S(O::Center)),
            ("聚焦选中对象\tEnter", S(O::Focus)),
            ("三维两点测距\tShift+D", S(O::Distance)),
            ("复制三维测距结果", S(O::CopyDistance)),
            ("复制三维对象路径\tCtrl+C", S(O::CopyId)),
            ("隐藏对象图层", S(O::HideLayer)),
            ("独显对象图层", S(O::Solo)),
            ("清除选择或测距\tEsc", S(O::Clear)),
            sep,
            ("着色带边", S(O::Mode(M::Shaded))),
            ("消隐", S(O::Mode(M::Hidden))),
            ("线框", S(O::Mode(M::Wire))),
            ("透视投影\t5", S(O::Perspective)),
            sep,
            ("记住三维视角", S(O::Mark)),
            ("恢复记住的视角", S(O::Recall)),
            ("返回二维图纸\tF4", S(O::Toggle)),
        ],
        DIRECTIONS => vec![
            ("等轴测\t0", S(O::View(P::Iso))),
            sep,
            ("俯视\t7", S(O::View(P::Top))),
            ("仰视\tCtrl+7", S(O::View(P::Bottom))),
            ("前视\t1", S(O::View(P::Front))),
            ("后视\tCtrl+1", S(O::View(P::Back))),
            ("右视\t3", S(O::View(P::Right))),
            ("左视\tCtrl+3", S(O::View(P::Left))),
            sep,
            ("透视投影\t5", S(O::Perspective)),
            ("恢复等轴测全图\tHome", S(O::Home)),
        ],
        CONTEXT => vec![
            ("全图\tF", A::Fit),
            ("矩形选区\tCtrl+R", D(Region)),
            ("清除选区", D(ClearRegion)),
            ("只看所属层", A::KeepLayer),
            ("隐藏所属层", A::HideLayer),
            ("查找\tCtrl+F", A::Search),
            sep,
            ("连续长度\tL", Tool(T::Length)),
            ("量图元\tQ", Tool(T::Trace)),
            ("面积\tA", Tool(T::Area)),
            ("点选同形或同名块", D(Similar)),
            ("按选区识别组合图形", D(Pattern)),
            ("提取文字", D(Text)),
            ("提取表格", D(Table)),
            ("分类管理", D(ManageGroups)),
            ("测量统计", D(Stats)),
            sep,
            ("图纸对比", D(CompareMenu)),
            ("导出 PDF…", D(ExportPdf)),
            ("打印\tCtrl+P", A::Print),
            ("背景\tB", A::Paper),
            ("重生成", D(Regenerate)),
        ],
        _ => vec![],
    }
}
pub fn items(app: &App, index: usize) -> Vec<Item> {
    let item = |label: String, c: Cmd| Item {
        label,
        action: Some(A::Do(c)),
        check: false,
    };
    if index == RECENT {
        let mut v = app
            .latest
            .iter()
            .enumerate()
            .map(|(i, path)| {
                item(
                    path.to_string_lossy()
                        .trim_start_matches(r"\\?\")
                        .replace('&', "&&"),
                    Recent(i),
                )
            })
            .collect::<Vec<_>>();
        if !v.is_empty() {
            v.push(item("清除最近记录".into(), ClearRecent))
        }
        return v;
    }
    if index == COMPARE {
        return app
            .pages
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != app.current)
            .map(|(i, d)| item(format!("参照  {}", d.s.name.replace('&', "&&")), Compare(i)))
            .collect();
    }
    if index == VERSIONS {
        return [2000, 2004, 2007, 2010, 2013, 2018]
            .into_iter()
            .map(|v| item(format!("DWG {v}…"), Version(v)))
            .collect();
    }
    def(index)
        .into_iter()
        .filter(|(_, a)| {
            app.doc().is_some()
                || matches!(
                    a,
                    A::Open | A::Do(RecentMenu | OpenPdf | Info | T3Menu | T3Batch)
                )
        })
        .map(|(label, action)| {
            let check = match action {
                A::Spatial(cmd) => app.doc().is_some_and(|d| {
                    d.orbit.active
                        && match cmd {
                            O::Toggle => index != SPATIAL,
                            O::Orbit => !d.orbit.pan && !d.orbit.measuring,
                            O::Distance => d.orbit.measuring,
                            O::AutoPivot => !d.orbit.camera.pinned,
                            O::Pan => d.orbit.pan,
                            O::View(p) => d.orbit.camera.preset() == Some(p),
                            O::Perspective => d.orbit.camera.perspective,
                            O::Mode(m) => d.orbit.style == m,
                            _ => false,
                        }
                }),
                A::Do(Compact) => app.preferences.compact,
                A::Paper => app.paper,
                A::Colors => app.original,
                A::ToggleFull => app.full,
                A::ToggleUnit => app.doc().is_some_and(|d| d.scale().metres),
                A::Do(ToggleAreaUnit) => app.doc().is_some_and(|d| d.scale().square_mm),
                A::Do(Gray) => app.doc().is_some_and(|d| d.studio.gray),
                A::Do(Lineweights) => app.doc().is_some_and(|d| d.studio.widths),
                A::Do(ToggleAllNotes) => app.doc().is_some_and(|d| d.studio.hide_notes),
                A::ToggleSnap => app.doc().is_some_and(|d| d.snap),
                A::Tool(t) => app.doc().is_some_and(|d| d.tool == t),
                _ => false,
            };
            let label = if let Some((key, _)) = app
                .preferences
                .keys
                .iter()
                .find(|(_, v)| **v == label.split('\t').next().unwrap_or(label))
            {
                format!("{}\t{}", label.split('\t').next().unwrap_or(label), key)
            } else {
                label.to_string()
            };
            Item {
                action: (!label.is_empty()).then_some(action),
                label,
                check,
            }
        })
        .collect()
}
pub fn lookup(name: &str) -> Option<A> {
    let clean = |s: &str| {
        s.split('\t')
            .next()
            .unwrap_or("")
            .trim_end_matches('…')
            .to_owned()
    };
    if name.is_empty() {
        return None;
    }
    (0..CATEGORIES.len())
        .chain([T3])
        .flat_map(def)
        .find(|(s, _)| clean(s) == clean(name))
        .map(|(_, action)| action)
}
pub fn change_key(app: &mut App, input: &str) -> Res<()> {
    if input.trim().is_empty() {
        app.preferences.keys.clear();
        return Preferences::save(app);
    }
    let (key, label) = input
        .split_once('=')
        .ok_or("示例 J=测距，输入的命令名与菜单一致。")?;
    let key = key.trim().to_uppercase();
    let letter = key.strip_prefix("CTRL+").unwrap_or(&key);
    if letter.len() != 1 || !letter.as_bytes()[0].is_ascii_uppercase() {
        return Err("快捷键支持英文字母或 Ctrl 加字母。".into());
    }
    if matches!(
        key.as_str(),
        "CTRL+S" | "CTRL+O" | "CTRL+W" | "CTRL+Z" | "CTRL+Y"
    ) {
        return Err("打开、保存、关闭、撤销和重做快捷键不可覆盖。".into());
    }
    let action = lookup(label.trim()).ok_or("找不到对应菜单命令。")?;
    let full = (0..CATEGORIES.len())
        .chain([T3])
        .flat_map(def)
        .find(|(_, a)| *a == action)
        .map(|v| v.0.split('\t').next().unwrap_or(""))
        .ok_or("命令不可分配。")?;
    app.preferences.keys.retain(|_, v| v != full);
    app.preferences.keys.insert(key, full.to_owned());
    Preferences::save(app)
}
