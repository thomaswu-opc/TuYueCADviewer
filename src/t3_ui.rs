//! One background operation per window, with reports routed back to the
//! source tab by canonical name and fingerprint. A watch reads only the exact
//! file selected by the operator or the preannounced _t3.dwg sibling.
use super::*;
use crate::{
    studio::{Cmd, Jump, Report, Sheet},
    t3, t3_check,
    t3_host::{self, Host},
};
use std::{
    path::Path,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
type Key = (PathBuf, String);
struct Watch {
    source: Key,
    path: PathBuf,
    expires: Instant,
    next: Instant,
    sample: Option<(u64, SystemTime)>,
    stable: usize,
}
impl Watch {
    fn new(source: Key, path: PathBuf) -> Self {
        Self {
            source,
            path,
            expires: Instant::now() + Duration::from_secs(1800),
            next: Instant::now(),
            sample: None,
            stable: 0,
        }
    }
    fn ready(&mut self) -> bool {
        if Instant::now() < self.next {
            return false;
        }
        self.next = Instant::now() + Duration::from_secs(2);
        let key = std::fs::symlink_metadata(&self.path)
            .ok()
            .filter(|m| m.file_type().is_file() && (16..=t3::MAX_INPUT).contains(&m.len()))
            .and_then(|v| Some((v.len(), v.modified().ok()?)));
        if key.is_none() || self.sample != key {
            self.sample = key;
            self.stable = 0;
            return false;
        }
        self.stable += 1;
        self.stable >= 2
    }
}
#[derive(Default)]
struct Completed {
    hint: String,
    report: Option<Report>,
    watch: Option<Watch>,
    candidate: Option<Key>,
    scene: Option<Scene>,
}
struct Job {
    rx: Receiver<Res<Completed>>,
    key: Option<Key>,
    writing: bool,
}
#[derive(Default)]
pub(super) struct State {
    job: Option<Job>,
    watch: Option<Watch>,
}
impl State {
    pub(super) fn writing(&self) -> bool {
        self.job.as_ref().is_some_and(|j| j.writing)
    }
}
fn ask(hwnd: HWND, title: &str, text: &str) -> bool {
    unsafe {
        MessageBoxW(
            hwnd,
            wide(text).as_ptr(),
            wide(title).as_ptr(),
            MB_YESNO | MB_DEFBUTTON2 | MB_ICONQUESTION,
        ) == IDYES
    }
}
fn choice(r: &mut Report, title: &str, details: &str, cmd: Cmd) {
    r.row(title, details, Jump::Command(cmd));
    r.color(0x16766a);
}
fn sibling(source: &Path) -> Option<PathBuf> {
    let mut stem = source.file_stem()?.to_os_string();
    stem.push("_t3.dwg");
    let p = source.with_file_name(stem);
    let m = std::fs::symlink_metadata(&p).ok()?;
    if !m.file_type().is_file() || !(16..=t3::MAX_INPUT).contains(&m.len()) {
        return None;
    }
    Some(p)
}
fn routes(a: &t3::Audit, source: &Path) -> Report {
    let mut r = a.report();
    let mut buttons = crate::studio::Report::default();
    if let Some(p) = sibling(source) {
        choice(
            &mut buttons,
            "核对同目录已导出的 T3",
            &p.file_name().unwrap_or_default().to_string_lossy(),
            Cmd::T3Sibling,
        );
    }
    if a.state() == "cache_eligible" {
        choice(
            &mut buttons,
            "离线转普通 DWG",
            "基于完整缓存生成兼容副本，保留原图",
            Cmd::T3Export,
        )
    }
    if !a.objects.is_empty() || !a.blockers.is_empty() {
        if t3_host::reader_path().is_some() {
            choice(
                &mut buttons,
                "交给 CAD 快速看图",
                "按已有软件授权转 T3，回到图阅核对",
                Cmd::T3Reader,
            )
        }
        choice(
            &mut buttons,
            "天正原生导出",
            "向已加载天正的 AutoCAD 请求 TSAVEAS",
            Cmd::T3Tangent,
        );
    }
    choice(
        &mut buttons,
        "核对已有 T3",
        "选取对应的导出文件，保留原图和核对报告",
        Cmd::T3Check,
    );
    let index = r.rows.len().min(1);
    r.rows.splice(index..index, buttons.rows);
    r
}
fn checked(key: Key, path: PathBuf) -> Res<Completed> {
    let comp = t3_check::compare(&key.0, &key.1, &path)?;
    let mut r = comp.report();
    let candidate = if comp.errors.is_empty() {
        let mut buttons = crate::studio::Report::default();
        choice(
            &mut buttons,
            "打开候选图纸",
            "在新页签打开核对版本，可使用两图对比继续检查",
            Cmd::T3Open,
        );
        r.rows.splice(1..1, buttons.rows);
        Some((path.clone(), comp.result.hash.clone()))
    } else {
        None
    };
    let hint = format!(
        "{}  ·  {}",
        path.file_name().unwrap_or_default().to_string_lossy(),
        r.subtitle
    );
    Ok(Completed {
        hint,
        report: Some(r),
        candidate,
        ..Default::default()
    })
}
fn staged_name(path: &Path, token: &str) -> Res<PathBuf> {
    let stem = path
        .file_stem()
        .and_then(|v| v.to_str())
        .ok_or("无效的交接副本名称。")?;
    if !path
        .extension()
        .is_some_and(|v| v.eq_ignore_ascii_case("dwg"))
    {
        return Err("请选择 DWG 文件。".into());
    }
    let name = if stem.ends_with(token) {
        stem.to_string()
    } else {
        format!("{stem}-{token}")
    };
    Ok(path.with_file_name(format!("{name}.dwg")))
}
impl Window {
    fn t3_run(
        &mut self,
        key: Option<Key>,
        writing: bool,
        title: &str,
        work: impl FnOnce() -> Res<Completed> + Send + 'static,
    ) -> Res<()> {
        if self.t3.job.is_some() {
            return Err("请等待当前 T3 任务结束。".into());
        }
        let (tx, rx) = mpsc::channel();
        thread::Builder::new()
            .name("t3-worker".into())
            .stack_size(48 * 1024 * 1024)
            .spawn(move || {
                let reply = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work))
                    .unwrap_or_else(|_| {
                        Err("T3 操作遇到异常，请保留原图并查看外部导出选项。".into())
                    });
                let _ = tx.send(reply);
            })
            .map_err(|e| e.to_string())?;
        self.t3.job = Some(Job { rx, key, writing });
        self.app.say(title);
        Ok(())
    }
    pub(super) fn t3_tick(&mut self) -> bool {
        let mut repaint = false;
        if let Some(job) = &self.t3.job {
            let result = match job.rx.try_recv() {
                Ok(v) => v,
                Err(TryRecvError::Empty) => return false,
                Err(_) => Err("T3 任务未返回结果。".into()),
            };
            let key = self.t3.job.take().unwrap().key;
            match result {
                Err(e) => {
                    self.app.say(&e);
                    show_error(self.hwnd, &e)
                }
                Ok(done) => {
                    if let Some(scene) = done.scene {
                        self.cache = None;
                        self.app.add_page(scene);
                        let _ = crate::menus::Preferences::save(&self.app);
                    }
                    if let Some(report) = done.report {
                        if let Some(index) = key.as_ref().and_then(|(p, h)| {
                            self.app
                                .pages
                                .iter()
                                .position(|d| d.s.src == *p && d.s.hash == *h)
                        }) {
                            let d = &mut self.app.pages[index];
                            d.studio.t3_candidate = done.candidate;
                            d.report(report);
                            if self.app.current == index {
                                self.app.sidebar = true;
                                self.cache = None
                            }
                        } else if key.is_none() {
                            unsafe {
                                MessageBoxW(
                                    self.hwnd,
                                    wide(&done.hint).as_ptr(),
                                    wide("天正 T3 处理结果").as_ptr(),
                                    MB_OK | MB_ICONINFORMATION,
                                );
                            }
                        }
                    }
                    if let Some(w) = done.watch {
                        self.t3.watch = Some(w)
                    }
                    self.app.say(done.hint);
                }
            }
            repaint = true;
        }
        if let Some(w) = self.t3.watch.as_mut() {
            if Instant::now() > w.expires
                || !self
                    .app
                    .pages
                    .iter()
                    .any(|d| d.s.src == w.source.0 && d.s.hash == w.source.1)
            {
                self.t3.watch = None;
                self.app
                    .say("已停止等待 T3。仍可用“核对已有 T3 与原图”选择结果。");
                return true;
            }
            if w.ready() {
                let w = self.t3.watch.take().unwrap();
                if let Err(e) = self.t3_run(
                    Some(w.source.clone()),
                    false,
                    "已找到外部 T3，正在核对图纸…",
                    move || checked(w.source, w.path),
                ) {
                    self.app.say(e)
                }
                return true;
            }
        }
        repaint
    }
    pub(super) fn t3_action(&mut self, cmd: Cmd) -> Res<()> {
        use Cmd::*;
        if cmd == T3Stop {
            if self.t3.watch.take().is_some() {
                self.app.say("已停止等待，不删除文件，不关闭外部软件。")
            } else {
                self.app.say("目前没有等待中的 T3 输出。")
            }
            return Ok(());
        }
        if self.t3.job.is_some() {
            return Err("T3 正在处理，请等当前任务结束。".into());
        }
        let hwnd = self.hwnd;
        if cmd == T3Batch {
            let files = file_dialog(hwnd, false, "t3batch", "")?;
            if files.is_empty() {
                return Ok(());
            }
            if files.len() > 64 {
                return Err("每批最多 64 张图。".into());
            }
            if !ask(
                hwnd,
                "批量离线转换",
                &format!(
                    "读取 {} 份磁盘原图，按天正显示缓存生成普通 DWG。没有完整缓存的图纸只列入报告。不会读取外参或调用其他软件。\n\n继续另存新的 ZIP？",
                    files.len()
                ),
            ) {
                return Ok(());
            }
            let Some(dst) = file_dialog(hwnd, true, "zip", "图阅-T3离线转换.zip")?.pop()
            else {
                return Ok(());
            };
            if dst.exists() {
                return Err("请选择新的 ZIP，不覆盖已有结果。".into());
            }
            let active = self.app.doc().map(|d| (d.s.src.clone(), d.s.hash.clone()));
            return self.t3_run(
                active,
                true,
                "正在逐图检查并转换天正对象…",
                move || {
                    let (hint, report) = t3::batch(files, &dst)?;
                    Ok(Completed {
                        hint,
                        report: Some(report),
                        ..Default::default()
                    })
                },
            );
        }
        let d = self.app.doc().ok_or("请先打开天正 DWG 原图。")?;
        if d.s.space.is_some()
            || d.s.project.is_some()
            || !d
                .s
                .src
                .extension()
                .is_some_and(|v| v.eq_ignore_ascii_case("dwg"))
        {
            return Err("请打开磁盘上的原始 DWG 模型页签。".into());
        }
        if d.studio.editor.changed() {
            return Err("T3 操作只使用磁盘原图。请先处理已编辑的二维工作副本。".into());
        }
        let key = (d.s.src.clone(), d.s.hash.clone());
        match cmd {
            T3Audit => self.t3_run(
                Some(key.clone()),
                false,
                "正在检查模型、布局和块定义中的天正对象…",
                move || {
                    let a = t3::audit(&key.0, &key.1)?;
                    let report = routes(&a, &key.0);
                    Ok(Completed {
                        hint: report.subtitle.clone(),
                        report: Some(report),
                        ..Default::default()
                    })
                },
            ),
            T3Export => {
                if !ask(
                    hwnd,
                    "T3 兼容副本 · 离线转换",
                    "将从磁盘原图读取全部图层、布局和块定义，把可完整解出的天正显示缓存换成普通图元。若有对象缺缓存或回读失败，则停止整张图的输出。\n\n此方式不执行天正原生导出，不恢复专业参数，不包含图阅标注。是否继续？",
                ) {
                    return Ok(());
                }
                let Some(dst) =
                    file_dialog(hwnd, true, "dwg", &default_name(&d.s.name, "_t3.dwg"))?.pop()
                else {
                    return Ok(());
                };
                if dst.exists() {
                    return Err("已存在同名文件，请选择新文件名。".into());
                }
                self.t3_run(
                    Some(key.clone()),
                    true,
                    "正在替换天正对象并回读完整 DWG…",
                    move || {
                        let result = t3::convert(&key.0, &key.1)?;
                        let Some(ref check) = result.checked else {
                            return Ok(Completed {
                                hint: format!("未写入 DWG · {}", result.audit.title()),
                                report: Some(routes(&result.audit, &key.0)),
                                ..Default::default()
                            });
                        };
                        let hash = reader::sha(&check.bytes)?;
                        let mut report = result.report();
                        let mut sheet = Sheet::new("兼容副本", &["项目", "内容"]);
                        for (label, text) in [
                            ("原图指纹", key.1.clone()),
                            ("输出文件", dst.display().to_string()),
                            ("输出指纹", hash.clone()),
                        ] {
                            sheet.push(vec![label.into(), text.into()]);
                        }
                        report.table(sheet);
                        let mut top = crate::studio::Report::default();
                        choice(
                            &mut top,
                            "打开已回读的兼容副本",
                            "新页签查看或与原图对比",
                            T3Open,
                        );
                        report.rows.splice(1..1, top.rows);
                        t3::fresh(&dst, &check.bytes, "dwg")?;
                        Ok(Completed {
                            hint: format!("已另存兼容副本 · {}", report.subtitle),
                            candidate: Some((dst, hash)),
                            report: Some(report),
                            ..Default::default()
                        })
                    },
                )
            }
            T3Check | T3Sibling => {
                let path = if cmd == T3Sibling {
                    sibling(&key.0).ok_or(
                        "未找到可用的同目录同名 _t3.dwg 文件。可用“核对已有 T3 与原图”手动选择。",
                    )?
                } else {
                    let Some(p) = file_dialog(hwnd, false, "t3result", "")?.pop() else {
                        return Ok(());
                    };
                    p
                };
                if self.t3.watch.as_ref().is_some_and(|w| w.source == key) {
                    self.t3.watch = None
                }
                self.t3_run(
                    Some(key.clone()),
                    false,
                    "正在对照原图和候选 DWG…",
                    move || checked(key, path),
                )
            }
            T3Open => {
                let (file, hash) = d
                    .studio
                    .t3_candidate
                    .clone()
                    .ok_or("请先核对 T3 候选并排除阻断问题。")?;
                let path = file
                    .canonicalize()
                    .map_err(|e| format!("无法打开候选文件。{e}"))?;
                if let Some(i) = self
                    .app
                    .pages
                    .iter()
                    .position(|p| p.s.src == path && p.s.space.is_none())
                {
                    if self.app.pages[i].s.hash != hash || self.app.pages[i].studio.editor.changed()
                    {
                        return Err(
                            "已打开的同名文件有编辑或与核对版本不一致。请先处理该页签。".into()
                        );
                    }
                    return self.invoke(Action::Switch(i));
                }
                self.t3_run(
                    Some(key),
                    false,
                    "正在按指纹打开 T3 候选图纸…",
                    move || {
                        Ok(Completed {
                            hint: "已打开核对后的图纸。请按已知尺寸检查单位。".into(),
                            scene: Some(reader::open_pinned(&path, Some(&hash))?),
                            ..Default::default()
                        })
                    },
                )
            }
            T3Tangent | T3Reader | T3Zwcad => {
                let host = match cmd {
                    T3Reader => Host::Reader,
                    T3Zwcad => Host::Zwcad,
                    _ => Host::Tangent,
                };
                if self.t3.watch.is_some() {
                    return Err("已有一份 T3 正在等待。可先停止等待再交接另一份。".into());
                }
                let exe = if host == Host::Reader {
                    Some(t3_host::reader_path().ok_or("未在本机标准安装目录找到 CAD 快速看图。可在其他软件导出后手动选择候选 DWG。")?)
                } else {
                    None
                };
                let tag = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos();
                let token = format!("TY{:012X}", tag & 0xffffffffffff);
                let stem: String = std::path::Path::new(&d.s.name)
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .chars()
                    .take(64)
                    .collect();
                let Some(chosen) =
                    file_dialog(hwnd, true, "t3copy", &format!("{stem}-{token}.dwg"))?.pop()
                else {
                    return Ok(());
                };
                let copy = staged_name(&chosen, &token)?;
                let result = copy.with_file_name(default_name(
                    copy.file_name()
                        .and_then(|v| v.to_str())
                        .ok_or("副本名无效")?,
                    "_t3.dwg",
                ));
                if copy.exists() || result.exists() {
                    return Err("交接副本或默认结果已存在，请换一个名称。".into());
                }
                let tool = exe
                    .as_ref()
                    .map(|p| format!("\n程序  {}", p.display()))
                    .unwrap_or_default();
                let intro = format!(
                    "{}{}\n\n新建交接副本\n{}\n\n建议保存结果到\n{}\n\n图阅只将副本交给上述软件。外部软件的联网、账号和授权由其自身管理。图阅将等待该结果 30 分钟，其他名称可手动选择核对。交接副本留在所选目录。\n\n是否继续？",
                    host.guidance(),
                    tool,
                    copy.display(),
                    result.display()
                );
                if !ask(hwnd, host.title(), &intro) {
                    return Ok(());
                }
                self.t3_run(
                    Some(key.clone()),
                    false,
                    "正在向外部软件交接副本…",
                    move || {
                        let hint =
                            t3_host::handoff(host, &key.0, &key.1, &copy, &token, exe.as_deref())?;
                        let mut r = crate::studio::Report::new(
                            "T3 专业导出",
                            "等待外部保存 · 尚未完成转换",
                        );
                        r.row(&hint, host.guidance(), Jump::None);
                        choice(
                            &mut r,
                            "已另存其他名称，选择文件核对",
                            "核对天正实体、单位和原图定位图元",
                            T3Check,
                        );
                        choice(&mut r, "停止等待", "外部软件和已保存文件不受影响", T3Stop);
                        let mut sh = Sheet::new("导出交接", &["项目", "内容"]);
                        for (k, s) in [
                            ("交接副本", copy.display().to_string()),
                            ("默认候选", result.display().to_string()),
                            ("原图指纹", key.1.clone()),
                        ] {
                            sh.push(vec![k.into(), (&s).into()]);
                            r.row(k, s, Jump::None)
                        }
                        r.table(sh);
                        Ok(Completed {
                            hint,
                            watch: Some(Watch::new(key, result)),
                            report: Some(r),
                            ..Default::default()
                        })
                    },
                )
            }
            _ => Err("不支持的 T3 操作。".into()),
        }
    }
}
