//! Optional interactive export hosts. Called exclusively by explicit desktop
//! actions. No background CAD launch, add-in loading, scripts or guessed clicks.
use crate::reader::Res;
use std::{
    path::{Path, PathBuf},
    process::Command,
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        System::{Com::*, Ole::GetActiveObject, Variant::VARIANT},
        UI::Accessibility::*,
    },
    core::{BSTR, GUID, HSTRING, Interface, PCWSTR},
};
use windows_sys::Win32::{
    Foundation::CloseHandle,
    System::{Registry::*, Threading::*},
    UI::WindowsAndMessaging::*,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Host {
    Tangent,
    Reader,
    Zwcad,
}
impl Host {
    pub fn title(self) -> &'static str {
        match self {
            Self::Tangent => "天正 · AutoCAD",
            Self::Reader => "CAD 快速看图",
            Self::Zwcad => "中望 CAD",
        }
    }
    pub fn guidance(self) -> &'static str {
        match self {
            Self::Tangent => "在已加载天正的 AutoCAD 中用 TSAVEAS，在保存类型中选“天正 3 文件”。",
            Self::Zwcad => "在支持天正导出的中望 CAD 中使用 ARCHDWGEXPORT，天正版本选择 T3。",
            Self::Reader => {
                "在 CAD 快速看图中选择“天正图纸转换（转 T3）”。是否可用取决于该软件版本及授权。"
            }
        }
    }
}
pub fn reader_path() -> Option<PathBuf> {
    let mut roots = Vec::new();
    for key in ["ProgramFiles(x86)", "ProgramFiles"] {
        if let Some(base) = std::env::var_os(key) {
            roots.push(PathBuf::from(base))
        }
    }
    for d in b'C'..=b'Z' {
        let root = [d as u16, 58, 92, 0];
        if unsafe { windows_sys::Win32::Storage::FileSystem::GetDriveTypeW(root.as_ptr()) } != 3 {
            continue;
        }
        for name in ["Program Files (x86)", "Program Files"] {
            roots.push(PathBuf::from(format!("{}:\\{name}", d as char)))
        }
    }
    roots
        .iter()
        .map(|r| r.join("CADReader").join("CADReader.exe"))
        .find(|p| p.is_file())
}
fn clsid(id: &str) -> Option<GUID> {
    // Read an existing COM registration only. CLSIDFromProgID may register
    // a missing ProgID, which is inappropriate for a portable application.
    let name: Vec<u16> = format!("{id}\\CLSID\0").encode_utf16().collect();
    let mut buf = [0u16; 100];
    let mut size = std::mem::size_of_val(&buf) as u32;
    let rc = unsafe {
        RegGetValueW(
            HKEY_CLASSES_ROOT,
            name.as_ptr(),
            null(),
            RRF_RT_REG_SZ,
            null_mut(),
            buf.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if rc != 0 || size < 4 || size as usize > std::mem::size_of_val(&buf) {
        return None;
    }
    buf[99] = 0;
    unsafe { CLSIDFromString(PCWSTR(buf.as_ptr())).ok() }
}
struct Apartment;
impl Apartment {
    fn init() -> Res<Self> {
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok() }.map_err(|e| e.to_string())?;
        Ok(Self)
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

fn invoke(
    obj: &IDispatch,
    name: &str,
    flags: DISPATCH_FLAGS,
    mut args: Vec<VARIANT>,
) -> Res<VARIANT> {
    let w = HSTRING::from(name);
    let p = PCWSTR(w.as_ptr());
    let mut id = 0;
    unsafe { obj.GetIDsOfNames(&GUID::zeroed(), &p, 1, 0x400, &mut id) }
        .map_err(|e| format!("宿主未提供 {name}。{e}"))?;
    args.reverse();
    let params = DISPPARAMS {
        rgvarg: if args.is_empty() {
            null_mut()
        } else {
            args.as_mut_ptr()
        },
        cArgs: args.len() as u32,
        ..Default::default()
    };
    let mut out = VARIANT::default();
    unsafe {
        obj.Invoke(
            id,
            &GUID::zeroed(),
            0x400,
            flags,
            &params,
            Some(&mut out),
            None,
            None,
        )
    }
    .map_err(|e| format!("宿主调用 {name} 失败。{e}"))?;
    Ok(out)
}
fn property(obj: &IDispatch, name: &str) -> Res<VARIANT> {
    invoke(obj, name, DISPATCH_PROPERTYGET, Vec::new())
}
fn dispatch(v: &VARIANT) -> Res<IDispatch> {
    IDispatch::try_from(v).map_err(|e| format!("宿主未返回文档对象。{e}"))
}
fn filename(obj: &IDispatch) -> Res<PathBuf> {
    let v = property(obj, "FullName")?;
    let path = BSTR::try_from(&v).map_err(|e| e.to_string())?.to_string();
    Ok(PathBuf::from(path))
}
fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => {
            a == b
                || a.to_string_lossy()
                    .eq_ignore_ascii_case(&b.to_string_lossy())
        }
        _ => false,
    }
}
fn running(host: Host) -> Res<IDispatch> {
    let ids: &[&str] = match host {
        Host::Tangent => &[
            "AutoCAD.Application",
            "AutoCAD.Application.24.1",
            "AutoCAD.Application.24",
            "AutoCAD.Application.25",
            "AutoCAD.Application.23",
        ],
        Host::Zwcad => &["ZWCAD.Application"],
        _ => return Err("请选择 CAD 宿主。".into()),
    };
    for id in ids {
        let Some(code) = clsid(id) else { continue };
        let mut obj = None;
        if unsafe { GetActiveObject(&code, None, &mut obj) }.is_err() {
            continue;
        }
        if let Some(obj) = obj
            && let Ok(app) = obj.cast::<IDispatch>()
        {
            let path = filename(&app)?;
            let expected = if host == Host::Tangent {
                "acad.exe"
            } else {
                "zwcad.exe"
            };
            if !path
                .file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case(expected))
            {
                return Err("运行中的 CAD 应用身份不匹配，未发送命令。".into());
            }
            return Ok(app);
        }
    }
    Err(match host{Host::Tangent=>"未连接到正在运行的 AutoCAD。请先通过天正启动支持 TSAVEAS 的 CAD，并与图阅使用相同权限。",
        _=>"未连接到正在运行的中望 CAD。请先启动支持天正导出的版本。"}.into())
}
fn cad(host: Host, copy: &Path, app: IDispatch) -> Res<String> {
    if let Ok(state) =
        invoke(&app, "GetAcadState", DISPATCH_METHOD, vec![]).and_then(|v| dispatch(&v))
        && let Ok(v) = property(&state, "IsQuiescent")
        && bool::try_from(&v) == Ok(false)
    {
        return Err("CAD 正忙，请结束当前命令或对话框后再试。".into());
    }
    let docs = dispatch(&property(&app, "Documents")?)?;
    let path = crate::mcp::local_name(copy)?;
    let doc = dispatch(&invoke(
        &docs,
        "Open",
        DISPATCH_METHOD,
        vec![VARIANT::from(path.as_str()), VARIANT::from(false)],
    )?)?;
    let active = dispatch(&property(&app, "ActiveDocument")?)?;
    if !same_file(&filename(&doc)?, copy) || !same_file(&filename(&active)?, copy) {
        return Err("活动文档并非交接副本，未发送命令。".into());
    }
    let state = invoke(
        &doc,
        "GetVariable",
        DISPATCH_METHOD,
        vec![VARIANT::from("CMDACTIVE")],
    )?;
    if i32::try_from(&state).map_err(|_| "无法核对 CAD 命令状态。")? != 0 {
        return Err("CAD 仍在执行其他命令，未调用导出。".into());
    }
    let command = match host {
        Host::Tangent => "TSAVEAS ",
        Host::Zwcad => "ARCHDWGEXPORT ",
        _ => unreachable!(),
    };
    // A fixed vendor command only. File names and drawing strings never enter
    // CAD's command language. The host owns version selection and confirmation.
    invoke(
        &doc,
        "SendCommand",
        DISPATCH_METHOD,
        vec![VARIANT::from(command)],
    )?;
    Ok(format!(
        "已向交接副本请求 {}。请在宿主选择 T3 并确认另存。",
        command.trim()
    ))
}
fn window_title(hwnd: windows_sys::Win32::Foundation::HWND) -> String {
    let mut buf = [0u16; 1024];
    let n = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}
fn same_app(hwnd: windows_sys::Win32::Foundation::HWND, exe: &Path) -> bool {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    if pid == 0 {
        return false;
    }
    let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if h.is_null() {
        return false;
    }
    let mut buf = [0u16; 1024];
    let mut n = buf.len() as u32;
    let ok = unsafe { QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut n) };
    unsafe { CloseHandle(h) };
    ok != 0
        && same_file(
            Path::new(&String::from_utf16_lossy(&buf[..n as usize])),
            exe,
        )
}
// Only inspect the staged document's own accessible controls. A property
// query avoids walking unrelated windows or extracting drawing text.
fn named_control(
    ui: &IUIAutomation,
    root: &IUIAutomationElement,
    pid: u32,
    captions: &[&str],
    types: &[UIA_CONTROLTYPE_ID],
) -> Result<Option<IUIAutomationElement>, ()> {
    let mut filter: Option<IUIAutomationCondition> = None;
    for caption in captions {
        let one = unsafe {
            ui.CreatePropertyConditionEx(
                UIA_NamePropertyId,
                &VARIANT::from(*caption),
                PropertyConditionFlags_IgnoreCase,
            )
        }
        .map_err(|_| ())?;
        filter = Some(if let Some(prior) = filter {
            unsafe { ui.CreateOrCondition(&prior, &one) }.map_err(|_| ())?
        } else {
            one
        });
    }
    let items =
        unsafe { root.FindAll(TreeScope_Descendants, &filter.ok_or(())?) }.map_err(|_| ())?;
    let n = unsafe { items.Length() }.map_err(|_| ())?;
    if !(0..=16).contains(&n) {
        return Err(());
    }
    let mut found = None;
    for i in 0..n {
        let e = unsafe { items.GetElement(i) }.map_err(|_| ())?;
        let t = unsafe { e.CurrentControlType() }.map_err(|_| ())?;
        if !types.contains(&t)
            || !unsafe { e.CurrentIsEnabled() }.is_ok_and(|v| v.as_bool())
            || !unsafe { e.CurrentIsOffscreen() }.is_ok_and(|v| !v.as_bool())
            || !unsafe { e.CurrentProcessId() }.is_ok_and(|v| v as u32 == pid)
        {
            continue;
        }
        if found.replace(e).is_some() {
            return Err(());
        }
    }
    Ok(found)
}
fn current_staged(
    w: windows_sys::Win32::Foundation::HWND,
    exe: &Path,
    token: &str,
    pid: u32,
) -> bool {
    let mut actual = 0;
    unsafe { GetWindowThreadProcessId(w, &mut actual) };
    pid != 0
        && actual == pid
        && unsafe { GetForegroundWindow() } == w
        && window_title(w).contains(token)
        && same_app(w, exe)
}
// Expand a uniquely identified menu only through ExpandCollapse. In
// particular do not press a membership/account button or use keystrokes.
// The only Invoke action here is a uniquely identified T3 command.
fn request_reader(exe: &Path, token: &str) -> bool {
    if token.len() < 10 {
        return false;
    }
    let Ok(ui): windows::core::Result<IUIAutomation> =
        (unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) })
    else {
        return false;
    };
    let until = Instant::now() + Duration::from_secs(16);
    let labels = &[
        "天正图纸转换（转T3）",
        "天正图纸转换(转T3)",
        "天正图纸转换（转 T3）",
        "天正图纸转换(转 T3)",
        "天正图纸转换",
        "天正图纸转换…",
        "天正图纸转换...",
        "天正转T3",
        "转T3",
        "转 T3",
        "转T3格式",
    ];
    let kinds = &[UIA_ButtonControlTypeId, UIA_MenuItemControlTypeId];
    let mut identified = None;
    let mut expanded = false;
    let mut retries = 0u8;
    while Instant::now() < until {
        std::thread::sleep(Duration::from_millis(400));
        let w = unsafe { GetForegroundWindow() };
        if w.is_null() || !window_title(w).contains(token) || !same_app(w, exe) {
            if identified.is_some() {
                return false;
            }
            continue;
        }
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(w, &mut pid) };
        if pid == 0 || identified.is_some_and(|key| key != (w, pid)) {
            return false;
        }
        identified = Some((w, pid));
        let Ok(root) = (unsafe { ui.ElementFromHandle(windows::Win32::Foundation::HWND(w)) })
        else {
            return false;
        };
        let Ok(mut target) = named_control(&ui, &root, pid, labels, kinds) else {
            return false;
        };
        if expanded {
            // Some toolkits represent the drop-down as a separate owned menu.
            let p = unsafe { GetLastActivePopup(w) };
            if !p.is_null()
                && p != w
                && unsafe { IsWindowVisible(p) } != 0
                && unsafe { GetWindow(p, GW_OWNER) } == w
                && same_app(p, exe)
            {
                let Ok(menu) =
                    (unsafe { ui.ElementFromHandle(windows::Win32::Foundation::HWND(p)) })
                else {
                    return false;
                };
                if unsafe { menu.CurrentControlType() }.is_ok_and(|v| v == UIA_MenuControlTypeId) {
                    match named_control(&ui, &menu, pid, labels, kinds) {
                        Ok(Some(item)) if target.is_none() => target = Some(item),
                        Ok(None) => {}
                        _ => return false,
                    }
                }
            }
        }
        if let Some(e) = target {
            let Ok(btn) = (unsafe {
                e.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
            }) else {
                return false;
            };
            if !unsafe { e.CurrentName() }.is_ok_and(|v| {
                labels
                    .iter()
                    .any(|s| s.eq_ignore_ascii_case(&v.to_string()))
            }) || !current_staged(w, exe, token, pid)
            {
                return false;
            }
            return unsafe { btn.Invoke() }.is_ok();
        }
        if !expanded {
            let menu = named_control(
                &ui,
                &root,
                pid,
                &["会员"],
                &[UIA_MenuItemControlTypeId, UIA_SplitButtonControlTypeId],
            );
            if let Ok(Some(e)) = menu {
                let Ok(dropdown) = (unsafe {
                    e.GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(
                        UIA_ExpandCollapsePatternId,
                    )
                }) else {
                    return false;
                };
                if !unsafe { dropdown.CurrentExpandCollapseState() }
                    .is_ok_and(|v| v == ExpandCollapseState_Collapsed)
                    || !current_staged(w, exe, token, pid)
                {
                    return false;
                }
                if unsafe { dropdown.Expand() }.is_err() {
                    return false;
                }
                expanded = true;
                retries = 0;
                continue;
            }
            if menu.is_err() {
                return false;
            }
        }
        retries += 1;
        if retries >= 4 {
            return false;
        }
    }
    false
}
pub fn handoff(
    host: Host,
    source: &Path,
    sha: &str,
    copy: &Path,
    token: &str,
    reader: Option<&Path>,
) -> Res<String> {
    let _apt = Apartment::init()?;
    let app = if host == Host::Reader {
        None
    } else {
        Some(running(host)?)
    };
    let bytes = crate::t3::source(source, sha)?;
    let parent = copy
        .parent()
        .ok_or("无效的副本目录。")?
        .canonicalize()
        .map_err(|e| e.to_string())?;
    let copy = parent.join(copy.file_name().ok_or("无效的图纸名称。")?);
    let name = crate::mcp::local_name(&copy)?;
    if !name.contains(token) || token.len() < 10 {
        return Err("临时副本标识不完整。".into());
    }
    if name.encode_utf16().count() > 248 {
        return Err("交接路径过长，请选更短的本地目录。".into());
    }
    crate::t3::fresh(&copy, &bytes, "dwg")?;
    drop(bytes);
    if let Some(app) = app {
        return cad(host, &copy, app);
    }
    let exe = reader.ok_or("找不到 CAD 快速看图，请直接核对已有 T3 图纸。")?;
    let Some(active) = reader_path() else {
        return Err("CAD 快速看图路径已更改。".into());
    };
    if !same_file(&active, exe) {
        return Err("软件路径已变化，请再次确认。".into());
    }
    Command::new(exe)
        .arg(name)
        .current_dir(exe.parent().ok_or("无效的程序路径。")?)
        .spawn()
        .map_err(|e| format!("无法打开快速看图。{e}"))?;
    Ok(if request_reader(exe, token) {
        "已请求快速看图的转 T3 功能。请在宿主确认输出。"
    } else {
        "已将副本交给快速看图。未定位到唯一可用的转 T3 按钮，请在快速看图内选择“天正图纸转换”。"
    }
    .into())
}
