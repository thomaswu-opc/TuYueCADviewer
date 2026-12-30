//! Win32 owns the event loop and native edit control. CAD state stays on the GUI thread.
//! Disk reads and DWG expansion take place on a worker, one drawing at a time.
#![allow(unsafe_op_in_unsafe_fn)]
use crate::{
    app::*,
    draw::*,
    geo::*,
    measure::*,
    page::*,
    platform::*,
    reader::{self, Res},
    scene::*,
    ui,
};
use std::{
    cell::RefCell,
    collections::VecDeque,
    mem::{size_of, zeroed},
    path::PathBuf,
    ptr::{null, null_mut},
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::{Dwm::*, Gdi::*},
    System::{Com::*, LibraryLoader::GetModuleHandleW},
    UI::{
        Controls::{EM_SETLIMITTEXT, EM_SETSEL},
        HiDpi::*,
        Input::{Ime::*, KeyboardAndMouse::*},
        Shell::*,
        WindowsAndMessaging::*,
    },
};
#[path = "commands.rs"]
mod commands;
#[path = "t3_ui.rs"]
mod t3_ui;
const WM_MOUSELEAVE: u32 = 0x02A3;
const W_EDIT: u32 = WM_APP + 91;
const W_REFRESH: u32 = WM_APP + 92;
struct Window {
    hwnd: HWND,
    edit: HWND,
    font: HFONT,
    dpi: f64,
    app: App,
    screen: Option<Canvas>,
    base: Option<Canvas>,
    cache: Option<CacheKey>,
    queue: VecDeque<PathBuf>,
    rx: Option<Receiver<Res<Scene>>>,
    t3: t3_ui::State,
    cursor_old: Pt,
    tip_drawn: bool,
    prior: Option<(WINDOWPLACEMENT, isize)>,
    title: String,
    paint_error: bool,
    normal_context: HIMC,
}
thread_local! {static WINDOW:RefCell<Option<Window>>=const{RefCell::new(None)};}
fn down(key: u16) -> bool {
    unsafe { GetKeyState(key as i32) < 0 }
}
fn mods() -> (bool, bool, bool) {
    (down(VK_MENU), down(VK_SHIFT), down(VK_CONTROL))
}
fn short(n: isize) -> i32 {
    n as i16 as i32
}
fn point(l: isize, scale: f64) -> Pt {
    p(short(l) as f64 / scale, short(l >> 16) as f64 / scale)
}
fn show_error(hwnd: HWND, msg: &str) {
    unsafe {
        MessageBoxW(
            hwnd,
            wide(msg).as_ptr(),
            wide("图阅 CAD").as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}
impl Window {
    unsafe fn new(hwnd: HWND, files: Vec<PathBuf>) -> Self {
        let dpi = GetDpiForWindow(hwnd).max(96) as f64 / 96.;
        let mut rc: RECT = zeroed();
        GetClientRect(hwnd, &mut rc);
        let mut w = Self {
            hwnd,
            edit: null_mut(),
            font: null_mut(),
            dpi,
            app: App::new(p(rc.right as f64 / dpi, rc.bottom as f64 / dpi)),
            screen: None,
            base: None,
            cache: None,
            queue: files.into(),
            rx: None,
            t3: Default::default(),
            cursor_old: p(-1., -1.),
            tip_drawn: false,
            prior: None,
            title: String::new(),
            paint_error: false,
            normal_context: ImmAssociateContext(hwnd, null_mut()),
        };
        DragAcceptFiles(hwnd, 1);
        w.app.preferences = crate::menus::Preferences::load();
        w.app.latest = w.app.preferences.recent.clone();
        w.app.paper = w.app.preferences.paper;
        w.app.original = w.app.preferences.original;
        SetTimer(hwnd, 1, 45, None);
        w.next_file();
        w
    }
    fn refresh(&mut self) {
        let caption = self.app.caption();
        unsafe {
            if self.title != caption {
                SetWindowTextW(self.hwnd, wide(&caption).as_ptr());
                self.title = caption;
            }
            InvalidateRect(self.hwnd, null(), 0);
        }
    }
    fn show_result(&mut self, r: Res<()>) {
        if let Err(err) = r {
            self.app.say(err)
        }
        self.refresh();
    }
    fn enqueue(&mut self, files: Vec<PathBuf>) {
        self.queue.extend(files.into_iter().take(64));
        self.next_file();
        self.refresh();
    }
    fn next_file(&mut self) {
        while self.rx.is_none() {
            let Some(path) = self.queue.pop_front() else {
                self.app.busy = None;
                break;
            };
            if path
                .extension()
                .is_some_and(|v| v.eq_ignore_ascii_case("tycad"))
            {
                if let Err(e) = self.load_notes(path) {
                    self.app.say(e)
                }
                continue;
            }
            let file = path.canonicalize().unwrap_or(path);
            if let Some(i) = self.app.pages.iter().position(|d| {
                d.s.src == file
                    && (d.s.space.is_none() || d.s.space.as_deref() == Some("pdf:0"))
                    && d.s.project.as_ref().is_none_or(|p| p.is_latest())
            }) {
                self.app.current = i;
                self.app.say("该图纸已打开。");
                continue;
            }
            let name = file
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string();
            let (tx, rx) = mpsc::channel();
            let result = thread::Builder::new()
                .name("cad-reader".into())
                .stack_size(24 * 1024 * 1024)
                .spawn(move || {
                    let res =
                        std::panic::catch_unwind(|| reader::open(&file)).unwrap_or_else(|_| {
                            Err("图纸解析异常，请核对文件或使用另一版图纸。".into())
                        });
                    let _ = tx.send(res);
                });
            if let Err(e) = result {
                self.app.say(e.to_string());
                continue;
            }
            self.app.busy = Some(name);
            self.rx = Some(rx);
        }
    }
    fn timer(&mut self) {
        let mut repaint = self.t3_tick();
        if let Some(rx) = &self.rx {
            let item = match rx.try_recv() {
                Ok(v) => Some(v),
                Err(TryRecvError::Disconnected) => Some(Err("读取任务未完成。".into())),
                Err(TryRecvError::Empty) => None,
            };
            if let Some(result) = item {
                self.rx = None;
                self.app.busy = None;
                match result {
                    Ok(scene) => {
                        self.cache = None;
                        self.app.add_page(scene);
                        let _ = crate::menus::Preferences::save(&self.app);
                    }
                    Err(err) => self.app.say(err),
                }
                self.next_file();
                repaint = true;
            }
        }
        if self
            .app
            .notice
            .as_ref()
            .is_some_and(|(_, at)| at.elapsed().as_secs_f32() > 5.2)
        {
            self.app.notice = None;
            repaint = true;
        }
        let now = self
            .app
            .last_hover
            .is_some_and(|(_, at)| at.elapsed().as_millis() > 500);
        if now != self.tip_drawn {
            self.tip_drawn = now;
            repaint = true;
        }
        if repaint {
            self.refresh()
        }
    }
    unsafe fn resize(&mut self) {
        let mut rc = RECT::default();
        GetClientRect(self.hwnd, &mut rc);
        if rc.right < 5 || rc.bottom < 5 {
            return;
        }
        self.dpi = GetDpiForWindow(self.hwnd).max(96) as f64 / 96.;
        self.app
            .resize(p(rc.right as f64 / self.dpi, rc.bottom as f64 / self.dpi));
        self.cache = None;
        self.update_edit();
        self.refresh();
    }
    unsafe fn paint(&mut self) -> Res<()> {
        let mut rc = RECT::default();
        GetClientRect(self.hwnd, &mut rc);
        if rc.right <= 0 || rc.bottom <= 0 {
            return Ok(());
        }
        if self
            .screen
            .as_ref()
            .is_none_or(|c| c.width != rc.right || c.height != rc.bottom || c.dpi != self.dpi)
        {
            self.screen = None;
            self.base = None;
            self.base = Some(Canvas::create(rc.right, rc.bottom, self.dpi)?);
            self.screen = Some(Canvas::create(rc.right, rc.bottom, self.dpi)?);
            self.cache = None;
            self.app
                .resize(p(rc.right as f64 / self.dpi, rc.bottom as f64 / self.dpi));
        }
        let screen = self.screen.as_ref().unwrap();
        ui::draw(
            &mut self.app,
            screen,
            self.base.as_ref().unwrap(),
            &mut self.cache,
        )?;
        let mut ps = PAINTSTRUCT::default();
        let hdc = BeginPaint(self.hwnd, &mut ps);
        if !hdc.is_null() {
            screen.blit(hdc);
        }
        EndPaint(self.hwnd, &ps);
        Ok(())
    }
    unsafe fn update_edit(&mut self) {
        if let Some(prompt) = self.app.prompt.as_ref() {
            let multi = crate::panel::multiline(prompt);
            let b = crate::panel::input_rect(self.app.size, multi);
            let x = |v: f64| (v * self.dpi).round() as i32;
            if self.edit.is_null() {
                let value = match prompt {
                    Prompt::Extra(_, initial) => initial.as_str(),
                    Prompt::LayerFilter => self.app.doc().map_or("", |d| &d.filter),
                    Prompt::Search => self.app.doc().map_or("", |d| &d.search),
                    _ => "",
                };
                let value = if multi {
                    value.replace("\r\n", "\n").replace('\n', "\r\n")
                } else {
                    value.to_owned()
                };
                self.edit = CreateWindowExW(
                    0,
                    wide("EDIT").as_ptr(),
                    wide(&value).as_ptr(),
                    WS_CHILD
                        | WS_VISIBLE
                        | WS_TABSTOP
                        | if multi {
                            (ES_MULTILINE | ES_WANTRETURN | ES_AUTOVSCROLL) as u32 | WS_VSCROLL
                        } else {
                            ES_AUTOHSCROLL as u32
                        },
                    x(b.x),
                    x(b.y + 2.),
                    x(b.w),
                    x(b.h - 2.),
                    self.hwnd,
                    null_mut(),
                    GetModuleHandleW(null()),
                    null(),
                );
                if self.edit.is_null() {
                    self.app.prompt = None;
                    self.app.say("无法打开文本输入框。");
                    return;
                }
                ImmAssociateContextEx(self.edit, null_mut(), IACE_DEFAULT);
                self.font = CreateFontW(
                    -x(15.),
                    0,
                    0,
                    0,
                    400,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET as u32,
                    0,
                    0,
                    CLEARTYPE_QUALITY as u32,
                    0,
                    wide("Microsoft YaHei UI").as_ptr(),
                );
                SendMessageW(self.edit, WM_SETFONT, self.font as usize, 1);
                SendMessageW(
                    self.edit,
                    EM_SETLIMITTEXT,
                    if multi { 16384 } else { 512 },
                    0,
                );
                SetFocus(self.edit);
                SendMessageW(self.edit, EM_SETSEL, 0, -1);
            } else {
                MoveWindow(self.edit, x(b.x), x(b.y + 2.), x(b.w), x(b.h - 2.), 1);
            }
        } else if !self.edit.is_null() {
            DestroyWindow(self.edit);
            self.edit = null_mut();
            if !self.font.is_null() {
                DeleteObject(self.font);
                self.font = null_mut();
            }
            SetFocus(self.hwnd);
        }
    }
    unsafe fn accept_edit(&mut self) {
        if self.edit.is_null() {
            return;
        }
        let mut text = vec![0u16; GetWindowTextLengthW(self.edit) as usize + 1];
        let n = GetWindowTextW(self.edit, text.as_mut_ptr(), text.len() as i32);
        let value = String::from_utf16_lossy(&text[..n.max(0) as usize]).replace("\r\n", "\n");
        self.app.notice = None;
        let res = if matches!(
            self.app.prompt,
            Some(Prompt::Extra(crate::studio::Cmd::Shortcuts, _))
        ) {
            crate::menus::change_key(&mut self.app, &value).map(|_| {
                self.app.prompt = None;
                self.app.say("快捷键已保存。")
            })
        } else {
            self.app.submit(&value)
        };
        self.show_result(res);
        self.update_edit();
    }
    fn save(&mut self, index: usize, ask: bool) -> Res<bool> {
        let Some(d) = self.app.pages.get_mut(index) else {
            return Ok(false);
        };
        let path = if let Some(path) = d.annotation.as_ref().filter(|_| !ask) {
            path.clone()
        } else {
            let suggested = default_name(&d.s.name, "-标注.tycad");
            let Some(p) = file_dialog(self.hwnd, true, "tycad", &suggested)?.pop() else {
                return Ok(false);
            };
            p
        };
        d.journal.save(&d.s, &path)?;
        d.annotation = Some(path);
        self.app.say("标注已保存，原图保持不变。");
        Ok(true)
    }
    fn may_close(&mut self, index: usize) -> Res<bool> {
        if let Some(d) = self.app.pages.get(index)
            && d.studio.editor.dirty()
        {
            let choice = unsafe {
                MessageBoxW(self.hwnd,wide(&format!("“{}”的二维工作副本尚未完整导出。\n\n选择“是”返回图纸以另存副本，选择“否”放弃本次图元编辑。",d.s.name)).as_ptr(),wide("保留未保存的图元编辑").as_ptr(),MB_YESNOCANCEL|MB_ICONWARNING|MB_DEFBUTTON1)
            };
            if choice != IDNO {
                self.app.current = index;
                self.cache = None;
                if choice == IDYES {
                    self.execute(crate::studio::Cmd::ExportDwg)?
                }
                return Ok(false);
            }
        }
        self.may_replace_notes(index)
    }
    fn may_replace_notes(&mut self, index: usize) -> Res<bool> {
        let Some(d) = self.app.pages.get(index) else {
            return Ok(true);
        };
        if !d.journal.dirty() {
            return Ok(true);
        }
        match confirm_close(self.hwnd, &d.s.name) {
            IDYES => self.save(index, false),
            IDNO => Ok(true),
            _ => Ok(false),
        }
    }
    fn load_notes(&mut self, path: PathBuf) -> Res<()> {
        let Some(d) = self.app.doc() else {
            return Err("请先打开对应的 DWG，再载入标注。".into());
        };
        let mut journal = Journal::for_scene(&d.s);
        journal.load(&d.s, &path)?;
        if !self.may_replace_notes(self.app.current)? {
            return Ok(());
        }
        let d = self.app.active().unwrap();
        d.journal = journal;
        d.studio.group.clear();
        d.studio.hidden.clear();
        d.studio.hide_notes = false;
        d.studio.report = Default::default();
        d.set_tool(Tool::Select);
        d.pane(Pane::History);
        d.highlighted = None;
        d.annotation = Some(path);
        self.app.sidebar = true;
        self.app.say("已按图纸内容校验并载入标注。");
        Ok(())
    }
    fn invoke(&mut self, cmd: Action) -> Res<()> {
        use crate::orbit::Command as O;
        if matches!(self.app.drag, Some(Drag::Orbit(..))) {
            self.app.drag = None;
            unsafe {
                ReleaseCapture();
            }
        }
        let switch = self.app.is_spatial();
        let cmd = self.app.route_view(cmd)?;
        let returned_to_plan = switch && !self.app.is_spatial();
        let hwnd = self.hwnd;
        let view = self.app.layout().view;
        let (paper, plain) = (self.app.paper, !self.app.original);
        match cmd {
            Action::Spatial(O::CopyDistance) => {
                let report = self
                    .app
                    .doc()
                    .and_then(|d| d.spatial_distance())
                    .ok_or("请先在三维视口点取两点。")?;
                copy_text(hwnd, &report)?;
                self.app.say("已复制三维显示几何上的测距结果。");
            }
            Action::Spatial(O::CopyId) => {
                let d = self.app.doc().ok_or("请先打开图纸。")?;
                let part = d
                    .orbit
                    .selected
                    .and_then(|q| d.s.model.parts.get(q.index))
                    .ok_or("请先选择三维对象。")?;
                copy_text(hwnd, &part.id)?;
                self.app.say("已复制三维对象路径。");
            }
            Action::Spatial(cmd) => self.app.spatial(cmd)?,
            Action::Menu(i) => self.popup(i)?,
            Action::Do(c) => self.execute(c)?,
            Action::Open => {
                let files = file_dialog(hwnd, false, "dwg", "")?;
                if !files.is_empty() {
                    self.enqueue(files);
                }
            }
            Action::Save | Action::SaveAs => {
                self.save(self.app.current, cmd == Action::SaveAs)?;
            }
            Action::LoadNotes => {
                if let Some(path) = file_dialog(hwnd, false, "tycad", "")?.pop() {
                    self.load_notes(path)?
                }
            }
            Action::Close(i) => {
                if self.may_close(i)? {
                    self.app.remove_page(i);
                    self.cache = None;
                }
            }
            Action::Csv | Action::Snapshot | Action::Print => {
                let Some(d) = self.app.active() else {
                    return Ok(());
                };
                if cmd == Action::Print {
                    let snap = crate::platform::print_canvas(d, view, false, plain)?;
                    if print_view(hwnd, &snap, &d.s.name)? {
                        self.app.say("已提交打印任务。")
                    }
                } else {
                    if cmd == Action::Csv && d.journal.doc.marks.is_empty() {
                        return Err("请先完成测量或添加标注。".into());
                    }
                    let (ext, suffix) = if cmd == Action::Csv {
                        ("csv", "-测量.csv")
                    } else {
                        ("png", "-视图.png")
                    };
                    if let Some(path) =
                        file_dialog(hwnd, true, ext, &default_name(&d.s.name, suffix))?.pop()
                    {
                        if cmd == Action::Csv {
                            d.journal.csv(&d.s, &path)?
                        } else {
                            snapshot(d, view, paper, plain)?.png(&path)?
                        }
                        self.app.say(format!(
                            "已导出  {}",
                            path.file_name().unwrap_or_default().to_string_lossy()
                        ));
                    }
                }
            }
            Action::Copy(i) => {
                if let Some(d) = self.app.doc()
                    && let Some(m) = d.journal.doc.marks.get(i)
                {
                    copy_text(
                        hwnd,
                        &format!(
                            "{}\t{}\t{}",
                            m.tool.title(),
                            m.result(d.scale()),
                            m.description(d.scale())
                        ),
                    )?;
                    self.app.say("已复制测量值。");
                }
            }
            Action::CopyMcp { notes, format } => {
                if let Some(d) = self.app.doc() {
                    let config = crate::mcp::viewer_config(d, notes, format)?;
                    copy_text(hwnd, &config)?;
                    self.app.say(if notes {
                        "已复制图纸和已保存标注的 MCP 配置。"
                    } else {
                        "已复制当前图纸的 MCP 配置。"
                    });
                }
            }
            Action::CopyId => {
                if let Some(d) = self.app.doc()
                    && let Some(i) = d.sel
                {
                    copy_text(hwnd, &d.s.items[i].meta.id)?;
                    self.app.say("已复制图元句柄。");
                }
            }
            Action::CopyAll => {
                if let Some(d) = self.app.doc() {
                    let value = d
                        .journal
                        .doc
                        .marks
                        .iter()
                        .enumerate()
                        .map(|(j, m)| {
                            format!(
                                "{}\t{}\t{}\t{}",
                                j + 1,
                                m.tool.title(),
                                m.result(d.scale()),
                                m.description(d.scale())
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("\r\n");
                    copy_text(hwnd, &value)?;
                    self.app.say("已复制全部记录。");
                }
            }
            Action::ToggleFull => unsafe { self.fullscreen() },
            Action::AcceptInput => unsafe { self.accept_edit() },
            _ => self.app.perform(cmd)?,
        }
        if returned_to_plan {
            self.app.say("已切回二维图纸，按原图 XY 坐标操作。");
        }
        unsafe {
            self.update_edit();
        }
        Ok(())
    }
    fn action(&mut self, cmd: Action) {
        let r = self.invoke(cmd);
        self.show_result(r);
    }
    unsafe fn fullscreen(&mut self) {
        if let Some((pos, style)) = self.prior.take() {
            self.app.full = false;
            SetWindowLongPtrW(self.hwnd, GWL_STYLE, style);
            SetWindowPlacement(self.hwnd, &pos);
            SetWindowPos(
                self.hwnd,
                null_mut(),
                0,
                0,
                0,
                0,
                SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        } else {
            let mut placement = WINDOWPLACEMENT {
                length: size_of::<WINDOWPLACEMENT>() as u32,
                ..zeroed()
            };
            let style = GetWindowLongPtrW(self.hwnd, GWL_STYLE);
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..zeroed()
            };
            if GetWindowPlacement(self.hwnd, &mut placement) == 0
                || GetMonitorInfoW(
                    MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST),
                    &mut info,
                ) == 0
            {
                return;
            }
            self.prior = Some((placement, style));
            self.app.full = true;
            SetWindowLongPtrW(
                self.hwnd,
                GWL_STYLE,
                style & !(WS_OVERLAPPEDWINDOW as isize),
            );
            let b = info.rcMonitor;
            SetWindowPos(
                self.hwnd,
                HWND_TOP,
                b.left,
                b.top,
                b.right - b.left,
                b.bottom - b.top,
                SWP_FRAMECHANGED,
            );
        }
        self.resize();
    }
}
impl Window {
    unsafe fn key(&mut self, key: u16, repeat: bool) -> bool {
        let (alt, shift, ctrl) = mods();
        if !self.edit.is_null() {
            return false;
        }
        use crate::orbit::{Command as O, Preset as P, Style as M};
        if key == VK_F4 && !alt && !ctrl {
            if !repeat {
                self.action(Action::Spatial(O::Toggle));
            }
            return true;
        }
        if self.app.is_spatial() && !alt {
            let c = match (key, ctrl) {
                (VK_0 | VK_NUMPAD0, false) => Some(O::View(P::Iso)),
                (VK_1 | VK_NUMPAD1, _) => Some(O::View(if ctrl { P::Back } else { P::Front })),
                (VK_3 | VK_NUMPAD3, _) => Some(O::View(if ctrl { P::Left } else { P::Right })),
                (VK_7 | VK_NUMPAD7, _) => Some(O::View(if ctrl { P::Bottom } else { P::Top })),
                (VK_5 | VK_NUMPAD5, false) => Some(O::Perspective),
                (VK_W, false) => self.app.doc().map(|d| {
                    O::Mode(match d.orbit.style {
                        M::Shaded => M::Hidden,
                        M::Hidden => M::Wire,
                        M::Wire => M::Shaded,
                    })
                }),
                (VK_LEFT, false) => Some(O::Turn(-1, 0)),
                (VK_RIGHT, false) => Some(O::Turn(1, 0)),
                (VK_DOWN, false) => Some(O::Turn(0, -1)),
                (VK_UP, false) => Some(O::Turn(0, 1)),
                (VK_D, false) if shift => Some(O::Distance),
                (VK_C, true) if self.app.doc().is_some_and(|d| d.orbit.ruler.len() == 2) => {
                    Some(O::CopyDistance)
                }
                (VK_H, false) => Some(O::Pan),
                (VK_V, false) => Some(O::Orbit),
                (VK_C, true) => Some(O::CopyId),
                (VK_RETURN, false) => Some(O::Focus),
                (VK_ESCAPE, false)
                    if self.app.busy.is_none()
                        && (self.app.drag.is_some()
                            || self.app.doc().is_some_and(|d| {
                                d.orbit.selected.is_some() || d.orbit.pan || d.orbit.measuring
                            })) =>
                {
                    Some(O::Clear)
                }
                _ => None,
            };
            if let Some(command) = c {
                if !repeat || matches!(command, O::Turn(..)) {
                    if self.app.drag.is_some() {
                        ReleaseCapture();
                    }
                    self.action(Action::Spatial(command))
                }
                return true;
            }
        }
        if key == VK_ESCAPE {
            if self.app.busy.is_some() {
                self.rx = None;
                self.queue.clear();
                self.app.busy = None;
                self.app.say("已取消打开。");
            } else if self.app.full
                && self.app.doc().is_none_or(|d| {
                    d.orbit.active || (d.pending.is_empty() && d.tool == Tool::Select)
                })
            {
                self.fullscreen();
            } else if self.app.full {
                if let Some(d) = self.app.active() {
                    d.escape()
                }
            } else {
                self.app.cancel();
            }
            self.update_edit();
            self.refresh();
            return true;
        }
        if key == VK_RETURN && !ctrl {
            if let Some(d) = self.app.active() {
                let result = if d.tool == Tool::Pick {
                    d.finish_pick()
                } else {
                    d.finish().map(|_| None)
                };
                match result {
                    Ok(Some(pr)) => {
                        self.app.begin_prompt(pr);
                        self.update_edit();
                        self.refresh()
                    }
                    Ok(None) => self.refresh(),
                    Err(e) => self.show_result(Err(e)),
                }
            }
            return true;
        }
        if !repeat && ctrl && alt && matches!(key, VK_Z | VK_Y) {
            self.action(Action::Do(if key == VK_Z {
                crate::studio::Cmd::UndoEdit
            } else {
                crate::studio::Cmd::RedoEdit
            }));
            return true;
        }
        if !repeat && !alt && !shift && (VK_A..=VK_Z).contains(&key) {
            let key_name = format!("{}{}", if ctrl { "CTRL+" } else { "" }, (key as u8) as char);
            if let Some(action) = self
                .app
                .preferences
                .keys
                .get(&key_name)
                .and_then(|s| crate::menus::lookup(s))
            {
                self.action(action);
                return true;
            }
        }
        let cmd = if ctrl {
            match key {
                VK_O => Action::Open,
                VK_R => Action::Do(crate::studio::Cmd::Region),
                VK_S if shift => Action::SaveAs,
                VK_S => Action::Save,
                VK_E => Action::Csv,
                VK_W => Action::Close(self.app.current),
                VK_P => Action::Print,
                VK_TAB => Action::NextTab,
                VK_F => Action::Search,
                VK_Z if shift => Action::Redo,
                VK_Z => Action::Undo,
                VK_Y => Action::Redo,
                VK_C if self.app.doc().is_some_and(|d| d.sel.is_some()) => Action::CopyId,
                VK_C => Action::CopyAll,
                _ => return false,
            }
        } else if alt {
            match key {
                VK_LEFT => Action::Previous,
                VK_RIGHT => Action::Next,
                _ => return false,
            }
        } else {
            match key {
                VK_BACK => Action::Undo,
                VK_F1 => Action::Help,
                VK_F3 => Action::ToggleSnap,
                VK_F11 if !self.app.pages.is_empty() => Action::ToggleFull,
                VK_TAB => Action::TogglePane,
                VK_V => Action::Tool(Tool::Select),
                VK_H => Action::Tool(Tool::Pan),
                VK_Z => Action::Tool(Tool::Window),
                VK_F => Action::Fit,
                VK_D => Action::Tool(Tool::Distance),
                VK_A => Action::Tool(Tool::Area),
                VK_L => Action::Tool(Tool::Length),
                VK_G => Action::Tool(Tool::Angle),
                VK_P => Action::Tool(Tool::Perpendicular),
                VK_Q => Action::Tool(Tool::Trace),
                VK_K => Action::Tool(Tool::Calibrate),
                VK_T => Action::Tool(Tool::Note),
                VK_R => Action::Tool(Tool::Arrow),
                VK_M => Action::Tool(Tool::Rect),
                VK_C => Action::Tool(Tool::Count),
                VK_B => Action::Paper,
                VK_HOME => Action::Initial,
                VK_ADD | VK_OEM_PLUS => Action::ZoomIn,
                VK_SUBTRACT | VK_OEM_MINUS => Action::ZoomOut,
                VK_PRIOR => Action::PageUp,
                VK_NEXT => Action::PageDown,
                VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN => {
                    if let Some(d) = self.app.active() {
                        let delta = match key {
                            VK_LEFT => p(65., 0.),
                            VK_RIGHT => p(-65., 0.),
                            VK_UP => p(0., 65.),
                            _ => p(0., -65.),
                        };
                        d.cam.pan(delta);
                        self.refresh();
                    }
                    return true;
                }
                _ => return false,
            }
        };
        if repeat
            && !matches!(
                cmd,
                Action::ZoomIn | Action::ZoomOut | Action::PageUp | Action::PageDown
            )
        {
            return true;
        }
        self.action(cmd);
        true
    }
    unsafe fn handle(&mut self, msg: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        let hw = self.hwnd;
        let q = point(l, self.dpi);
        match msg {
            WM_ERASEBKGND => return Some(1),
            WM_PAINT => {
                if let Err(err) = self.paint() {
                    ValidateRect(hw, null());
                    if !self.paint_error {
                        self.paint_error = true;
                        show_error(hw, &err);
                    }
                }
            }
            WM_TIMER => self.timer(),
            WM_SIZE | W_REFRESH => {
                if w != SIZE_MINIMIZED as usize {
                    self.resize();
                }
            }
            WM_DPICHANGED => {
                let rect = &*(l as *const RECT);
                SetWindowPos(
                    hw,
                    null_mut(),
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                self.resize();
            }
            WM_GETMINMAXINFO => {
                let mm = &mut *(l as *mut MINMAXINFO);
                let screen = MonitorFromWindow(hw, MONITOR_DEFAULTTONEAREST);
                let mut info = MONITORINFO {
                    cbSize: size_of::<MONITORINFO>() as u32,
                    ..zeroed()
                };
                GetMonitorInfoW(screen, &mut info);
                mm.ptMinTrackSize.x =
                    ((942. * self.dpi) as i32).min(info.rcWork.right - info.rcWork.left);
                mm.ptMinTrackSize.y =
                    ((598. * self.dpi) as i32).min(info.rcWork.bottom - info.rcWork.top);
            }
            WM_DROPFILES => {
                let files = dropped(w as HDROP);
                if self.app.prompt.is_none() {
                    self.enqueue(files)
                } else {
                    self.app.say("请先完成当前输入。");
                    self.refresh();
                }
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                if !self.key(w as u16, (l & (1 << 30)) != 0) {
                    return None;
                }
            }
            W_EDIT => {
                if w == 1 {
                    self.accept_edit()
                } else {
                    self.app.prompt = None;
                    self.app.notice = None;
                    self.update_edit();
                    self.refresh();
                }
            }
            WM_MOUSEWHEEL => {
                if self.app.prompt.is_none() {
                    let mut pt = POINT {
                        x: short(l),
                        y: short(l >> 16),
                    };
                    ScreenToClient(hw, &mut pt);
                    let point = p(pt.x as f64 / self.dpi, pt.y as f64 / self.dpi);
                    self.app.wheel(point, (w >> 16) as i16 as f64 / 120.);
                    self.refresh();
                }
            }
            WM_LBUTTONDOWN | WM_MBUTTONDOWN | WM_LBUTTONDBLCLK | WM_MBUTTONDBLCLK => {
                let left = msg == WM_LBUTTONDOWN || msg == WM_LBUTTONDBLCLK;
                if self.app.prompt.is_some() {
                    if left
                        && let Some(cmd) = self.app.target(q).map(|t| t.action)
                        && matches!(cmd, Action::CancelInput | Action::AcceptInput)
                    {
                        self.action(cmd)
                    } else if !self.edit.is_null() {
                        SetFocus(self.edit);
                    }
                    return Some(0);
                }
                SetFocus(hw);
                self.app.notice = None;
                if left && let Some(cmd) = self.app.target(q).map(|t| t.action) {
                    self.action(cmd);
                    return Some(0);
                }
                if (msg == WM_LBUTTONDBLCLK || msg == WM_MBUTTONDBLCLK)
                    && self.app.layout().view.inside(q)
                {
                    if left
                        && self
                            .app
                            .doc()
                            .is_some_and(|d| d.orbit.active && d.orbit.measuring)
                    {
                        return Some(0);
                    } else if left && self.app.is_spatial() {
                        let result = self.app.spatial_focus_at(q);
                        self.show_result(result);
                    } else if let Some(d) = self.app.doc() {
                        if !left || matches!(d.tool, Tool::Select | Tool::Pan) {
                            self.action(Action::Fit);
                        } else if matches!(d.tool, Tool::Length | Tool::Area) {
                            let res = self.app.active().unwrap().finish();
                            self.show_result(res);
                        }
                    }
                    return Some(0);
                }
                let shift = down(VK_SHIFT);
                let orbit = !left && shift && self.app.layout().view.inside(q);
                if orbit && !self.app.is_spatial() {
                    let result = self.app.spatial(crate::orbit::Command::Toggle);
                    if result.is_err() {
                        self.show_result(result);
                        return Some(0);
                    }
                }
                let pan = !left || down(VK_SPACE) || (self.app.is_spatial() && shift);
                self.app.down(q, pan, orbit);
                if self.app.drag.is_some() {
                    SetCapture(hw);
                }
                self.refresh();
            }
            WM_MOUSEMOVE => {
                if self.app.prompt.is_some() {
                    return Some(0);
                }
                let (alt, shift, ctrl) = mods();
                self.app.motion(q, alt, shift, ctrl);
                self.cursor_old = q;
                let mut event = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hw,
                    dwHoverTime: 0,
                };
                TrackMouseEvent(&mut event);
                self.refresh();
            }
            WM_MOUSELEAVE => {
                self.app.mouse = p(-1., -1.);
                self.app.last_hover = None;
                if let Some(d) = self.app.active() {
                    d.snap_hint.clear();
                    d.nearest = None;
                }
                self.refresh();
            }
            WM_LBUTTONUP | WM_MBUTTONUP => {
                if self.app.drag.is_some() {
                    let (alt, shift, ctrl) = mods();
                    let outcome = self.app.up(q, alt, shift, ctrl);
                    ReleaseCapture();
                    self.update_edit();
                    self.show_result(outcome);
                }
            }
            WM_RBUTTONDOWN => {
                if self.app.prompt.is_some() {
                    self.app.prompt = None;
                    self.update_edit();
                } else if self.app.drag.is_some() {
                    self.app.drag = None;
                    ReleaseCapture();
                } else if self.app.is_spatial() && self.app.layout().view.inside(q) {
                    self.action(Action::Menu(crate::menus::SPATIAL));
                } else if self.app.doc().is_some_and(|d| d.tool == Tool::Select)
                    && self.app.layout().view.inside(q)
                {
                    self.action(Action::Menu(crate::menus::CONTEXT));
                } else if self.app.full && self.app.doc().is_none_or(|d| d.tool == Tool::Select) {
                    self.fullscreen();
                } else {
                    let res = self.app.finish_or_escape();
                    self.show_result(res);
                }
                self.refresh();
            }
            WM_CAPTURECHANGED => {
                self.app.drag = None;
                self.refresh();
            }
            WM_SETCURSOR if l as u16 == HTCLIENT as u16 => {
                let cursor = if self.app.target(self.app.mouse).is_some() {
                    IDC_HAND
                } else if self.app.layout().view.inside(self.app.mouse) && self.app.prompt.is_none()
                {
                    if self.app.is_spatial() {
                        if self.app.doc().is_some_and(|d| d.orbit.measuring) {
                            IDC_CROSS
                        } else if self.app.doc().is_some_and(|d| d.orbit.pan) {
                            IDC_HAND
                        } else {
                            IDC_SIZEALL
                        }
                    } else {
                        match self.app.doc().map(|d| d.tool) {
                            Some(Tool::Pan) => IDC_HAND,
                            Some(Tool::Select) | None => IDC_ARROW,
                            _ => IDC_CROSS,
                        }
                    }
                } else {
                    IDC_ARROW
                };
                SetCursor(LoadCursorW(null_mut(), cursor));
                return Some(1);
            }
            WM_CLOSE => {
                if self.t3.writing() {
                    self.app.say("正在写出 T3 副本或批处理包，请等待完成。");
                    self.refresh();
                    return Some(0);
                }
                for i in 0..self.app.pages.len() {
                    match self.may_close(i) {
                        Ok(true) => {}
                        Ok(false) => return Some(0),
                        Err(e) => {
                            show_error(hw, &e);
                            return Some(0);
                        }
                    }
                }
                let _ = crate::menus::Preferences::save(&self.app);
                KillTimer(hw, 1);
                DragAcceptFiles(hw, 0);
                self.app.prompt = None;
                self.update_edit();
                ImmAssociateContext(hw, self.normal_context);
                DestroyWindow(hw);
                PostQuitMessage(0);
            }
            WM_DESTROY => {
                PostQuitMessage(0);
            }
            _ => return None,
        }
        Some(0)
    }
}
unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let handled = WINDOW.with(|cell| {
        let Ok(mut win) = cell.try_borrow_mut() else {
            return None;
        };
        win.as_mut().and_then(|w| w.handle(msg, wp, lp))
    });
    handled.unwrap_or_else(|| DefWindowProcW(hwnd, msg, wp, lp))
}
unsafe fn composing(edit: HWND) -> bool {
    let ctx = ImmGetContext(edit);
    if ctx.is_null() {
        return false;
    }
    let active = ImmGetCompositionStringW(ctx, GCS_COMPSTR, null_mut(), 0) > 0;
    ImmReleaseContext(edit, ctx);
    active
}
pub fn run(files: Vec<PathBuf>) -> Res<()> {
    unsafe {
        let _g = GdiPlus::init()?;
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let com = CoInitializeEx(null_mut(), COINIT_APARTMENTTHREADED as u32);
        let module = GetModuleHandleW(null());
        let class = wide("TuYueCAD.Native.3");
        let icon = LoadIconW(module, 101usize as *const u16);
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS | CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(window_proc),
            hInstance: module,
            hIcon: icon,
            hIconSm: icon,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: class.as_ptr(),
            ..zeroed()
        };
        if RegisterClassExW(&wc) == 0 {
            return Err("无法注册窗口。".into());
        }
        let mut work = RECT::default();
        SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut work as *mut RECT).cast(), 0);
        let dpi = GetDpiForSystem().max(96) as f64 / 96.;
        let sx = work.right - work.left;
        let sy = work.bottom - work.top;
        let width = (1480. * dpi).min(sx as f64 * 0.95) as i32;
        let height = (945. * dpi).min(sy as f64 * 0.95) as i32;
        let hwnd = CreateWindowExW(
            WS_EX_ACCEPTFILES,
            class.as_ptr(),
            wide("图阅 CAD").as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            work.left + (sx - width) / 2,
            work.top + (sy - height) / 2,
            width,
            height,
            null_mut(),
            null_mut(),
            module,
            null(),
        );
        if hwnd.is_null() {
            return Err(format!("创建窗口失败。{}", std::io::Error::last_os_error()));
        }
        let dark = 1i32;
        let caption = 0x342718u32;
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            (&dark as *const i32).cast(),
            4,
        );
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_CAPTION_COLOR as u32,
            (&caption as *const u32).cast(),
            4,
        );
        WINDOW.with(|cell| *cell.borrow_mut() = Some(Window::new(hwnd, files)));
        ShowWindow(
            hwnd,
            if sx as f64 / dpi < 1120. || sy as f64 / dpi < 755. {
                SW_SHOWMAXIMIZED
            } else {
                SW_SHOWNORMAL
            },
        );
        UpdateWindow(hwnd);
        let mut msg = MSG::default();
        loop {
            let stat = GetMessageW(&mut msg, null_mut(), 0, 0);
            if stat <= 0 {
                break;
            }
            if msg.message == WM_KEYDOWN
                && msg.hwnd != hwnd
                && matches!(msg.wParam as u16, VK_RETURN | VK_ESCAPE)
                && WINDOW.with(|c| c.borrow().as_ref().is_some_and(|w| w.edit == msg.hwnd))
                && !composing(msg.hwnd)
                && !(msg.wParam as u16 == VK_RETURN
                    && down(VK_SHIFT)
                    && WINDOW.with(|c| {
                        c.borrow()
                            .as_ref()
                            .and_then(|w| w.app.prompt.as_ref())
                            .is_some_and(crate::panel::multiline)
                    }))
            {
                SendMessageW(hwnd, W_EDIT, usize::from(msg.wParam as u16 == VK_RETURN), 0);
                continue;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        WINDOW.with(|c| *c.borrow_mut() = None);
        if com >= 0 {
            CoUninitialize();
        }
        Ok(())
    }
}
pub fn failure(msg: &str) {
    show_error(null_mut(), msg)
}
