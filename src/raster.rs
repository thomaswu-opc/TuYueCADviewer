//! Passive picture previews only. Never instantiate OLE applications, follow
//! hyperlinks, or open the path in an IMAGE record.
use crate::{draw::Canvas, geo::*, page::Page, reader::Res, scene::*, studio::*};
use acadrust::entities::OlePresentation;
use std::{fs, path::Path, sync::Arc};

#[derive(Debug)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}
pub fn picture(mut img: image::DynamicImage) -> Arc<Picture> {
    if img.width().max(img.height()) > 4096 {
        img = img.thumbnail(4096, 4096)
    }
    let out = img.into_rgba8();
    let (width, height) = out.dimensions();
    let mut bgra = out.into_raw();
    for px in bgra.chunks_exact_mut(4) {
        px.swap(0, 2)
    }
    Arc::new(Picture {
        width,
        height,
        pixels: bgra,
    })
}
pub fn from_bytes(bytes: &[u8]) -> Res<Arc<Picture>> {
    if bytes.len() > 48 * 1024 * 1024 {
        return Err("影像原文件超过 48 MiB。".into());
    }
    crate::delivery::photo_image(bytes).map(picture)
}
fn dib_file(bytes: Vec<u8>) -> Option<Vec<u8>> {
    // Wrap a common Windows DIB with a BITMAPFILEHEADER for the bounded decoder.
    let info = u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?) as usize;
    if !matches!(info, 40 | 52 | 56 | 108 | 124)
        || bytes.len() < info
        || bytes.len() > 48 * 1024 * 1024
    {
        return None;
    }
    let depth = u16::from_le_bytes(bytes[14..16].try_into().ok()?);
    let codec = u32::from_le_bytes(bytes[16..20].try_into().ok()?);
    let count = u32::from_le_bytes(bytes[32..36].try_into().ok()?) as usize;
    if count > 65536 {
        return None;
    }
    let palette = if count == 0 && depth <= 8 {
        1usize << depth
    } else {
        count
    };
    let offset = info + palette * 4 + if info == 40 && codec == 3 { 12 } else { 0 };
    if offset >= bytes.len() {
        return None;
    }
    let mut bmp = b"BM".to_vec();
    bmp.extend_from_slice(&((14 + bytes.len()) as u32).to_le_bytes());
    bmp.extend_from_slice(&[0; 4]);
    bmp.extend_from_slice(&((14 + offset) as u32).to_le_bytes());
    bmp.extend_from_slice(&bytes);
    Some(bmp)
}
pub fn ole(frame: &acadrust::entities::Ole2Frame) -> Option<Arc<Picture>> {
    let data = match frame.presentation()? {
        OlePresentation::Dib(bytes) => dib_file(bytes)?,
        OlePresentation::Raster(bytes) => bytes,
        OlePresentation::Wmf(_) | OlePresentation::Emf(_) => return None,
    };
    from_bytes(&data).ok()
}
pub fn shape(
    m: &Meta,
    kind: &str,
    quad: [Pt; 4],
    raster: Option<Arc<Picture>>,
    name: String,
) -> Shape {
    let mut it = Shape::path(m, kind, Track::new(quad.into(), true));
    it.raster = raster;
    it.image_name = name;
    it.approx = true;
    it
}
impl Shape {
    pub fn picture_frame(&self) -> bool {
        matches!(self.kind.as_str(), "IMAGE" | "OLE2FRAME" | "PDF_IMAGE")
    }
    pub fn draw_picture(&self, c: &Canvas, cam: Cam, mid: Pt) {
        if let Some(img) = &self.raster
            && let Some(t) = self.paths.first()
            && t.knots.len() == 4
        {
            let dest = [3, 2, 0].map(|i| cam.screen(t.knots[i].pt, mid));
            c.affine_picture(img, dest);
        }
    }
}
impl Page {
    pub fn picture_list(&mut self) {
        let mut rep = Report::new("影像与嵌入对象", "点选定位，外链图片可手动指定或重新指定");
        let mut sheet = Sheet::new(
            "图像",
            &["图元", "类型", "图层", "来源", "状态", "预览宽", "预览高"],
        );
        for (i, s) in self.s.items.iter().enumerate() {
            if !s.picture_frame() || s.suppressed {
                continue;
            }
            let state = if s.raster.is_some() {
                "已显示预览"
            } else {
                "仅有范围"
            };
            let (w, h) = s
                .raster
                .as_ref()
                .map_or((0, 0), |r| (r.width as usize, r.height as usize));
            rep.row(
                format!("{}  ·  {}  #{}", s.name(), state, s.short_id()),
                &s.image_name,
                Jump::Shape(i),
            );
            if s.kind == "IMAGE" {
                rep.row(
                    "手动指定本地图片",
                    "以 PNG、JPEG 或 BMP 映射到原位置",
                    Jump::Command(Cmd::BindImage(i)),
                );
            }
            sheet.push(vec![
                (&s.meta.id).into(),
                (&s.kind).into(),
                (&self.s.layers[s.meta.layer].name).into(),
                (&s.image_name).into(),
                state.into(),
                w.into(),
                h.into(),
            ]);
        }
        if sheet.rows.is_empty() {
            rep.row(
                "未记录图片或嵌入对象",
                "可用批注菜单添加现场照片",
                Jump::None,
            )
        }
        rep.table(sheet);
        self.report(rep)
    }
    pub fn bind_picture(&mut self, i: usize, src: &Path) -> Res<()> {
        let it = self.s.items.get(i).ok_or("影像引用已经失效。")?;
        if it.suppressed || it.kind != "IMAGE" || self.uneditable(it) {
            return Err("该对象不支持指定图片或所在图层已锁定。".into());
        }
        if fs::metadata(src).map_err(|e| e.to_string())?.len() > 48 * 1024 * 1024 {
            return Err("请选择 48 MiB 以内的图片。".into());
        }
        let bitmap = from_bytes(&fs::read(src).map_err(|e| e.to_string())?)?;
        if self
            .s
            .items
            .iter()
            .filter_map(|s| s.raster.as_ref())
            .map(|t| t.pixels.len())
            .sum::<usize>()
            + bitmap.pixels.len()
            > 256 * 1024 * 1024
        {
            return Err("单图影像预览超过 256 MiB。".into());
        }
        let mut copy = it.clone();
        copy.raster = Some(bitmap);
        copy.image_name = src.file_name().unwrap_or_default().to_string_lossy().into();
        self.apply_edit(vec![(i, copy)], vec![])?;
        self.picture_list();
        Ok(())
    }
}
