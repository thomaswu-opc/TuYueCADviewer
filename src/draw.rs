//! The only surface used by the GUI and by the off-screen regression renderer.
//! Screen coordinates are DIPs. Model coordinates remain f64 until the last transform.
use crate::{geo::*, reader::Res};
use std::{cell::RefCell, collections::HashMap, ffi::c_void, path::Path, ptr::null_mut};
use windows_sys::Win32::Graphics::{Gdi::*, GdiPlus::*};

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
pub fn rgb(c: u32) -> u32 {
    if c <= 0xffffff { c | 0xff000000 } else { c }
}
#[derive(Default, Clone, Copy, PartialEq, Debug)]
pub struct R {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}
pub fn r(x: f64, y: f64, w: f64, h: f64) -> R {
    R { x, y, w, h }
}
impl R {
    pub fn size(self) -> Pt {
        p(self.w, self.h)
    }
    pub fn end(self) -> f64 {
        self.x + self.w
    }
    pub fn base(self) -> f64 {
        self.y + self.h
    }
    pub fn mid(self) -> Pt {
        p(self.x + self.w * 0.5, self.y + self.h * 0.5)
    }
    pub fn inset(self, d: f64) -> R {
        r(self.x + d, self.y + d, self.w - 2. * d, self.h - 2. * d)
    }
    pub fn inside(self, q: Pt) -> bool {
        q.x >= self.x && q.y >= self.y && q.x < self.end() && q.y < self.base()
    }
    fn raw(self) -> RectF {
        RectF {
            X: self.x as f32,
            Y: self.y as f32,
            Width: self.w as f32,
            Height: self.h as f32,
        }
    }
}
pub struct GdiPlus(usize);
impl GdiPlus {
    pub fn init() -> Res<Self> {
        unsafe {
            let mut token = 0;
            let init = GdiplusStartupInput {
                GdiplusVersion: 1,
                DebugEventCallback: 0,
                SuppressBackgroundThread: 0,
                SuppressExternalCodecs: 1,
            };
            if GdiplusStartup(&mut token, &init, null_mut()) != 0 {
                return Err("无法初始化 Windows 绘图组件。".into());
            }
            Result::Ok(Self(token))
        }
    }
}
impl Drop for GdiPlus {
    fn drop(&mut self) {
        unsafe { GdiplusShutdown(self.0) }
    }
}
fn dot(q: Pt) -> PointF {
    PointF {
        X: q.x.clamp(-8e6, 8e6) as f32,
        Y: q.y.clamp(-8e6, 8e6) as f32,
    }
}
pub struct Canvas {
    pub dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    pub(crate) data: *mut c_void,
    g: *mut GpGraphics,
    pub width: i32,
    pub height: i32,
    pub dpi: f64,
    family: *mut GpFontFamily,
    fmt: *mut GpStringFormat,
    pens: RefCell<HashMap<(u32, i32, bool), *mut GpPen>>,
    brushes: RefCell<HashMap<u32, *mut GpSolidFill>>,
    fonts: RefCell<HashMap<(i32, bool, usize), *mut GpFont>>,
    cad_family: std::cell::Cell<*mut GpFontFamily>,
    cad_families: RefCell<HashMap<String, *mut GpFontFamily>>,
}
impl Canvas {
    pub fn create(width: i32, height: i32, dpi: f64) -> Res<Self> {
        unsafe {
            if width <= 0 || height <= 0 || width as i64 * height as i64 > 70_000_000 {
                return Err("画布尺寸不正确。".into());
            }
            let dc = CreateCompatibleDC(null_mut());
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = width;
            info.bmiHeader.biHeight = -height;
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            info.bmiHeader.biCompression = BI_RGB;
            let mut data = null_mut();
            let bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut data, null_mut(), 0);
            if bmp.is_null() || data.is_null() {
                DeleteDC(dc);
                return Err("无法分配绘图缓冲区。".into());
            }
            let old = SelectObject(dc, bmp);
            let mut g = null_mut();
            if GdipCreateFromHDC(dc, &mut g) != 0 {
                SelectObject(dc, old);
                DeleteObject(bmp);
                DeleteDC(dc);
                return Err("无法创建绘图环境。".into());
            }
            GdipSetPageUnit(g, UnitPixel);
            GdipScaleWorldTransform(g, dpi as f32, dpi as f32, MatrixOrderAppend);
            GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
            GdipSetTextRenderingHint(g, TextRenderingHintAntiAliasGridFit);
            let mut family = null_mut();
            for font in [
                "Microsoft YaHei UI",
                "Microsoft YaHei",
                "SimSun",
                "Segoe UI",
            ] {
                if GdipCreateFontFamilyFromName(wide(font).as_ptr(), null_mut(), &mut family) == 0 {
                    break;
                }
            }
            if family.is_null() {
                GdipGetGenericFontFamilySansSerif(&mut family);
            }
            let mut fmt = null_mut();
            GdipCreateStringFormat(StringFormatFlagsNoWrap, 0, &mut fmt);
            GdipSetStringFormatLineAlign(fmt, StringAlignmentCenter);
            GdipSetStringFormatTrimming(fmt, StringTrimmingEllipsisCharacter);
            Result::Ok(Self {
                dc,
                bmp,
                old,
                data,
                g,
                width,
                height,
                dpi,
                family,
                fmt,
                pens: Default::default(),
                brushes: Default::default(),
                fonts: Default::default(),
                cad_family: Default::default(),
                cad_families: Default::default(),
            })
        }
    }
    pub fn size(&self) -> Pt {
        p(self.width as f64 / self.dpi, self.height as f64 / self.dpi)
    }
    fn brush(&self, ink: u32) -> *mut GpBrush {
        unsafe {
            let c = rgb(ink);
            let mut map = self.brushes.borrow_mut();
            if map.len() > 3072 {
                for v in map.drain().map(|(_, v)| v) {
                    GdipDeleteBrush(v as _);
                }
            }
            (*map.entry(c).or_insert_with(|| {
                let mut brush = null_mut();
                GdipCreateSolidFill(c, &mut brush);
                brush
            })) as *mut GpBrush
        }
    }
    fn pen(&self, ink: u32, width: f64, dash: bool) -> *mut GpPen {
        unsafe {
            let key = (rgb(ink), (width * 100.).round() as i32, dash);
            let mut map = self.pens.borrow_mut();
            if map.len() > 4096 {
                for v in map.drain().map(|(_, v)| v) {
                    GdipDeletePen(v);
                }
            }
            *map.entry(key).or_insert_with(|| {
                let mut pen = null_mut();
                GdipCreatePen1(key.0, width as f32, UnitPixel, &mut pen);
                GdipSetPenLineJoin(pen, LineJoinRound);
                if width > 1.1 {
                    GdipSetPenStartCap(pen, LineCapRound);
                    GdipSetPenEndCap(pen, LineCapRound);
                }
                if dash {
                    GdipSetPenDashStyle(pen, DashStyleDash);
                }
                pen
            })
        }
    }
    fn font(&self, size: f64, bold: bool) -> *mut GpFont {
        unsafe {
            let mut fonts = self.fonts.borrow_mut();
            if fonts.len() > 320 {
                for f in fonts.drain().map(|(_, v)| v) {
                    GdipDeleteFont(f);
                }
            }
            let family = if self.cad_family.get().is_null() {
                self.family
            } else {
                self.cad_family.get()
            };
            *fonts
                .entry(((size * 4.).round() as i32, bold, family as usize))
                .or_insert_with(|| {
                    let mut f = null_mut();
                    GdipCreateFont(
                        family,
                        size.clamp(1., 1000.) as f32,
                        if bold { 1 } else { 0 },
                        UnitPixel,
                        &mut f,
                    );
                    if f.is_null() && family != self.family {
                        GdipCreateFont(
                            self.family,
                            size.clamp(1., 1000.) as f32,
                            0,
                            UnitPixel,
                            &mut f,
                        );
                    }
                    f
                })
        }
    }
    pub fn clear(&self, color: u32) {
        unsafe {
            GdipGraphicsClear(self.g, rgb(color));
        }
    }
    pub fn flush(&self) {
        unsafe {
            GdipFlush(self.g, FlushIntentionSync);
            GdiFlush();
        }
    }
    pub fn blit(&self, to: HDC) {
        self.flush();
        unsafe {
            BitBlt(to, 0, 0, self.width, self.height, self.dc, 0, 0, SRCCOPY);
        }
    }
    pub fn copy(&self, src: &Canvas) {
        self.flush();
        src.blit(self.dc);
    }
    pub fn state(&self) -> u32 {
        let mut id = 0;
        unsafe {
            GdipSaveGraphics(self.g, &mut id);
        }
        id
    }
    pub fn restore(&self, state: u32) {
        unsafe {
            GdipRestoreGraphics(self.g, state);
        }
    }
    pub fn clip(&self, a: R) {
        unsafe {
            GdipSetClipRect(
                self.g,
                a.x as f32,
                a.y as f32,
                a.w as f32,
                a.h as f32,
                CombineModeIntersect,
            );
        }
    }
    pub fn transform(&self, o: Pt, angle: f64, sx: f64, sy: f64) {
        unsafe {
            GdipTranslateWorldTransform(self.g, o.x as f32, o.y as f32, MatrixOrderPrepend);
            if angle != 0. {
                GdipRotateWorldTransform(self.g, angle.to_degrees() as f32, MatrixOrderPrepend);
            }
            if sx != 1. || sy != 1. {
                GdipScaleWorldTransform(self.g, sx as f32, sy as f32, MatrixOrderPrepend);
            }
        }
    }
    pub fn fill(&self, a: R, color: u32) {
        if a.w <= 0. || a.h <= 0. {
            return;
        }
        unsafe {
            GdipFillRectangle(
                self.g,
                self.brush(color),
                a.x as f32,
                a.y as f32,
                a.w as f32,
                a.h as f32,
            );
        }
    }
    pub fn frame(&self, a: R, color: u32, width: f64) {
        unsafe {
            GdipDrawRectangle(
                self.g,
                self.pen(color, width, false),
                a.x as f32,
                a.y as f32,
                a.w as f32,
                a.h as f32,
            );
        }
    }
    pub fn rounded(&self, a: R, radius: f64, fill: u32, border: u32) {
        unsafe {
            if a.w <= 0. || a.h <= 0. {
                return;
            }
            let mut path = null_mut();
            GdipCreatePath(FillModeAlternate, &mut path);
            let d = radius.min(a.h / 2.).min(a.w / 2.) * 2.;
            for (x, y, ang) in [
                (a.x, a.y, 180.),
                (a.end() - d, a.y, 270.),
                (a.end() - d, a.base() - d, 0.),
                (a.x, a.base() - d, 90.),
            ] {
                GdipAddPathArc(path, x as f32, y as f32, d as f32, d as f32, ang, 90.);
            }
            GdipClosePathFigure(path);
            if fill != 0 {
                GdipFillPath(self.g, self.brush(fill), path);
            }
            if border != 0 {
                GdipDrawPath(self.g, self.pen(border, 1., false), path);
            }
            GdipDeletePath(path);
        }
    }
    pub fn line(&self, a: Pt, b: Pt, c: u32, w: f64) {
        let (a, b) = (dot(a), dot(b));
        unsafe {
            GdipDrawLine(self.g, self.pen(c, w, false), a.X, a.Y, b.X, b.Y);
        }
    }
    pub fn poly(&self, pts: &[Pt], color: u32, width: f64, dash: bool) {
        if pts.len() < 2 {
            return;
        }
        let q: Vec<_> = pts.iter().copied().map(dot).collect();
        unsafe {
            GdipDrawLines(
                self.g,
                self.pen(color, width, dash),
                q.as_ptr(),
                q.len() as i32,
            );
        }
    }
    pub fn polygon(&self, pts: &[Pt], color: u32) {
        if pts.len() < 3 {
            return;
        }
        let q: Vec<_> = pts.iter().copied().map(dot).collect();
        unsafe {
            GdipFillPolygon(
                self.g,
                self.brush(color),
                q.as_ptr(),
                q.len() as i32,
                FillModeAlternate,
            );
        }
    }
    pub fn path(
        &self,
        lines: &[Vec<Pt>],
        fill: Option<u32>,
        stroke: Option<(u32, f64)>,
        hatch: Option<(f64, f64, u32)>,
    ) {
        unsafe {
            let mut path = null_mut();
            GdipCreatePath(FillModeAlternate, &mut path);
            let mut area = Bounds::default();
            for line in lines {
                if line.len() < 2 {
                    continue;
                }
                let q: Vec<_> = line.iter().copied().map(dot).collect();
                GdipStartPathFigure(path);
                GdipAddPathLine2(path, q.as_ptr(), q.len() as i32);
                if hatch.is_some() {
                    for &pt in line {
                        area.extend(pt)
                    }
                }
            }
            if let Some(c) = fill {
                GdipFillPath(self.g, self.brush(c), path);
            }
            if let Some((angle, spacing, ink)) = hatch
                && area.valid()
                && spacing > 2.5
            {
                let state = self.state();
                GdipSetClipPath(self.g, path, CombineModeIntersect);
                let d = area.size().len().min(5000.);
                let u = Pt::polar(angle, 1.);
                let v = u.perp();
                let n = (d / spacing).ceil().min(260.) as i32;
                for i in -n..=n {
                    let mid = area.center() + v * (i as f64 * spacing);
                    self.line(mid - u * d, mid + u * d, ink, 0.65);
                }
                self.restore(state);
            }
            if let Some((ink, w)) = stroke {
                GdipDrawPath(self.g, self.pen(ink, w, false), path);
            }
            GdipDeletePath(path);
        }
    }
    pub fn dot(&self, c: Pt, rad: f64, fill: u32) {
        unsafe {
            GdipFillEllipse(
                self.g,
                self.brush(fill),
                (c.x - rad) as f32,
                (c.y - rad) as f32,
                (2. * rad) as f32,
                (2. * rad) as f32,
            );
        }
    }
    pub fn ring(&self, c: Pt, rad: f64, ink: u32, w: f64) {
        self.arc(c, rad, 0., 360., ink, w);
    }
    pub fn arc(&self, c: Pt, rad: f64, start: f64, sweep: f64, ink: u32, w: f64) {
        unsafe {
            GdipDrawArc(
                self.g,
                self.pen(ink, w, false),
                (c.x - rad) as f32,
                (c.y - rad) as f32,
                (rad * 2.) as f32,
                (rad * 2.) as f32,
                start as f32,
                sweep as f32,
            );
        }
    }
    pub fn text(&self, s: &str, a: R, size: f64, c: u32, bold: bool, align: i32) {
        if s.is_empty() || a.w < 2. || a.h < 1. {
            return;
        }
        let u: Vec<u16> = s.encode_utf16().take(4096).collect();
        unsafe {
            GdipSetStringFormatAlign(self.fmt, align);
            GdipDrawString(
                self.g,
                u.as_ptr(),
                u.len() as i32,
                self.font(size, bold),
                &a.raw(),
                self.fmt,
                self.brush(c),
            );
        }
    }
    pub fn left(&self, s: &str, a: R, size: f64, c: u32) {
        self.text(s, a, size, c, false, 0)
    }
    pub fn center(&self, s: &str, a: R, size: f64, c: u32) {
        self.text(s, a, size, c, false, 1)
    }
    pub fn right(&self, s: &str, a: R, size: f64, c: u32) {
        self.text(s, a, size, c, false, 2)
    }
    pub fn string_width(&self, s: &str, size: f64, bold: bool) -> f64 {
        let u: Vec<u16> = s.encode_utf16().take(4096).collect();
        let mut rect = r(0., 0., 0., 0.).raw();
        unsafe {
            GdipSetStringFormatAlign(self.fmt, 0);
            GdipMeasureString(
                self.g,
                u.as_ptr(),
                u.len() as i32,
                self.font(size, bold),
                &r(0., 0., 50000., 2000.).raw(),
                self.fmt,
                &mut rect,
                null_mut(),
                null_mut(),
            );
        }
        rect.Width as f64
    }
    pub fn png(&self, path: &Path) -> Res<()> {
        crate::measure::write_checked(path, &self.png_bytes()?, "png")
    }
    pub fn rgb_bytes(&self) -> Vec<u8> {
        self.flush();
        let data = unsafe {
            std::slice::from_raw_parts(
                self.data.cast::<u8>(),
                self.width as usize * self.height as usize * 4,
            )
        };
        let mut result = Vec::with_capacity(data.len() / 4 * 3);
        for px in data.chunks_exact(4) {
            result.extend_from_slice(&[px[2], px[1], px[0]])
        }
        result
    }
    pub fn place_bgra(&self, rgba: &[u8], w: u32, h: u32, b: R) {
        if w == 0 || h == 0 || rgba.len() != w as usize * h as usize * 4 {
            return;
        }
        unsafe {
            let mut bitmap = std::ptr::null_mut();
            if GdipCreateBitmapFromScan0(
                w as i32,
                h as i32,
                (w * 4) as i32,
                0x26200A,
                rgba.as_ptr().cast_mut(),
                &mut bitmap,
            ) == 0
            {
                GdipDrawImageRect(
                    self.g,
                    bitmap.cast(),
                    b.x as f32,
                    b.y as f32,
                    b.w as f32,
                    b.h as f32,
                );
                GdipDisposeImage(bitmap.cast());
            }
        }
    }
    pub fn png_bytes(&self) -> Res<Vec<u8>> {
        self.flush();
        let mut raw = Vec::with_capacity(self.width as usize * self.height as usize * 3);
        let bgra = unsafe {
            std::slice::from_raw_parts(
                self.data.cast::<u8>(),
                self.width as usize * self.height as usize * 4,
            )
        };
        for px in bgra.chunks_exact(4) {
            raw.extend_from_slice(&[px[2], px[1], px[0]])
        }
        let mut out = Vec::new();
        {
            let mut e = png::Encoder::new(&mut out, self.width as u32, self.height as u32);
            e.set_color(png::ColorType::Rgb);
            e.set_depth(png::BitDepth::Eight);
            let mut w = e.write_header().map_err(|e| e.to_string())?;
            w.write_image_data(&raw).map_err(|e| e.to_string())?;
            w.finish().map_err(|e| e.to_string())?;
        }
        Result::Ok(out)
    }
}
impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            for (_, p) in self.pens.get_mut().drain() {
                GdipDeletePen(p);
            }
            for (_, b) in self.brushes.get_mut().drain() {
                GdipDeleteBrush(b as _);
            }
            for (_, f) in self.fonts.get_mut().drain() {
                GdipDeleteFont(f);
            }
            GdipDeleteStringFormat(self.fmt);
            for (_, family) in self.cad_families.get_mut().drain() {
                if !family.is_null() {
                    GdipDeleteFontFamily(family);
                }
            }
            GdipDeleteFontFamily(self.family);
            GdipDeleteGraphics(self.g);
            SelectObject(self.dc, self.old);
            DeleteObject(self.bmp);
            DeleteDC(self.dc);
        }
    }
}

impl Canvas {
    pub fn print_colors(&mut self, crop: Option<&[Pt]>, mono: bool) {
        self.flush();
        // DIB storage belongs to this exclusive Canvas and is a top-down BGRA surface.
        let data = unsafe {
            std::slice::from_raw_parts_mut(
                self.data.cast::<u8>(),
                self.width as usize * self.height as usize * 4,
            )
        };
        if let Some(poly) = crop {
            crate::pdf_io::trim_raster::<4>(data, self.width as usize, poly);
        }
        for px in data.chunks_exact_mut(4) {
            let is_bg = px[..3] == [0xf9, 0xfb, 0xfa];
            if is_bg || (mono && px[..3].iter().all(|&c| c >= 235)) {
                px[..3].fill(255);
            } else if mono {
                px[..3].fill(0);
            }
        }
    }
}

impl Canvas {
    pub fn affine_picture(&self, img: &crate::raster::Picture, points: [Pt; 3]) {
        if img.width == 0 || img.height == 0 || points.iter().any(|q| !q.valid()) {
            return;
        }
        let dest = points.map(|q| PointF {
            X: q.x as f32,
            Y: q.y as f32,
        });
        unsafe {
            let mut bitmap = std::ptr::null_mut();
            if GdipCreateBitmapFromScan0(
                img.width as i32,
                img.height as i32,
                (img.width * 4) as i32,
                0x26200A,
                img.pixels.as_ptr().cast_mut(),
                &mut bitmap,
            ) == 0
            {
                GdipDrawImagePoints(self.g, bitmap.cast(), dest.as_ptr(), 3);
                GdipDisposeImage(bitmap.cast());
            }
        }
    }
}

fn system_family(name: &str) -> *mut GpFontFamily {
    let mut family = null_mut();
    if name.trim().is_empty() || name.len() > 256 || name.contains(['\\', '/', ':', '\0']) {
        return family;
    }
    unsafe {
        if GdipCreateFontFamilyFromName(wide(name).as_ptr(), null_mut(), &mut family) != 0 {
            return null_mut();
        }
    }
    family
}
pub fn installed(name: &str) -> bool {
    let f = system_family(name);
    if f.is_null() {
        return false;
    }
    unsafe {
        GdipDeleteFontFamily(f);
    }
    true
}
impl Canvas {
    pub fn text_family(&self, name: &str) {
        if name.is_empty() {
            self.cad_family.set(null_mut());
            return;
        }
        let mut map = self.cad_families.borrow_mut();
        if map.len() >= 128 && !map.contains_key(name) {
            self.cad_family.set(null_mut());
            return;
        }
        if let Some(&f) = map.get(name) {
            self.cad_family.set(f);
            return;
        }
        let f = system_family(name);
        map.insert(name.to_owned(), f);
        self.cad_family.set(f)
    }
}
