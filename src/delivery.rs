//! Local review exchange. Archives are read by fixed entry names, never extracted to disk.
use crate::{
    measure::*,
    page::Page,
    reader::{self, Res},
    scene::Scene,
    studio::*,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use rust_xlsxwriter::{Color, Format, FormatAlign, FormatBorder, Workbook, XlsxError};
use std::{
    fs,
    io::{Cursor, Read, Write},
    path::Path,
    sync::Arc,
};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn clean_value(s: &str) -> Res<&str> {
    if s.encode_utf16().count() > 32_767 {
        return Err("存在超过 Excel 单元格长度限制的文字，已取消导出。".into());
    }
    Ok(s)
}
pub fn workbook(report: &Report, path: &Path) -> Res<()> {
    if report.sheets.is_empty() {
        return Err("请先执行提取、识别、测量统计或图纸对比。".into());
    }
    let mut book = Workbook::new();
    let heading = Format::new()
        .set_bold()
        .set_background_color(Color::RGB(0x16394a))
        .set_font_color(Color::White)
        .set_align(FormatAlign::Center)
        .set_align(FormatAlign::VerticalCenter);
    let base = Format::new()
        .set_font_name("Microsoft YaHei")
        .set_font_size(10.)
        .set_align(FormatAlign::VerticalCenter)
        .set_border(FormatBorder::Thin)
        .set_border_color(Color::RGB(0xdde7ec));
    let stripe = base.clone().set_background_color(Color::RGB(0xeff8f6));
    let multi = base.clone().set_text_wrap().set_align(FormatAlign::Center);
    for table in &report.sheets {
        let ws = book.add_worksheet();
        ws.set_name(&table.title).map_err(err)?;
        let offset = usize::from(!table.headers.is_empty());
        let n = table
            .rows
            .iter()
            .map(Vec::len)
            .max()
            .unwrap_or(0)
            .max(table.headers.len());
        if n > 16_384 || table.rows.len() + offset > 1_048_576 {
            return Err("表格超过工作表行列上限，请分区导出。".into());
        }
        let mut widths = vec![9usize; n];
        for (i, title) in table.headers.iter().enumerate() {
            ws.write_string_with_format(0, i as u16, title, &heading)
                .map_err(err)?;
            widths[i] = title.chars().count() * 2 + 4;
        }
        if offset != 0 {
            ws.set_freeze_panes(1, 0).map_err(err)?;
            ws.set_row_height(0, 24).map_err(err)?;
            if !table.rows.is_empty() {
                ws.autofilter(0, 0, table.rows.len() as u32, n.saturating_sub(1) as u16)
                    .map_err(err)?;
            }
        }
        for (i, row) in table.rows.iter().enumerate() {
            let r = (i + offset) as u32;
            let mut lines = 1;
            for (j, v) in row.iter().enumerate() {
                let c = j as u16;
                let f = if i % 2 == 0 { &base } else { &stripe };
                let write: Result<_, XlsxError> = match v {
                    Cell::Text(s) => {
                        let width = s
                            .lines()
                            .map(|l| {
                                l.chars()
                                    .map(|ch| if ch.is_ascii() { 1 } else { 2 })
                                    .sum::<usize>()
                            })
                            .max()
                            .unwrap_or(1);
                        widths[j] = widths[j].max(width.min(68) + 3);
                        lines = lines.max(s.lines().count());
                        ws.write_string_with_format(
                            r,
                            c,
                            clean_value(s)?,
                            if s.contains('\n') { &multi } else { f },
                        )
                    }
                    Cell::Number(x) => {
                        widths[j] = widths[j].max(16);
                        ws.write_number_with_format(r, c, *x, f)
                    }
                    Cell::Empty => ws.write_blank(r, c, f),
                };
                write.map_err(err)?;
            }
            if lines > 1 {
                ws.set_row_height(r, (lines.min(15) * 16 + 6) as f64)
                    .map_err(err)?;
            }
        }
        for &(r0, c0, r1, c1) in &table.merges {
            let s = table.rows[r0][c0].string();
            ws.merge_range(
                (r0 + offset) as u32,
                c0 as u16,
                (r1 + offset) as u32,
                c1 as u16,
                clean_value(&s)?,
                &multi,
            )
            .map_err(err)?;
        }
        for (i, w) in widths.into_iter().enumerate() {
            ws.set_column_width(i as u16, w.clamp(10, 71) as f64)
                .map_err(err)?;
        }
    }
    write_checked(path, &book.save_to_buffer().map_err(err)?, "xlsx")
}
/// Decode only JPEG/PNG/BMP through the configured decoders. Bound dimensions before allocating.
pub(crate) fn photo_image(data: &[u8]) -> Res<image::DynamicImage> {
    let mut rd = image::ImageReader::new(Cursor::new(data))
        .with_guessed_format()
        .map_err(err)?;
    let mut lim = image::Limits::default();
    lim.max_image_width = Some(12000);
    lim.max_image_height = Some(12000);
    lim.max_alloc = Some(192 * 1024 * 1024);
    rd.limits(lim);
    rd.decode().map_err(err)
}
pub fn photo(file: &Path) -> Res<(String, Arc<str>)> {
    if fs::metadata(file).map_err(err)?.len() > 32 * 1024 * 1024 {
        return Err("照片大于 32 MiB，请先缩小。".into());
    }
    let image = photo_image(&fs::read(file).map_err(err)?)?
        .thumbnail(1280, 1024)
        .to_rgb8();
    let mut out = vec![];
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 83)
        .encode_image(&image)
        .map_err(err)?;
    let encoded = STANDARD.encode(out);
    if encoded.len() > 3 * 1024 * 1024 {
        return Err("压缩后的照片过大。".into());
    }
    Ok((
        file.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string(),
        Arc::from(encoded),
    ))
}
pub fn thumbnail(data: &str) -> Res<(u32, u32, Vec<u8>)> {
    let img = photo_image(&STANDARD.decode(data).map_err(err)?)?
        .thumbnail(560, 420)
        .into_rgba8();
    let (w, h) = img.dimensions();
    let mut bgra = img.into_raw();
    for px in bgra.chunks_exact_mut(4) {
        px.swap(0, 2)
    }
    Ok((w, h, bgra))
}
pub fn merge(d: &mut Page, file: &Path) -> Res<usize> {
    let mut other = Journal::default();
    other.load(&d.s, file)?;
    if other.doc.scale.mm != d.scale().mm {
        return Err("两份标注比例不同，请核对后再合并。".into());
    }
    let old = d.journal.doc.marks.len();
    d.journal.update(move |doc| {
        let mut existing = std::collections::HashSet::new();
        for m in &doc.marks {
            existing.insert(reader::sha(&serde_json::to_vec(m).map_err(err)?)?);
        }
        for m in other.doc.marks {
            if existing.insert(reader::sha(&serde_json::to_vec(&m).map_err(err)?)?) {
                doc.marks.push(m)
            }
        }
        for name in other.doc.groups {
            if !doc.groups.contains(&name) {
                doc.groups.push(name)
            }
        }
        for (name, cam) in other.doc.views {
            if doc.views.iter().any(|v| v.0 == name && v.1 == cam) {
                continue;
            }
            let mut key = name.clone();
            let mut i = 2;
            while doc.views.iter().any(|v| v.0 == key) {
                key = format!("{name} ({i})");
                i += 1
            }
            doc.views.push((key, cam));
        }
        Ok(())
    })?;
    d.pane(crate::page::Pane::History);
    Ok(d.journal.doc.marks.len() - old)
}
pub fn bundle(d: &Page, path: &Path) -> Res<()> {
    if !crate::mcp::is_drawing(&d.s.src) || d.s.space.is_some() || d.studio.editor.changed() {
        return Err("请对未编辑的 DWG/DXF 原图生成分享包。工作副本请先导出并重新打开。".into());
    }
    d.journal.doc.validate()?;
    if fs::metadata(&d.s.src).map_err(err)?.len() > 512 * 1024 * 1024 {
        return Err("分享包限 512 MiB 以内的原图。".into());
    }
    let bytes = fs::read(&d.s.src).map_err(err)?;
    if reader::sha(&bytes)? != d.s.hash {
        return Err("磁盘原图已变化，不能与当前标注一起打包。".into());
    }
    let ext =
        d.s.src
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
    let manifest=serde_json::to_vec(&serde_json::json!({"version":1,"file":d.s.name,"ext":ext,"sha256":d.s.hash,"review":d.journal.doc})).map_err(err)?;
    if manifest.len() > 64 * 1024 * 1024 {
        return Err("分享包内的标注超过 64 MiB。".into());
    }
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    zip.start_file("review.json", opts).map_err(err)?;
    zip.write_all(&manifest).map_err(err)?;
    zip.start_file(format!("drawing.{ext}"), opts)
        .map_err(err)?;
    zip.write_all(&bytes).map_err(err)?;
    write_checked(path, &zip.finish().map_err(err)?.into_inner(), "tyshare")
}
pub(crate) fn entry(zip: &mut ZipArchive<fs::File>, key: &str, max: u64) -> Res<Vec<u8>> {
    let f = zip.by_name(key).map_err(err)?;
    if f.size() > max {
        return Err("分享包内容过大。".into());
    }
    let mut bytes = vec![];
    f.take(max + 1).read_to_end(&mut bytes).map_err(err)?;
    if bytes.len() as u64 > max {
        return Err("解压内容超过限制。".into());
    }
    Ok(bytes)
}
pub fn read_bundle(path: &Path) -> Res<Scene> {
    read_bundle_at(path, None, None)
}
pub fn bundle_layout(path: &Path, expected: &str, space: &str) -> Res<Scene> {
    read_bundle_at(path, Some(expected), Some(space))
}
fn read_bundle_at(path: &Path, expected: Option<&str>, space: Option<&str>) -> Res<Scene> {
    let file = fs::File::open(path).map_err(err)?;
    if file.metadata().map_err(err)?.len() > 600 * 1024 * 1024 {
        return Err("分享包文件过大。".into());
    }
    let mut zip = ZipArchive::new(file).map_err(err)?;
    if zip.len() != 2 {
        return Err("只接受包含一张原图与一份标注的图阅分享包。".into());
    }
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&entry(&mut zip, "review.json", 64 * 1024 * 1024)?).map_err(err)?;
    let doc: Review = serde_json::from_value(manifest["review"].take()).map_err(err)?;
    doc.validate()?;
    let ext = manifest["ext"].as_str().ok_or("分享包缺少格式。")?;
    if !matches!(ext, "dwg" | "dxf") || manifest["version"] != 1 {
        return Err("分享包版本或格式不正确。".into());
    }
    let bytes = entry(&mut zip, &format!("drawing.{ext}"), 512 * 1024 * 1024)?;
    let hash = manifest["sha256"].as_str().ok_or("分享包缺少来源指纹。")?;
    if expected.is_some_and(|v| v != hash) {
        return Err("分享包原图已变化，请重新打开。".into());
    }
    let mut s = reader::from_bytes(path, ext, bytes, Some(hash), space)?;
    if space.is_some() {
        return Ok(s);
    }
    let name = manifest["file"].as_str().unwrap_or("图纸");
    s.name = format!(
        "{} · 分享",
        Path::new(name)
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
    );
    s.attached = Some(doc);
    Ok(s)
}
