//! Native file selection and dispatch. All file writes require a user-selected destination.
use super::*;
use crate::{edit::Transform, menus, studio::Cmd};
use std::path::Path;
fn confirm(hwnd: HWND, title: &str, body: &str) -> bool {
    unsafe {
        MessageBoxW(
            hwnd,
            wide(body).as_ptr(),
            wide(title).as_ptr(),
            MB_ICONQUESTION | MB_YESNO | MB_DEFBUTTON2,
        ) == IDYES
    }
}
fn ratio(dst: Option<f64>, src: Option<f64>) -> Res<f64> {
    match (dst, src) {
        (Some(a), Some(b)) => Ok(b / a),
        (None, None) => Ok(1.),
        _ => Err("两图的单位不能直接对应，请先校准比例。".into()),
    }
}
fn allowed_output(app: &App, path: &Path) -> Res<()> {
    let final_name = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    for page in &app.pages {
        if page.s.src == final_name || page.s.src.canonicalize().is_ok_and(|p| p == final_name) {
            return Err("请另存到新文件，不能覆盖已打开的原图。".into());
        }
    }
    Ok(())
}
impl Window {
    pub(super) fn popup(&mut self, index: usize) -> Res<()> {
        let options = menus::items(&self.app, index);
        if options.is_empty() {
            return Err(match index {
                menus::COMPARE => "请先打开两张图纸。当前图作为新图，下一步选择参照图。",
                menus::RECENT => "没有最近打开的图纸。",
                _ => "暂无可用命令。",
            }
            .into());
        }
        let chosen = unsafe {
            let menu = CreatePopupMenu();
            if menu.is_null() {
                return Err("无法创建系统菜单。".into());
            }
            for (i, item) in options.iter().enumerate() {
                let flags = if item.action.is_none() {
                    MF_SEPARATOR
                } else {
                    MF_STRING | if item.check { MF_CHECKED } else { 0 }
                };
                let unavailable = match item.action {
                    Some(Action::Spatial(cmd)) => {
                        use crate::orbit::Command::*;
                        self.app.doc().is_none_or(|d| match cmd {
                            Center | Focus | CopyId | HideLayer | Solo => {
                                d.orbit.selected.is_none()
                            }
                            Recall => d.orbit.saved.is_none(),
                            CopyDistance => d.orbit.ruler.len() != 2,
                            _ => false,
                        })
                    }
                    Some(Action::Do(Cmd::UndoEdit)) => {
                        !self.app.doc().is_some_and(|d| d.studio.editor.can_undo())
                    }
                    Some(Action::Do(Cmd::RedoEdit)) => {
                        !self.app.doc().is_some_and(|d| d.studio.editor.can_redo())
                    }
                    _ => false,
                };
                let flags = if unavailable {
                    flags | MF_GRAYED
                } else {
                    flags
                };
                if AppendMenuW(menu, flags, i + 1, wide(&item.label).as_ptr()) == 0 {
                    DestroyMenu(menu);
                    return Err("无法添加菜单项。".into());
                }
            }
            let mut pt = POINT::default();
            GetCursorPos(&mut pt);
            if index < menus::CATEGORIES.len()
                && let Some(t) = self
                    .app
                    .targets
                    .iter()
                    .find(|t| t.action == Action::Menu(index))
            {
                pt.x = (t.rect.x * self.dpi).round() as i32;
                pt.y = ((t.rect.base() + 2.) * self.dpi).round() as i32;
                ClientToScreen(self.hwnd, &mut pt);
            }
            let cmd = TrackPopupMenu(
                menu,
                TPM_NONOTIFY | TPM_RETURNCMD | TPM_RIGHTBUTTON,
                pt.x,
                pt.y,
                0,
                self.hwnd,
                null(),
            );
            DestroyMenu(menu);
            cmd
        };
        if chosen > 0
            && let Some(a) = options.get(chosen as usize - 1).and_then(|v| v.action)
        {
            self.invoke(a)?
        }
        Ok(())
    }
    fn save_dialog(&self, ext: &str, suffix: &str) -> Res<Option<PathBuf>> {
        let d = self.app.doc().ok_or("请先打开图纸。")?;
        let suggestion = default_name(&d.s.name, suffix)
            .replace(['<', '>', ':', '"', '/', '\\', '|', '?', '*'], "_");
        let out = file_dialog(self.hwnd, true, ext, &suggestion)?.pop();
        if let Some(file) = &out {
            allowed_output(&self.app, file)?
        }
        Ok(out)
    }
    fn open_space(&mut self, index: usize, revision: bool) -> Res<()> {
        let d = self.app.doc().ok_or("请先打开图纸。")?;
        if self.rx.is_some() {
            return Err("请等待当前图纸打开完成。".into());
        }
        let project = d.s.project.as_ref().map(|p| {
            (
                if revision { index } else { p.index },
                p.manifest_hash.clone(),
            )
        });
        let name = if revision {
            if project.is_none() {
                return Err("请先打开项目。".into());
            }
            None
        } else {
            Some(
                d.s.layouts
                    .get(index)
                    .ok_or("找不到选择的布局。")?
                    .1
                    .clone(),
            )
        };
        if let Some(i) = self.app.pages.iter().position(|other| {
            other.s.src == d.s.src
                && other.s.space.as_ref() == name.as_ref()
                && other.s.project.as_ref().map(|p| p.index) == project.as_ref().map(|v| v.0)
        }) {
            return self.invoke(Action::Switch(i));
        }
        let file = d.s.src.clone();
        let hash = d.s.source_hash.clone().unwrap_or_else(|| d.s.hash.clone());
        let (tx, rx) = mpsc::channel();
        thread::Builder::new()
            .name("drawing-space".into())
            .stack_size(24 * 1024 * 1024)
            .spawn(move || {
                let res = std::panic::catch_unwind(|| {
                    if let Some((idx, digest)) = project {
                        return crate::project::open(
                            &file,
                            Some(idx),
                            Some(&digest),
                            name.as_deref(),
                        );
                    }
                    let name = name.ok_or("未指定布局。")?;
                    if let Some(n) = name.strip_prefix("pdf:") {
                        crate::pdf_io::read_page(
                            &file,
                            n.parse::<usize>().map_err(|_| "页码无效。")?,
                            Some(&hash),
                        )
                    } else {
                        crate::cad_io::layout(&file, &hash, &name)
                    }
                })
                .unwrap_or_else(|_| Err("布局读取异常。".into()));
                let _ = tx.send(res);
            })
            .map_err(|e| e.to_string())?;
        self.app.busy = Some("所选布局或页面".into());
        self.rx = Some(rx);
        Ok(())
    }
    pub(super) fn execute(&mut self, cmd: Cmd) -> Res<()> {
        use Cmd::*;
        let hwnd = self.hwnd;
        self.app.notice = None;
        self.app.drag = None;
        let current = self.app.current;
        match cmd {
            RecentMenu => return self.popup(menus::RECENT),
            Recent(i) => {
                let path = self.app.latest.get(i).ok_or("最近记录已失效。")?.clone();
                self.enqueue(vec![path]);
                return Ok(());
            }
            ClearRecent => {
                self.app.latest.clear();
                menus::Preferences::save(&self.app)?;
                self.app.say("已清除本机最近记录。");
                return Ok(());
            }
            OpenPdf => {
                let paths = file_dialog(hwnd, false, "pdf", "")?;
                self.enqueue(paths);
                return Ok(());
            }
            Info => {
                unsafe {
                    MessageBoxW(hwnd,wide(concat!("图阅 CAD  ",env!("CARGO_PKG_VERSION"),"\n\n本地二维浏览、测量、提取和图纸对比。\nCAD 解析使用 acadrust 0.6.9。原图保持只读。\n二维导出会展开图块，代理显示不代表完整专业对象。\n\n标注与本地设置不自动上传，MCP 需由客户端单独启动。")).as_ptr(),wide("关于图阅 CAD").as_ptr(),MB_OK|MB_ICONINFORMATION);
                }
                return Ok(());
            }
            Compact => {
                self.app.preferences.compact = !self.app.preferences.compact;
                self.cache = None;
                return menus::Preferences::save(&self.app);
            }
            ResetProfile => {
                if confirm(
                    hwnd,
                    "恢复默认设置",
                    "重置快捷键、配色和工具栏样式？图纸、标注与最近记录将保留。",
                ) {
                    self.app.preferences = Default::default();
                    self.app.paper = false;
                    self.app.original = false;
                    self.cache = None;
                    menus::Preferences::save(&self.app)?;
                }
                return Ok(());
            }
            CompareMenu => return self.popup(menus::COMPARE),
            VersionMenu => return self.popup(menus::VERSIONS),
            T3Menu => return self.popup(menus::T3),
            T3Audit | T3Export | T3Tangent | T3Reader | T3Zwcad | T3Check | T3Sibling | T3Open
            | T3Stop | T3Batch => return self.t3_action(cmd),
            _ => {}
        }
        if self.app.doc().is_none() {
            return Err("请先打开图纸。".into());
        }
        if matches!(
            cmd,
            Stats
                | StatsColor
                | Fonts
                | StatsGroup
                | Segments
                | Views
                | ManageGroups
                | Report
                | Layouts
                | References
                | ProjectList
                | PictureList
                | Audit
                | Similar
                | SameSize
                | Pattern
                | MirrorPattern
                | Text
                | Table
                | Compare(_)
                | DiffReport
                | Frames
                | ShowFrames
                | MeasureCircle
                | MeasureAll
                | MeasureLayer
                | MeasureGuides
                | FindInRegion
                | FindNotes
        ) {
            self.app.sidebar = true;
        }
        let view = self.app.layout().view;
        let size = view.size();
        match cmd {
            Compare(i) => {
                if i == current {
                    return Err("请选择另外一张图作为参照。".into());
                }
                let diff = crate::compare::compare(
                    self.app.doc().unwrap(),
                    self.app.pages.get(i).ok_or("参照图已关闭。")?,
                )?;
                let d = self.app.active().unwrap();
                d.studio.report = diff.report.clone();
                d.studio.compare = Some(diff);
                d.studio.matches.clear();
                d.pane(Pane::Report);
                d.revision += 1;
            }
            LocateRow(i) => {
                if let Some(a) = self.app.active().unwrap().row_action(i, size)? {
                    self.invoke(a)?;
                }
            }
            Photo => {
                if let Some(path) = file_dialog(hwnd, false, "jpg", "")?.pop() {
                    let image = crate::delivery::photo(&path)?;
                    let d = self.app.active().unwrap();
                    d.set_tool(Tool::Photo);
                    d.studio.photo = Some(image);
                    self.app.say("请在图纸上单击照片标记位置。")
                }
            }
            MergeMarks => {
                if let Some(file) = file_dialog(hwnd, false, "tycad", "")?.pop() {
                    let n = crate::delivery::merge(self.app.active().unwrap(), &file)?;
                    self.app.sidebar = true;
                    self.app
                        .say(format!("已合并 {n} 条新记录，重复内容已跳过。"))
                }
            }
            Bundle => {
                if let Some(path) = self.save_dialog("tyshare", "-分享.tyshare")? {
                    crate::delivery::bundle(self.app.doc().unwrap(), &path)?;
                    self.app.say("已生成包含原图、视点和标注的本地分享包。")
                }
            }
            CopyReport => {
                let r = &self.app.doc().unwrap().studio.report;
                if r.rows.is_empty() && r.sheets.is_empty() {
                    return Err("当前没有可复制的结果。".into());
                }
                copy_text(hwnd, &r.tsv())?;
                self.app.say("已复制为表格，可粘贴到电子表格中。")
            }
            DiffReport => {
                let d = self.app.active().unwrap();
                d.studio.report = d
                    .studio
                    .compare
                    .as_ref()
                    .ok_or("请先执行图纸对比。")?
                    .report
                    .clone();
                d.pane(Pane::Report);
            }
            ExportDiff => {
                let r = self
                    .app
                    .doc()
                    .unwrap()
                    .studio
                    .compare
                    .as_ref()
                    .ok_or("请先执行图纸对比。")?
                    .report
                    .clone();
                if let Some(path) = self.save_dialog("xlsx", "-图纸对比.xlsx")? {
                    crate::delivery::workbook(&r, &path)?;
                    self.app.say("已保存当前对比的汇总、图层和明细表。");
                }
            }
            ExportXlsx => {
                if let Some(path) = self.save_dialog("xlsx", "-分析结果.xlsx")? {
                    crate::delivery::workbook(&self.app.doc().unwrap().studio.report, &path)?;
                    self.app.say("已保存 Excel 工作簿。")
                }
            }
            MonoPrint => {
                let plain = !self.app.original;
                let d = self.app.active().unwrap();
                let c = crate::platform::print_canvas(d, view, true, plain)?;
                if print_view(hwnd, &c, &d.s.name)? {
                    self.app.say("已提交纯黑打印任务。")
                }
            }
            ExportFramesSeparate => {
                if let Some(path) = self.save_dialog("zip", "-图框PDF.zip")? {
                    let n = crate::pdf_io::frame_archive(self.app.active().unwrap(), &path)?;
                    self.app
                        .say(format!("已按图框导出 {n} 份 PDF 与范围清单。"))
                }
            }
            ExportPdf | ExportAllPdf | ExportFramesPdf => {
                if let Some(path) = self.save_dialog("pdf", "-图阅.pdf")? {
                    let n = crate::pdf_io::export(&mut self.app.pages, current, cmd, size, &path)?;
                    self.app.say(format!("已导出 {n} 页 PDF。"))
                }
            }
            ExportDwg | ExportDxf | ExportFlat => {
                let dwg = cmd != ExportDxf;
                let d = self.app.doc().unwrap();
                let note=format!("{}。图块将展开，填充转轮廓。只输出模型或当前布局中的二维图元，不包含图阅标注。{} 个代理实例的缓存不完整。\\n\\n是否另存为新图纸？",
           if d.studio.region.is_some(){"裁剪选区内的可见几何，文字按插入点筛选"}else{"导出当前所有可见图元"},d.s.missing).replace("\\n","\n");
                if !confirm(hwnd, "另存二维图纸", &note) {
                    return Ok(());
                }
                if let Some(path) = self.save_dialog(
                    if dwg { "dwg" } else { "dxf" },
                    if cmd == ExportFlat {
                        "-展开显示.dwg"
                    } else if dwg {
                        "-二维副本.dwg"
                    } else {
                        "-二维副本.dxf"
                    },
                )? {
                    let msg = crate::cad_io::export(self.app.active().unwrap(), &path, dwg)?;
                    self.app.say(msg)
                }
            }
            Version(year) => {
                let d = self.app.doc().unwrap();
                if d.studio.editor.changed() || d.s.space.is_some() {
                    return Err("整图转版需打开未修改的原始 DWG 或 DXF。".into());
                }
                if !confirm(
                    hwnd,
                    "另存原图版本",
                    "从磁盘原图重新编码。第三方专业对象、字体和版本特有数据可能发生变化。是否另存副本？",
                ) {
                    return Ok(());
                }
                if let Some(dst) = self.save_dialog("dwg", &format!("-{year}.dwg"))? {
                    let file = d.s.src.clone();
                    let sha = d.s.hash.clone();
                    let (msg, report) = thread::Builder::new()
                        .name("drawing-encode".into())
                        .stack_size(32 * 1024 * 1024)
                        .spawn(move || crate::cad_io::convert(&file, &sha, &dst, year))
                        .map_err(|e| e.to_string())?
                        .join()
                        .map_err(|_| "转版读取或写入异常，请保留原图。")??;
                    self.app.active().unwrap().report(report);
                    self.app.say(msg)
                }
            }
            PdfBatch => {
                let d = self.app.doc().unwrap();
                if !d.s.space.as_ref().is_some_and(|k| k.starts_with("pdf:"))
                    || d.studio.editor.changed()
                {
                    return Err("请先打开未经编辑的 PDF 页。".into());
                }
                let src = d.s.src.clone();
                let hash = d.s.source_hash.clone().ok_or("缺少 PDF 原始指纹。")?;
                if !confirm(
                    hwnd,
                    "多页 PDF 转 DXF",
                    "将从原 PDF 每页提取矢量图形。按纸面坐标输出，图中照片与扫描底图不转成图元。图层、选区和校准不会应用到其他页面。是否继续？",
                ) {
                    return Ok(());
                }
                if let Some(dst) = self.save_dialog("zip", "-逐页DXF.zip")? {
                    let msg = thread::Builder::new()
                        .stack_size(32 * 1024 * 1024)
                        .spawn(move || crate::pdf_io::batch_dxf(&src, &hash, &dst))
                        .map_err(|e| e.to_string())?
                        .join()
                        .map_err(|_| "转换异常，未完成输出。")??;
                    self.app.say(msg);
                }
            }
            ExportFrames | ExportFramesDwg => {
                if let Some(path) = self.save_dialog("zip", "-分图.zip")? {
                    crate::cad_io::split(self.app.doc().unwrap(), &path, cmd == ExportFramesDwg)?;
                    self.app.say("已导出按图框裁剪的图形和分图索引。")
                }
            }
            Audit => self.app.active().unwrap().audit_report()?,
            CleanGeometry => {
                let ids = self.app.doc().unwrap().audit_candidates();
                if ids.is_empty() {
                    return Err("当前可见范围内没有清理候选。".into());
                }
                if confirm(
                    hwnd,
                    "清理二维图形",
                    &format!(
                        "将隐藏 {} 个几何重合或零长的独立图元，保留原图。仅比较当前可见层、颜色、线宽和几何。可使用图元撤销恢复。\n\n确认清理？",
                        ids.len()
                    ),
                ) {
                    let n = self.app.active().unwrap().clean_geometry(ids)?;
                    self.app.say(format!("已从二维副本清理 {n} 个图元。"))
                }
            }
            PictureList => self.app.active().unwrap().picture_list(),
            BindImage(i) => {
                if let Some(path) = file_dialog(hwnd, false, "jpg", "")?.pop() {
                    self.app.active().unwrap().bind_picture(i, &path)?;
                    self.app
                        .say("已在当前工作副本中定位图片。可打印或导出 PDF。")
                }
            }
            ReadLayout(i) => self.open_space(i, false)?,
            ProjectRevision(i) => self.open_space(i, true)?,
            ProjectList => self.app.active().unwrap().project_report()?,
            ProjectCreate => {
                let eligible = self
                    .app
                    .pages
                    .iter()
                    .filter(|d| crate::project::eligible(d))
                    .collect::<Vec<_>>();
                let n = eligible.len();
                if n == 0 {
                    return Err("请先打开 DWG/DXF 原图，或导出并重新打开二维工作副本。".into());
                }
                let names = eligible
                    .iter()
                    .take(8)
                    .map(|d| d.s.name.as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                let skipped = self.app.pages.len() - n;
                if !confirm(
                    hwnd,
                    "生成离线项目",
                    &format!(
                        "将本机打开的 {n} 个原图或项目页签及当前标注、照片、视点写入同一个文件，跳过 {skipped} 个不适用页签。相同图纸与标注自动去重。\n\n{names}\n\n要继续另存吗？"
                    ),
                ) {
                    return Ok(());
                }
                if let Some(path) = self.save_dialog("typroj", "-项目.typroj")? {
                    let total = crate::project::create(&self.app.pages, &path)?;
                    self.app
                        .say(format!("已保存 {total} 条图纸修订。通过打开项目查看清单。"))
                }
            }
            ProjectAppend => {
                let d = self.app.doc().unwrap();
                if !crate::project::eligible(d) {
                    return Err("请选择未改动的 DWG/DXF 模型页或项目中的模型页。".into());
                }
                let base = if d.s.project.is_some() {
                    d.s.src.clone()
                } else {
                    let Some(file) = file_dialog(hwnd, false, "typroj", "")?.pop() else {
                        return Ok(());
                    };
                    file
                };
                if let Some(path) = self.save_dialog("typroj", "-新修订.typroj")? {
                    let total = crate::project::append(d, &base, &path)?;
                    self.app
                        .say(format!("新项目含 {total} 条修订，原项目已保留。"))
                }
            }
            DetachRef(i) => {
                if confirm(
                    hwnd,
                    "卸载外部参照",
                    "从二维工作副本移除该参照及对它的修改？可以用图元撤销恢复。",
                ) {
                    self.app.active().unwrap().detach(i)?;
                    self.app.say("已卸载参照，可重新指定本地文件。")
                }
            }
            LoadRef(_) | ImportRef => {
                if let Some(file) = file_dialog(hwnd, false, "xref", "")?.pop() {
                    if !crate::mcp::is_drawing(&file) {
                        return Err("参照文件需为 DWG 或 DXF。".into());
                    }
                    let reference = thread::Builder::new()
                        .stack_size(24 * 1024 * 1024)
                        .spawn(move || reader::open_pinned(&file, None))
                        .map_err(|e| e.to_string())?
                        .join()
                        .map_err(|_| "外参解析意外结束。")??;
                    let n = self.app.active().unwrap().attach(
                        &reference,
                        if let LoadRef(i) = cmd { Some(i) } else { None },
                    )?;
                    self.app.say(format!("已附着 {n} 个二维图元，原图未改动。"))
                }
            }
            CopyNote | CopyGroup | CopyRegion => {
                let d = self.app.doc().unwrap();
                let marks = match cmd {
                    CopyNote => vec![d.journal.doc.marks[d.mark_index()?].clone()],
                    CopyGroup => d
                        .journal
                        .doc
                        .marks
                        .iter()
                        .filter(|m| m.group == d.studio.group)
                        .cloned()
                        .collect(),
                    _ => {
                        let area = d
                            .studio
                            .region
                            .as_ref()
                            .ok_or("请先框选标注，以首点为准。")?;
                        d.journal
                            .doc
                            .marks
                            .iter()
                            .filter(|m| area.contains(m.nodes[0].pt))
                            .cloned()
                            .collect()
                    }
                };
                let n = marks.len();
                if n == 0 {
                    return Err("范围内没有标注。".into());
                }
                self.app.clip_marks = Some((marks, d.scale().mm));
                self.app
                    .say(format!("已复制 {n} 条标注，可切换图纸后粘贴。"))
            }
            PasteNote => {
                let (mut marks, src) = self.app.clip_marks.clone().ok_or("请先复制标注。")?;
                let d = self.app.active().unwrap();
                if d.journal.doc.marks.len() + marks.len() > 5000 {
                    return Err("粘贴后将超过 5000 条标注。".into());
                }
                let k = ratio(d.scale().mm, src)?;
                let base = marks.first().ok_or("标注剪贴板为空。")?.nodes[0].pt;
                for m in &mut marks {
                    for node in m.nodes.iter_mut().chain(m.holes.iter_mut().flatten()) {
                        node.pt = (node.pt - base) * k;
                    }
                    m.result_at = m.result_at.map(|pt| (pt - base) * k);
                    m.source.clear();
                }
                d.studio.movable = marks;
                d.start_pick(cmd);
                self.app
                    .say("点选第一条标注的首点位置，其余标注保持相对位置。")
            }
            CopyGeometry => {
                let d = self.app.doc().unwrap();
                let clip = d.collect_clip()?;
                let n = clip.len();
                self.app.clip_geometry = Some((clip, d.scale().mm));
                self.app
                    .say(format!("已复制 {n} 个二维图元，可切换图纸后粘贴。"))
            }
            PasteGeometry => {
                let (mut shapes, src) =
                    self.app.clip_geometry.clone().ok_or("请先跨图复制图元。")?;
                let d = self.app.active().unwrap();
                let k = ratio(d.scale().mm, src)?;
                let tr = Transform::new(Pt::default(), Pt::default(), k, 0., false);
                for entry in &mut shapes {
                    tr.shape(&mut entry.shape)?
                }
                d.studio.shapes = shapes;
                d.start_pick(cmd);
            }
            _ => self.page_command(cmd, size)?,
        }
        Ok(())
    }
    fn page_command(&mut self, c: Cmd, size: Pt) -> Res<()> {
        use Cmd::*;
        let d = self.app.active().ok_or("请先打开图纸。")?;
        let mut prompt = None;
        let mut notice = None;
        match c {
            Gray => {
                d.studio.gray = !d.studio.gray;
                d.revision += 1;
            }
            Lineweights => {
                d.studio.widths = !d.studio.widths;
                d.revision += 1;
            }
            Regenerate => {
                d.s.reindex();
                d.revision += 1;
                notice = Some("已重建空间索引并刷新视图。".to_string())
            }
            Fonts => d.font_report(),
            ProxyAll | ProxyProblems => d.proxy_audit(c == ProxyProblems),
            RotateBy | FontOverride | SaveView | FindInRegion | FindNotes | Group | ChangeGroup
            | NoteColor | NoteSize | GroupStyle | GroupSize | GroupMove | RecordFactor
            | GroupFactor | EditNote | EditText | ReplaceText | NumberText | Scale | Rotate
            | Side | Offset | Shortcuts => {
                let default = match c {
                    FontOverride => d.studio.font.clone(),
                    SaveView => format!("视点 {}", d.journal.doc.views.len() + 1),
                    Group | GroupMove => d.studio.group.clone(),
                    NumberText => {
                        if d.studio.region.is_none() {
                            return Err("请先框选需要编号的文字范围。".into());
                        }
                        "A-|001|".into()
                    }
                    NoteSize | GroupSize => num(d.studio.note_size),
                    GroupFactor => "1".into(),
                    RecordFactor => num(d.journal.doc.marks[d.mark_index()?].factor),
                    NoteColor => format!(
                        "{:06X}",
                        d.journal.doc.marks[d.mark_index()?].color & 0xffffff
                    ),
                    GroupStyle => format!("{:06X}", d.color & 0xffffff),
                    EditNote => d.journal.doc.marks[d.mark_index()?].text.clone(),
                    ChangeGroup => d.journal.doc.marks[d.mark_index()?].group.clone(),
                    EditText => d
                        .sel
                        .and_then(|i| d.s.items[i].label.as_ref())
                        .ok_or("请先选中一段原图文字。")?
                        .value
                        .clone(),
                    Side | Offset => {
                        let idx = d.mark_index()?;
                        if c == Offset && d.journal.doc.marks[idx].tool != Tool::Area {
                            return Err("请先在测量列表选择面积记录。".into());
                        }
                        if d.scale().mm.is_none() {
                            return Err("需要已知毫米比例，请先校准。".into());
                        }
                        String::new()
                    }
                    RotateBy | Rotate => "90".into(),
                    Scale => "1".into(),
                    _ => String::new(),
                };
                prompt = Some(Page::entry(c, default));
            }
            Views => d.views_report(),
            View(i) => {
                let cam = d.journal.doc.views.get(i).ok_or("找不到该视点。")?.1;
                d.remember();
                d.cam = cam;
            }
            DeleteView(i) => {
                d.journal.update(|doc| {
                    if i >= doc.views.len() {
                        return Err("视点不存在。".into());
                    }
                    doc.views.remove(i);
                    Ok(())
                })?;
                d.views_report();
            }
            Region | Polygon | AngleLines | Pin | PickOrigin | NewLeader | DrawLine | DrawPoly
            | DrawRect | DrawCircle | DrawArc | DrawText => d.start_pick(c),
            ClearRegion => {
                d.studio.region = None;
                d.studio.matches.clear();
                d.sel = None;
                d.studio.origin = None;
                d.studio.compare = None;
                d.revision += 1;
                d.set_tool(Tool::Select);
                notice = Some("已清除选区、基点和结果高亮。".to_owned())
            }
            Text => d.extract_text()?,
            Table => {
                let reg = d
                    .studio
                    .region
                    .as_ref()
                    .ok_or("请先在“选区”中完整框住一张表格。")?;
                let report = crate::analyze::extract_table(&d.s, reg)?;
                d.report(report)
            }
            Similar | SameSize => d.find_similar(c == SameSize)?,
            Pattern | MirrorPattern => d.pattern_report(c == MirrorPattern)?,
            MeasureAll => {
                d.batch_lengths()?;
            }
            MeasureLayer => {
                let idx = d.sel.ok_or("请先单击要测量图层上的一个图元。")?;
                let layer = d.s.items[idx].meta.layer;
                let list = d
                    .scope()
                    .into_iter()
                    .filter(|&i| d.s.items[i].meta.layer == layer)
                    .collect::<Vec<_>>();
                if list.is_empty() {
                    return Err("该图层在当前范围内没有图元。".into());
                }
                d.studio.matches = list;
                d.batch_lengths()?;
            }
            MeasureGuides => d.measure_guides()?,
            MeasureCircle => d.circle_report()?,
            Segments => d.segment_report()?,
            Stats | StatsColor | StatsGroup => d.stats_report(c),
            Frames => d.detect_frames()?,
            ShowFrames => d.frame_report(),
            AddFrame => {
                let b = d.studio.region.as_ref().ok_or("请先指定矩形范围。")?.bounds;
                if d.studio.frames.len() >= 200 {
                    return Err("图框最多 200 个。".into());
                }
                if !d.studio.frames.contains(&b) {
                    d.studio.frames.push(b)
                }
                d.frame_report()
            }
            UseFrame(i) => {
                let b = *d.studio.frames.get(i).ok_or("图框已失效。")?;
                d.studio.region = Some(crate::studio::Region::rect(b));
                d.focus(b, size)
            }
            RemoveFrame => {
                let b = d
                    .studio
                    .region
                    .as_ref()
                    .ok_or("请在图框列表中选定要移除的一项。")?
                    .bounds;
                d.studio.frames.retain(|r| *r != b);
                d.studio.frame_sources.retain(|r| r.0 != b);
                d.studio.region = None;
                d.frame_report()
            }
            ClearFrames => {
                d.studio.frames.clear();
                d.studio.frame_sources.clear();
                d.frame_report()
            }
            ManageGroups => d.groups_report(),
            SetGroup(i) | HideGroup(i) => {
                let name = d.categories().get(i).cloned().ok_or("分类不存在。")?;
                if let SetGroup(_) = c {
                    d.studio.group = name;
                } else {
                    let label = if name.is_empty() {
                        "未分类".to_string()
                    } else {
                        name
                    };
                    if !d.studio.hidden.remove(&label) {
                        d.studio.hidden.insert(label);
                    }
                }
                d.groups_report()
            }
            ToggleAllNotes => d.studio.hide_notes = !d.studio.hide_notes,
            MoveNote | DuplicateNote | LabelPoint => {
                d.mark_index()?;
                d.start_pick(c)
            }
            ClearPin => {
                d.studio.registration.clear();
                d.studio.compare = None;
                d.revision += 1;
            }
            DiffMode => {
                let diff = d.studio.compare.as_mut().ok_or("请先执行图纸对比。")?;
                diff.mode = (diff.mode + 1) % 4;
                d.revision += 1;
            }
            StopDiff => {
                d.studio.compare = None;
                d.revision += 1;
                d.pane(Pane::Layers)
            }
            ToggleAreaUnit => {
                d.journal.toggle_units(true)?;
                notice = Some(format!(
                    "净面积显示与导出单位已切换为 {}。",
                    d.scale().area_unit()
                ));
            }
            FreezePanel => d.freeze_panel(),
            ThawAll => {
                d.solo = None;
                for l in &mut d.s.layers {
                    l.frozen = false;
                }
                d.layer_change();
                d.freeze_panel();
            }
            ToggleFreeze(k) => {
                let offset = d.offset;
                let layer = d.s.layers.get_mut(k).ok_or("该图层已失效。")?;
                layer.frozen = !layer.frozen;
                d.solo = None;
                d.layer_change();
                d.freeze_panel();
                d.offset = offset;
            }
            LayerStates => d.layer_states(),
            ToggleLock(k) => {
                if k >= d.s.layers.len() {
                    return Err("该图层已失效。".into());
                }
                let offset = d.offset;
                if !d.studio.locked.remove(&k) {
                    d.studio.locked.insert(k);
                }
                d.layer_states();
                d.offset = offset;
            }
            RestoreLocks => {
                d.studio.locked =
                    d.s.layers
                        .iter()
                        .enumerate()
                        .filter_map(|(i, l)| l.source_locked.then_some(i))
                        .collect();
                d.layer_states();
                notice = Some(format!("已恢复原图的 {} 个编辑锁。", d.studio.locked.len()));
            }
            LockLayer => {
                let i = d.sel.ok_or("请先选择要锁定图层上的图元。")?;
                let k = d.s.items[i].meta.layer;
                let state = if d.studio.locked.remove(&k) {
                    "已解锁"
                } else {
                    d.studio.locked.insert(k);
                    "已锁定"
                };
                notice = Some(format!("{state}  {}", d.s.layers[k].name));
            }
            UnlockLayers => {
                d.studio.locked.clear();
                notice = Some("已解除所有图层编辑锁。".into())
            }
            Move | Copy | Mirror | Break => {
                if c == Break && d.sel.is_none() {
                    return Err("请单击一条直线或圆弧。".into());
                }
                d.selection()?;
                d.start_pick(c);
            }
            Delete | Explode => {
                let n = d.selection()?.len();
                if c != Delete
                    || confirm(
                        self.hwnd,
                        "从工作副本移除",
                        &format!("在内存副本中删除选中的 {n} 个图元？原图不会更改。"),
                    )
                {
                    d.simple_edit(c)?;
                }
            }
            UndoEdit | RedoEdit => d.edit_history(c == RedoEdit)?,
            Layouts => d.layouts_report(),
            References => d.references_report(),
            Report => d.pane(Pane::Report),
            _ => return Err("命令不适用于当前图纸。".into()),
        }
        if let Some(msg) = notice {
            self.app.say(msg)
        }
        if let Some(pr) = prompt {
            self.app.begin_prompt(pr)
        }
        Ok(())
    }
}
