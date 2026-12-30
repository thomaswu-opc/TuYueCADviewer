use crate::{draw::*, geo::*, page::Page, reader::Res, render};
use std::{
    ffi::{OsStr, OsString},
    mem::{size_of, zeroed},
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    ptr::null_mut,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    Storage::Xps::*,
    System::{DataExchange::*, Memory::*},
    UI::{Controls::Dialogs::*, Shell::*, WindowsAndMessaging::*},
};

pub fn file_dialog(hwnd: HWND, save: bool, ext: &str, suggest: &str) -> Res<Vec<PathBuf>> {
    unsafe {
        let (filter, title) = match ext {
            "tycad" => (
                "图阅标注 (*.tycad)\0*.tycad\0",
                if save {
                    "保存测量和标注"
                } else {
                    "打开与当前图纸对应的标注"
                },
            ),
            "t3result" => (
                "天正导出或已有的 T3 图纸\0*.dwg\0",
                "选择外部导出的候选 DWG 与原图核对",
            ),
            "t3batch" => ("天正 DWG 图纸\0*.dwg\0", "选择要离线转换的 DWG，最多 64 张"),
            "t3copy" => (
                "DWG 交接副本\0*.dwg\0",
                "选择供专业软件打开的交接副本位置，建议与原图同目录",
            ),
            "dwg" if save => ("DWG 图纸 (*.dwg)\0*.dwg\0", "另存为 DWG 副本"),
            "dxf" => ("DXF 图纸 (*.dxf)\0*.dxf\0", "导出可见二维图形"),
            "xlsx" => ("Excel 工作簿 (*.xlsx)\0*.xlsx\0", "导出结果至工作簿"),
            "zip" => ("分图压缩包 (*.zip)\0*.zip\0", "批量分图并压缩"),
            "typroj" => (
                "图阅离线项目 (*.typroj)\0*.typroj\0",
                if save {
                    "项目另存为新文件"
                } else {
                    "选择已有的图阅项目"
                },
            ),
            "tyshare" => (
                "图阅分享包 (*.tyshare)\0*.tyshare\0",
                "原图和标注另存分享包",
            ),
            "pdf" => (
                "PDF 文件 (*.pdf)\0*.pdf\0",
                if save { "导出 PDF" } else { "打开 PDF" },
            ),
            "jpg" => (
                "图片 (*.jpg *.jpeg *.png *.bmp)\0*.jpg;*.jpeg;*.png;*.bmp\0",
                "选择要放置的照片",
            ),
            "xref" => ("CAD 图纸\0*.dwg;*.dxf\0", "手动指定本地参照图纸"),
            "csv" => ("CSV 表格 (*.csv)\0*.csv\0", "导出测量统计"),
            "png" => ("PNG 图片 (*.png)\0*.png\0", "导出当前视图"),
            _ => (
                "图纸、PDF、图阅项目和分享包\0*.dwg;*.dxf;*.bin;*.octet-stream;*.pdf;*.tyshare;*.typroj;summary.json;entities.jsonl;proxies.jsonl\0DWG 图纸\0*.dwg\0DXF 图纸\0*.dxf\0矢量 PDF\0*.pdf\0图阅分享包\0*.tyshare\0解析结果\0summary.json;entities.jsonl;proxies.jsonl\0",
                "打开图纸（可多选）",
            ),
        };
        let filter = wide(filter);
        let title = wide(title);
        let extension = wide(if matches!(ext, "t3copy" | "t3result" | "t3batch") {
            "dwg"
        } else {
            ext
        });
        let mut buf = vec![0u16; 65535];
        let init = wide(suggest);
        if init.len() < buf.len() {
            buf[..init.len()].copy_from_slice(&init);
        }
        let mut of: OPENFILENAMEW = zeroed();
        of.lStructSize = size_of::<OPENFILENAMEW>() as u32;
        of.hwndOwner = hwnd;
        of.lpstrFilter = filter.as_ptr();
        of.nFilterIndex = 1;
        of.lpstrFile = buf.as_mut_ptr();
        of.nMaxFile = buf.len() as u32;
        of.lpstrTitle = title.as_ptr();
        of.lpstrDefExt = extension.as_ptr();
        of.Flags = OFN_PATHMUSTEXIST
            | OFN_NOCHANGEDIR
            | OFN_EXPLORER
            | OFN_HIDEREADONLY
            | OFN_DONTADDTORECENT
            | if save {
                OFN_OVERWRITEPROMPT
            } else {
                OFN_FILEMUSTEXIST
                    | if matches!(ext, "dwg" | "t3batch") {
                        OFN_ALLOWMULTISELECT
                    } else {
                        0
                    }
            };
        let ok = if save {
            GetSaveFileNameW(&mut of)
        } else {
            GetOpenFileNameW(&mut of)
        };
        if ok == 0 {
            let err = CommDlgExtendedError();
            return if err == 0 {
                Ok(vec![])
            } else {
                Err(format!("打开文件对话框失败 ({err})"))
            };
        }
        let paths = buf
            .split(|&v| v == 0)
            .take_while(|v| !v.is_empty())
            .map(|s| PathBuf::from(OsString::from_wide(s)))
            .collect::<Vec<_>>();
        if paths.len() < 2 {
            return Ok(paths);
        }
        Ok(paths.iter().skip(1).map(|n| paths[0].join(n)).collect())
    }
}
pub fn dropped(drop: HDROP) -> Vec<PathBuf> {
    unsafe {
        let n = DragQueryFileW(drop, u32::MAX, null_mut(), 0);
        let mut out = Vec::new();
        for i in 0..n.min(64) {
            let len = DragQueryFileW(drop, i, null_mut(), 0);
            let mut text = vec![0u16; len as usize + 1];
            if DragQueryFileW(drop, i, text.as_mut_ptr(), len + 1) > 0 {
                out.push(PathBuf::from(OsString::from_wide(&text[..len as usize])));
            }
        }
        DragFinish(drop);
        out
    }
}
pub fn copy_text(hwnd: HWND, s: &str) -> Res<()> {
    unsafe {
        let buf = wide(s);
        let mem = GlobalAlloc(GMEM_MOVEABLE, buf.len() * 2);
        if mem.is_null() {
            return Err("无法分配剪贴板空间。".into());
        }
        let dst = GlobalLock(mem) as *mut u16;
        if dst.is_null() {
            GlobalFree(mem);
            return Err("剪贴板不可用。".into());
        }
        std::ptr::copy_nonoverlapping(buf.as_ptr(), dst, buf.len());
        GlobalUnlock(mem);
        if OpenClipboard(hwnd) == 0 {
            GlobalFree(mem);
            return Err("剪贴板正在使用，请稍后再试。".into());
        }
        let ok = EmptyClipboard() != 0 && !SetClipboardData(13, mem).is_null();
        CloseClipboard();
        if !ok {
            GlobalFree(mem);
            return Err("复制未完成。".into());
        }
        Ok(())
    }
}
pub fn confirm_close(hwnd: HWND, name: &str) -> i32 {
    unsafe {
        MessageBoxW(hwnd,wide(&format!("“{name}”的标注有未保存的更改。\n是否单独保存为 .tycad 文件？\n\n原始图纸不会被修改。")).as_ptr(),wide("图阅 CAD").as_ptr(),MB_YESNOCANCEL|MB_ICONQUESTION)
    }
}
pub fn snapshot(d: &mut Page, view: R, paper: bool, plain: bool) -> Res<Canvas> {
    let z = 2.0f64.min(4800. / view.w.max(view.h)).max(0.5);
    let c = Canvas::create((view.w * z).round() as i32, (view.h * z).round() as i32, z)?;
    let a = r(0., 0., view.w, view.h);
    if d.orbit.active {
        c.clear(if paper { render::PAPER } else { render::NIGHT });
        crate::orbit_draw::draw(&c, d, a, paper, plain, false, false);
        return Ok(c);
    }
    let old = d.sel.take();
    let nearest = d.nearest.take();
    let focus = d.highlighted.take();
    c.clear(if paper { render::PAPER } else { render::NIGHT });
    render::base(&c, d, a, paper, plain);
    render::overlay(&c, d, a, paper, p(-50., -50.), None);
    d.sel = old;
    d.nearest = nearest;
    d.highlighted = focus;
    Ok(c)
}
pub fn print_view(hwnd: HWND, c: &Canvas, title: &str) -> Res<bool> {
    unsafe {
        let mut dlg: PRINTDLGW = zeroed();
        dlg.lStructSize = size_of::<PRINTDLGW>() as u32;
        dlg.hwndOwner = hwnd;
        dlg.nCopies = 1;
        dlg.Flags = PD_RETURNDC | PD_NOPAGENUMS | PD_NOSELECTION | PD_USEDEVMODECOPIESANDCOLLATE;
        let ok = PrintDlgW(&mut dlg);
        if !dlg.hDevMode.is_null() {
            GlobalFree(dlg.hDevMode);
        }
        if !dlg.hDevNames.is_null() {
            GlobalFree(dlg.hDevNames);
        }
        if ok == 0 {
            let err = CommDlgExtendedError();
            return if err == 0 {
                Ok(false)
            } else {
                Err("当前没有可用打印机，或无法打开打印对话框。".into())
            };
        }
        let dc = dlg.hDC;
        if dc.is_null() {
            return Err("无法连接打印机。".into());
        }
        let result = (|| -> Res<bool> {
            let title = wide(title);
            let mut info: DOCINFOW = zeroed();
            info.cbSize = size_of::<DOCINFOW>() as i32;
            info.lpszDocName = title.as_ptr();
            if StartDocW(dc, &info) <= 0 {
                return Err("打印已取消或无法创建任务。".into());
            }
            if StartPage(dc) <= 0 {
                AbortDoc(dc);
                return Err("无法开始打印。".into());
            }
            let w = GetDeviceCaps(dc, HORZRES as i32);
            let h = GetDeviceCaps(dc, VERTRES as i32);
            let scale = (w as f64 / c.width as f64).min(h as f64 / c.height as f64) * 0.96;
            let (dw, dh) = (
                (c.width as f64 * scale) as i32,
                (c.height as f64 * scale) as i32,
            );
            let mut bitmap: BITMAPINFO = zeroed();
            bitmap.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            bitmap.bmiHeader.biWidth = c.width;
            bitmap.bmiHeader.biHeight = -c.height;
            bitmap.bmiHeader.biBitCount = 32;
            bitmap.bmiHeader.biPlanes = 1;
            c.flush();
            SetStretchBltMode(dc, HALFTONE as i32);
            SetBrushOrgEx(dc, 0, 0, null_mut());
            if StretchDIBits(
                dc,
                (w - dw) / 2,
                (h - dh) / 2,
                dw,
                dh,
                0,
                0,
                c.width,
                c.height,
                c.data,
                &bitmap,
                DIB_RGB_COLORS,
                SRCCOPY,
            ) <= 0
                || EndPage(dc) <= 0
            {
                AbortDoc(dc);
                return Err("打印机未能接收视图。".into());
            }
            if EndDoc(dc) <= 0 {
                return Err("打印未完成。".into());
            }
            Ok(true)
        })();
        DeleteDC(dc);
        result
    }
}
pub fn default_name(s: &str, suffix: &str) -> String {
    let stem = Path::new(s)
        .file_stem()
        .unwrap_or(OsStr::new("图纸"))
        .to_string_lossy()
        .replace(['\\', '/', ':', '<', '>', '?', '*', '"', '|'], "_");
    format!("{stem}{suffix}")
}

pub fn print_canvas(d: &mut Page, view: R, mono: bool, plain: bool) -> Res<Canvas> {
    if d.orbit.active {
        let mut c = snapshot(d, view, true, plain)?;
        c.print_colors(None, mono);
        return Ok(c);
    }
    let saved = d.cam;
    let mut area = r(0., 0., view.w, view.h);
    let reg = d.studio.region.clone();
    let mut cam = saved;
    if let Some(bl) = &reg {
        let dim = bl.bounds.size();
        let f = 1600. / dim.x.max(dim.y).max(1e-12);
        area.w = (dim.x * f).ceil().max(32.);
        area.h = (dim.y * f).ceil().max(32.);
        cam.angle = 0.;
        cam.fit(bl.bounds, area.size(), 1.);
    }
    let z = (4800. / area.w.max(area.h)).clamp(0.25, 4.);
    let mut canvas = Canvas::create((area.w * z).round() as i32, (area.h * z).round() as i32, z)?;
    canvas.clear(0xffffff);
    d.cam = cam;
    render::base(&canvas, d, area, true, plain);
    render::notes(&canvas, d, area, false);
    d.cam = saved;
    let path = reg.map(|reg| {
        reg.points
            .iter()
            .map(|&pt| cam.screen(pt, area.mid()) * z)
            .collect::<Vec<_>>()
    });
    canvas.print_colors(path.as_deref(), mono);
    Ok(canvas)
}
