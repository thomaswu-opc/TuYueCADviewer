//! PDF pages use their own paper coordinates. World scale must be calibrated by the user.
//! The import reads drawing operators only. No embedded file, action, URI or script is executed.
use crate::{
    draw::{Canvas, r},
    geo::*,
    measure::write_checked,
    page::Page,
    reader::{self, Res},
    render,
    scene::*,
    studio::Region,
};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, content::Content, dictionary};
use std::{collections::HashSet, fmt::Write as _, fs, path::Path};
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

#[derive(Clone, Copy)]
struct Matrix {
    u: Pt,
    v: Pt,
    o: Pt,
}
impl Matrix {
    fn id() -> Self {
        Self {
            u: p(1., 0.),
            v: p(0., 1.),
            o: Pt::default(),
        }
    }
    fn vec(self, q: Pt) -> Pt {
        self.u * q.x + self.v * q.y
    }
    fn at(self, q: Pt) -> Pt {
        self.o + self.vec(q)
    }
    fn then(self, other: Self) -> Self {
        Self {
            u: self.vec(other.u),
            v: self.vec(other.v),
            o: self.at(other.o),
        }
    }
    fn matrix(a: &[Object]) -> Option<Self> {
        Some(Self {
            u: point(a, 0)?,
            v: point(a, 2)?,
            o: point(a, 4)?,
        })
    }
}
fn number(a: &[Object], i: usize) -> Option<f64> {
    a.get(i)?
        .as_float()
        .ok()
        .map(f64::from)
        .filter(|x| x.is_finite())
}
fn point(a: &[Object], i: usize) -> Option<Pt> {
    Some(p(number(a, i)?, number(a, i + 1)?))
}
fn resolve<'a>(doc: &'a Document, o: &'a Object) -> Option<&'a Object> {
    if let Ok(id) = o.as_reference() {
        doc.get_object(id).ok()
    } else {
        Some(o)
    }
}
fn inherited<'a>(doc: &'a Document, mut id: ObjectId, key: &[u8]) -> Option<&'a Object> {
    for _ in 0..40 {
        let dict = doc.get_object(id).ok()?.as_dict().ok()?;
        if let Ok(value) = dict.get(key) {
            return resolve(doc, value);
        }
        id = dict.get(b"Parent").ok()?.as_reference().ok()?;
    }
    None
}
fn resource<'a>(
    doc: &'a Document,
    dict: Option<&'a Dictionary>,
    family: &[u8],
    name: &[u8],
) -> Option<&'a Object> {
    let d = resolve(doc, dict?.get(family).ok()?)?.as_dict().ok()?;
    resolve(doc, d.get(name).ok()?)
}
#[derive(Clone)]
struct State {
    ctm: Matrix,
    pen: u32,
    fill: u32,
    width: f64,
    tm: Matrix,
    line: Matrix,
    font: Vec<u8>,
    size: f64,
    leading: f64,
    space: f64,
    hscale: f64,
    render: i64,
    rise: f64,
}
impl State {
    fn new(ctm: Matrix) -> Self {
        Self {
            ctm,
            pen: 0,
            fill: 0,
            width: 0.,
            tm: Matrix::id(),
            line: Matrix::id(),
            font: vec![],
            size: 12.,
            leading: 0.,
            space: 0.,
            hscale: 1.,
            render: 0,
            rise: 0.,
        }
    }
    fn new_line(&mut self, x: f64, y: f64) {
        self.line.o = self.line.at(p(x, y));
        self.tm = self.line;
    }
}
struct Parser<'a> {
    doc: &'a Document,
    scene: &'a mut Scene,
    serial: usize,
    ops: usize,
    images: usize,
    unsupported: usize,
    bad_text: usize,
    active: HashSet<ObjectId>,
}
impl Parser<'_> {
    fn meta(&mut self, color: u32, text: bool) -> Meta {
        self.serial += 1;
        Meta {
            id: format!("PDF-{:X}", self.serial),
            layer: usize::from(text),
            color,
            ..Default::default()
        }
    }
    fn text(&mut self, st: &mut State, res: Option<&Dictionary>, a: &[Object]) -> Res<()> {
        let font = resource(self.doc, res, b"Font", &st.font).and_then(|v| v.as_dict().ok());
        let encoding = font.and_then(|v| v.get_font_encoding(self.doc).ok());
        let mut label = String::new();
        let mut advance = 0.;
        for obj in a {
            if let Ok(bytes) = obj.as_str() {
                let decoded = encoding
                    .as_ref()
                    .and_then(|e| Document::decode_text(e, bytes).ok())
                    .or_else(|| std::str::from_utf8(bytes).ok().map(str::to_owned));
                let Some(text) = decoded else {
                    self.bad_text += 1;
                    continue;
                };
                if label.len() + text.len() > 64 * 1024 {
                    return Err("PDF 文字对象过长。".into());
                }
                advance += text
                    .chars()
                    .map(|c| if c.is_ascii() { 0.54 } else { 1. })
                    .sum::<f64>()
                    * st.size
                    + st.space * text.chars().count() as f64;
                label.push_str(&text);
            } else if let Ok(n) = obj.as_float() {
                advance -= n as f64 * st.size / 1000.;
                if n < -300. {
                    label.push(' ')
                }
            }
        }
        let mat = st.ctm.then(st.tm);
        let h = st.size.abs() * mat.v.len();
        if !matches!(st.render, 3 | 7) && !label.trim().is_empty() && h > 1e-10 && h < 1e10 {
            let meta = self.meta(st.fill, true);
            let l = Label {
                family: String::new(),
                value: label,
                origin: mat.at(p(0., st.rise)),
                size: h,
                width: (st.hscale * mat.u.len() / mat.v.len().max(1e-12))
                    .abs()
                    .clamp(0.05, 20.),
                angle: mat.u.angle(),
                align: 0,
                valign: 0,
            };
            self.scene.push(Shape::text(&meta, "TEXT", l))?;
        }
        st.tm.o = st.tm.at(p(advance * st.hscale, 0.));
        Ok(())
    }
    fn parse(
        &mut self,
        bytes: &[u8],
        res: Option<&Dictionary>,
        mut st: State,
        depth: usize,
    ) -> Res<()> {
        if bytes.len() > 128 * 1024 * 1024 || depth > 16 {
            return Err("PDF 内容流过大或嵌套过深。".into());
        }
        let content = Content::decode(bytes).map_err(|e| format!("无法读取矢量内容流。{e}"))?;
        self.ops += content.operations.len();
        if self.ops > 3_000_000 {
            return Err("PDF 操作过多，请按小图输出。".into());
        }
        let mut stack = Vec::new();
        let mut paths: Vec<Track> = vec![];
        let mut approximate = false;
        let mut vertices = 0usize;
        for op in content.operations {
            let a = op.operands.as_slice();
            let name = op.operator.as_str();
            let scalar = |i| number(a, i).unwrap_or(0.);
            let q = |i| st.ctm.at(point(a, i).unwrap_or_default());
            let rgb = |red: f64, green: f64, blue: f64| {
                let c = |v: f64| (v.clamp(0., 1.) * 255.).round() as u32;
                (c(red) << 16) | (c(green) << 8) | c(blue)
            };
            if vertices > 500_000 || paths.len() > 200_000 {
                return Err("PDF 中有过于复杂的单一路径。".into());
            }
            match name {
                "q" => {
                    if stack.len() > 1024 {
                        return Err("PDF 图形状态嵌套过多。".into());
                    }
                    stack.push(st.clone())
                }
                "Q" => {
                    if let Some(x) = stack.pop() {
                        st = x
                    }
                }
                "cm" => {
                    if let Some(m) = Matrix::matrix(a) {
                        st.ctm = st.ctm.then(m)
                    }
                }
                "w" => st.width = scalar(0).abs(),
                "G" | "g" | "RG" | "rg" | "K" | "k" => {
                    let ink = match a.len() {
                        1 => rgb(scalar(0), scalar(0), scalar(0)),
                        3 => rgb(scalar(0), scalar(1), scalar(2)),
                        4 => rgb(
                            1. - scalar(0) - scalar(3),
                            1. - scalar(1) - scalar(3),
                            1. - scalar(2) - scalar(3),
                        ),
                        _ => 0,
                    };
                    if matches!(name, "G" | "RG" | "K") {
                        st.pen = ink
                    } else {
                        st.fill = ink
                    }
                }
                "m" => {
                    paths.push(Track::new(vec![q(0)], false));
                    vertices += 1
                }
                "l" => {
                    if let Some(t) = paths.last_mut() {
                        t.knots.push(q(0).into());
                        vertices += 1
                    }
                }
                "h" => {
                    if let Some(t) = paths.last_mut() {
                        t.closed = true
                    }
                }
                "re" => {
                    let x = scalar(0);
                    let y = scalar(1);
                    let w = scalar(2);
                    let h = scalar(3);
                    paths.push(Track::new(
                        vec![p(x, y), p(x + w, y), p(x + w, y + h), p(x, y + h)]
                            .into_iter()
                            .map(|p| st.ctm.at(p))
                            .collect(),
                        true,
                    ));
                    vertices += 4;
                }
                "c" | "v" | "y" => {
                    if let Some(t) = paths.last_mut()
                        && let Some(k) = t.knots.last()
                    {
                        let p0 = k.pt;
                        let (p1, p2, p3) = match name {
                            "c" => (q(0), q(2), q(4)),
                            "v" => (p0, q(0), q(2)),
                            _ => (q(0), q(2), q(2)),
                        };
                        let n = (((p0.dist(p1) + p1.dist(p2) + p2.dist(p3)) / 0.04)
                            .sqrt()
                            .ceil() as usize)
                            .clamp(8, 192);
                        for j in 1..=n {
                            let u = j as f64 / n as f64;
                            let v = 1. - u;
                            let pt = p0 * (v * v * v)
                                + p1 * (3. * u * v * v)
                                + p2 * (3. * u * u * v)
                                + p3 * (u * u * u);
                            t.knots.push(pt.into())
                        }
                        approximate = true;
                        vertices += n;
                    }
                }
                "W" | "W*" => self.unsupported += 1,
                "n" => {
                    paths.clear();
                    approximate = false;
                    vertices = 0
                }
                "S" | "s" | "B" | "b" | "B*" | "b*" | "f" | "F" | "f*" => {
                    let fill = !matches!(name, "S" | "s");
                    if matches!(name, "s" | "b" | "b*")
                        && let Some(t) = paths.last_mut()
                    {
                        t.closed = true
                    }
                    let ink = if fill { st.fill } else { st.pen };
                    let meta = self.meta(ink, false);
                    let mut item = Shape::new(&meta, if fill { "HATCH" } else { "LWPOLYLINE" });
                    for mut t in std::mem::take(&mut paths) {
                        if t.knots.len() < 2 {
                            continue;
                        }
                        if fill {
                            t.closed = true
                        }
                        if t.knots.len() > 2
                            && t.knots[0].pt.dist(t.knots.last().unwrap().pt) < 1e-9
                        {
                            t.closed = true;
                            t.knots.pop();
                        }
                        if !fill {
                            let mut line = Shape::path(
                                &meta,
                                if t.knots.len() == 2 {
                                    "LINE"
                                } else {
                                    "LWPOLYLINE"
                                },
                                t,
                            );
                            line.meta.id = format!("{}:{}", meta.id, self.scene.items.len());
                            line.approx = approximate;
                            line.stroke = st.width * st.ctm.u.len();
                            self.scene.push(line)?;
                        } else {
                            item.paths.push(t)
                        }
                    }
                    if fill && !item.paths.is_empty() {
                        item.filled = true;
                        item.approx = approximate;
                        self.scene.push(item)?;
                    }
                    approximate = false;
                    vertices = 0;
                }
                "BT" => {
                    st.tm = Matrix::id();
                    st.line = st.tm;
                }
                "Tf" => {
                    st.font = a
                        .first()
                        .and_then(|x| x.as_name().ok())
                        .unwrap_or_default()
                        .to_vec();
                    st.size = scalar(1);
                }
                "Tm" => {
                    if let Some(mat) = Matrix::matrix(a) {
                        st.tm = mat;
                        st.line = mat
                    }
                }
                "Td" | "TD" => {
                    if name == "TD" {
                        st.leading = -scalar(1)
                    }
                    st.new_line(scalar(0), scalar(1));
                }
                "T*" => st.new_line(0., -st.leading),
                "TL" => st.leading = scalar(0),
                "Tc" => st.space = scalar(0),
                "Tz" => st.hscale = scalar(0) / 100.,
                "Ts" => st.rise = scalar(0),
                "Tr" => st.render = scalar(0) as i64,
                "Tj" | "'" | "\"" => {
                    if name != "Tj" {
                        st.new_line(0., -st.leading)
                    }
                    if let Some(o) = a.last() {
                        self.text(&mut st, res, std::slice::from_ref(o))?
                    }
                }
                "TJ" => {
                    if let Some(Ok(arr)) = a.first().map(Object::as_array) {
                        self.text(&mut st, res, arr)?
                    }
                }
                "Do" => {
                    let Some(key) = a.first().and_then(|x| x.as_name().ok()) else {
                        continue;
                    };
                    let Some(xdict) = res
                        .and_then(|r| r.get(b"XObject").ok())
                        .and_then(|o| resolve(self.doc, o))
                        .and_then(|v| v.as_dict().ok())
                    else {
                        self.unsupported += 1;
                        continue;
                    };
                    let Some(obj) = xdict.get(key).ok() else {
                        self.unsupported += 1;
                        continue;
                    };
                    let Some(stream) = resolve(self.doc, obj).and_then(|v| v.as_stream().ok())
                    else {
                        continue;
                    };
                    let subtype = stream
                        .dict
                        .get(b"Subtype")
                        .and_then(Object::as_name)
                        .unwrap_or_default();
                    if subtype == b"Image" {
                        self.images += 1;
                        let pixels = if self.scene.image_bytes < 256 * 1024 * 1024 {
                            raster_data(self.doc, stream)
                        } else {
                            None
                        };
                        let mut meta = self.meta(0x888888, false);
                        meta.layer = self.scene.layer("PDF-影像", 0x888888, true);
                        if pixels.is_none() {
                            self.scene
                                .note("PDF 图片未还原，仅显示范围", meta.id.clone())
                        }
                        let quad =
                            [p(0., 0.), p(1., 0.), p(1., 1.), p(0., 1.)].map(|pt| st.ctm.at(pt));
                        let name = format!("位图 {}", self.images);
                        self.scene.push(crate::raster::shape(
                            &meta,
                            "PDF_IMAGE",
                            quad,
                            pixels,
                            name,
                        ))?;
                        continue;
                    }
                    if subtype != b"Form" {
                        self.unsupported += 1;
                        continue;
                    }
                    let id = obj.as_reference().ok();
                    if let Some(id) = id
                        && !self.active.insert(id)
                    {
                        return Err("PDF 表单存在循环引用。".into());
                    }
                    let subres = stream
                        .dict
                        .get(b"Resources")
                        .ok()
                        .and_then(|o| resolve(self.doc, o))
                        .and_then(|o| o.as_dict().ok())
                        .or(res);
                    let mut child = st.clone();
                    if let Ok(m) = stream.dict.get(b"Matrix").and_then(Object::as_array)
                        && let Some(mat) = Matrix::matrix(m)
                    {
                        child.ctm = child.ctm.then(mat)
                    }
                    let bytes = if stream.dict.has(b"Filter") {
                        stream.decompressed_content().map_err(err)?
                    } else {
                        stream.content.clone()
                    };
                    self.parse(&bytes, subres, child, depth + 1)?;
                    if let Some(id) = id {
                        self.active.remove(&id);
                    }
                }
                "sh" | "BI" => self.unsupported += 1,
                _ => {}
            }
        }
        Ok(())
    }
}
pub fn open(path: &Path) -> Res<Scene> {
    read_page(path, 0, None)
}
pub fn read_page(path: &Path, index: usize, expected: Option<&str>) -> Res<Scene> {
    if fs::metadata(path).map_err(err)?.len() > 256 * 1024 * 1024 {
        return Err("PDF 超过 256 MiB，请先拆分。".into());
    }
    let bytes = fs::read(path).map_err(err)?;
    let hash = reader::sha(&bytes)?;
    if expected.is_some_and(|s| s != hash) {
        return Err("PDF 已变化，请重新打开。".into());
    }
    let doc = Document::load_mem(&bytes).map_err(err)?;
    if doc.is_encrypted() {
        return Err("需要原作者提供可直接读取的 PDF。".into());
    }
    decode(path, index, &hash, &doc)
}
fn decode(path: &Path, index: usize, hash: &str, doc: &Document) -> Res<Scene> {
    let pages = doc.get_pages();
    let id = *pages.values().nth(index).ok_or("未找到指定 PDF 页。")?;
    let resources = inherited(&doc, id, b"Resources").and_then(|o| o.as_dict().ok());
    let rotation = inherited(&doc, id, b"Rotate")
        .and_then(|o| o.as_i64().ok())
        .unwrap_or(0);
    let user_unit = inherited(&doc, id, b"UserUnit")
        .and_then(|o| o.as_float().ok())
        .unwrap_or(1.) as f64;
    let k = 25.4 / 72. * user_unit;
    let theta = -(rotation as f64).to_radians();
    let m = Matrix {
        u: p(k, 0.).rotate(theta),
        v: p(0., k).rotate(theta),
        o: Pt::default(),
    };
    let mut scene = Scene {
        src: path.into(),
        name: format!(
            "{} · 第 {} 页",
            path.file_name().unwrap_or_default().to_string_lossy(),
            index + 1
        ),
        version: format!("PDF {} · 矢量提取", doc.version),
        hash: reader::sha(format!("{hash}|pdf|{index}").as_bytes())?,
        space: Some(format!("pdf:{index}")),
        source_hash: Some(hash.to_owned()),
        ..Scene::default()
    };
    scene.layer("PDF-图线", 0xffffff, true);
    scene.layer("PDF-文字", 0xffffff, true);
    for (i, _) in pages.iter().enumerate() {
        scene
            .layouts
            .push((format!("第 {} 页", i + 1), format!("pdf:{i}"), 0));
    }
    let bytes = doc.get_page_content(id).map_err(err)?;
    let mut parser = Parser {
        doc: &doc,
        scene: &mut scene,
        serial: 0,
        ops: 0,
        images: 0,
        unsupported: 0,
        bad_text: 0,
        active: HashSet::new(),
    };
    parser.parse(&bytes, resources, State::new(m), 0)?;
    let (serial, images, unsupported, bad_text) = (
        parser.serial,
        parser.images,
        parser.unsupported,
        parser.bad_text,
    );
    if scene.items.is_empty() {
        if pages.len() == 1 {
            return Err("此页没有可提取的图形或可显示的图片。".into());
        }
        scene.note(
            "当前页无可读取内容",
            "请在“转换”的布局与 PDF 页中选择其他页面。".into(),
        );
    }
    scene.raw = serial;
    scene.note(
        "PDF 按纸面坐标提取，请校准实际比例",
        "贝塞尔曲线已离散，文字间距为估算。".into(),
    );
    if images > 0 {
        scene.note(
            "PDF 位图不转为几何",
            format!("{images} 个图片引用。扫描页需要手动校准，仅按像素预览。"),
        )
    }
    if unsupported > 0 || bad_text > 0 {
        scene.note(
            "PDF 存在未还原内容",
            format!("裁剪或其他操作 {unsupported} 项，文字解码失败 {bad_text} 项。"),
        )
    }
    scene.finish();
    Ok(scene)
}
// Output paths remain vector data. Text and annotations are rendered with the same Windows
// glyphs as the viewer and composited as a separate, losslessly compressed image with a mask.
fn pdf_color(out: &mut String, ink: u32, fill: bool) {
    let (r, g, b) = (
        ((ink >> 16) & 255) as f64 / 255.,
        ((ink >> 8) & 255) as f64 / 255.,
        (ink & 255) as f64 / 255.,
    );
    let _ = writeln!(out, "{r:.4} {g:.4} {b:.4} RG");
    if fill {
        let _ = writeln!(out, "{r:.4} {g:.4} {b:.4} rg");
    }
}
fn vector_path(out: &mut String, s: &Shape, cam: Cam, extent: Pt, ink: u32, show_width: bool) {
    let mid = extent * 0.5;
    let xy = |pt: Pt| {
        let v = cam.screen(pt, mid);
        p(v.x, extent.y - v.y)
    };
    pdf_color(out, ink, s.filled);
    let width = if show_width {
        (s.stroke * cam.scale).clamp(0.35, 200.)
    } else {
        0.48
    };
    let _ = writeln!(out, "{width:.3} w");
    for t in &s.paths {
        let Some(first) = t.knots.first() else {
            continue;
        };
        let q = xy(first.pt);
        if t.knots.len() == 1 {
            let _ = writeln!(out, "{:.4} {:.4} 1 1 re", q.x - 0.5, q.y - 0.5);
            continue;
        }
        let _ = writeln!(out, "{:.4} {:.4} m", q.x, q.y);
        for (k, b) in edges(&t.knots, t.closed) {
            if let Some(a) = Arc2::between(k.pt, b, k.bulge) {
                let n = (a.sweep.abs() / std::f64::consts::FRAC_PI_4)
                    .ceil()
                    .clamp(1., 8.) as usize;
                let step = a.sweep / n as f64;
                let factor = 4. / 3. * (step / 4.).tan();
                for i in 0..n {
                    let p0 = a.at(i as f64 / n as f64);
                    let p3 = a.at((i + 1) as f64 / n as f64);
                    let (u, v, w) = (
                        xy(p0 + (p0 - a.c).perp() * factor),
                        xy(p3 - (p3 - a.c).perp() * factor),
                        xy(p3),
                    );
                    let _ = writeln!(
                        out,
                        "{:.4} {:.4} {:.4} {:.4} {:.4} {:.4} c",
                        u.x, u.y, v.x, v.y, w.x, w.y
                    );
                }
            } else {
                let b = xy(b);
                let _ = writeln!(out, "{:.4} {:.4} l", b.x, b.y);
            }
        }
        if t.closed {
            out.push_str("h\n")
        }
    }
    if let Some((angle, gap)) = s.hatch
        && !s.filled
    {
        let span = (s.bounds.span() * cam.scale).min(extent.len() * 2.).max(1.);
        let cp = xy(s.bounds.center());
        let dir = Pt::polar(angle + cam.angle, 1.);
        let pitch = (gap * cam.scale).max(3.);
        let n = (span / pitch).ceil().clamp(1., 500.) as i32;
        out.push_str("q W* S\n0.22 w\n");
        for j in -n..=n {
            let row = cp + dir.perp() * (j as f64 * pitch);
            let a = row - dir * span;
            let b = row + dir * span;
            let _ = writeln!(out, "{:.4} {:.4} m {:.4} {:.4} l S", a.x, a.y, b.x, b.y);
        }
        out.push_str("Q\n");
    } else {
        out.push_str(if s.filled { "B*\n" } else { "S\n" })
    }
}
// Mask the actual pixel stream as well as the page. A PDF reader can extract
// image XObjects independently of the page's graphics state.
pub(crate) fn trim_raster<const C: usize>(data: &mut [u8], width: usize, path: &[Pt]) {
    let mut xs = Vec::with_capacity(path.len());
    for (row, scan) in data.chunks_exact_mut(C * width).enumerate() {
        let y = row as f64 + 0.5;
        xs.clear();
        for (&a, &b) in path.iter().zip(path.iter().cycle().skip(1)) {
            if (a.y > y) != (b.y > y) {
                let x = a.x + (y - a.y) * (b.x - a.x) / (b.y - a.y);
                xs.push((x - 0.5).ceil().clamp(0., width as f64) as usize);
            }
        }
        xs.sort_unstable();
        let mut from = 0;
        for pair in xs.chunks_exact(2) {
            scan[C * from..C * pair[0]].fill(255);
            from = pair[1];
        }
        scan[C * from..].fill(255);
    }
}
fn layer_image(doc: &mut Document, c: &Canvas, crop: &[Pt]) -> Res<Option<ObjectId>> {
    let mut rgb = c.rgb_bytes();
    trim_raster::<3>(&mut rgb, c.width as usize, crop);
    let mut mask = Vec::with_capacity(rgb.len() / 3);
    let mut has = false;
    for pixel in rgb.chunks_exact(3) {
        let on = pixel != [255, 255, 255];
        has |= on;
        mask.push(if on { 255u8 } else { 0u8 });
    }
    if !has {
        return Ok(None);
    }
    let mut alpha = Stream::new(
        dictionary! {"Type"=>"XObject","Subtype"=>"Image","Width"=>c.width,"Height"=>c.height,"ColorSpace"=>"DeviceGray","BitsPerComponent"=>8},
        mask,
    );
    alpha.compress().map_err(err)?;
    let oid = doc.add_object(alpha);
    let mut image = Stream::new(
        dictionary! {"Type"=>"XObject","Subtype"=>"Image","Width"=>c.width,"Height"=>c.height,"ColorSpace"=>"DeviceRGB","BitsPerComponent"=>8,"SMask"=>oid},
        rgb,
    );
    image.compress().map_err(err)?;
    Ok(Some(doc.add_object(image)))
}
fn add_pdf_page(
    doc: &mut Document,
    parent: ObjectId,
    d: &mut Page,
    bounds: Bounds,
    angle: f64,
    region: Option<&Region>,
) -> Res<ObjectId> {
    if !bounds.valid() {
        return Err("没有可导出的可见图形。".into());
    }
    let fallback = Region::rect(bounds);
    let hull = region.unwrap_or(&fallback);
    let origin = bounds.center();
    let mut rot = Bounds::default();
    for &v in &hull.points {
        rot.extend((v - origin).rotate(angle));
    }
    let (w, h) = if rot.size().x < rot.size().y {
        (842, 1191)
    } else {
        (1191, 842)
    };
    let extent = p(w as f64, h as f64);
    let view = r(0., 0., extent.x, extent.y);
    let mut cam = Cam::default();
    cam.fit(rot, extent, 18.);
    cam.center = origin + cam.center.rotate(-angle);
    cam.angle = angle;
    let mut output = format!("q\n18 18 {} {} re W n\n1 J 1 j\n", w - 36, h - 36);
    let mut page_clip = vec![
        p(18., 18.),
        p(extent.x - 18., 18.),
        extent - p(18., 18.),
        p(18., extent.y - 18.),
    ];
    if let Some(region) = region {
        page_clip = region
            .points
            .iter()
            .map(|&pt| cam.screen(pt, extent * 0.5))
            .collect();
        for (j, q) in page_clip.iter().enumerate() {
            let _ = writeln!(
                output,
                "{:.6} {:.6} {}",
                q.x,
                extent.y - q.y,
                if j == 0 { "m" } else { "l" }
            );
        }
        output.push_str("h W n\n");
    }
    let raster_clip: Vec<_> = page_clip.into_iter().map(|pt| pt * 2.).collect();
    let c = Canvas::create(w * 2, h * 2, 2.)?;
    let mut xobj = Dictionary::new();
    let range = d.s.range(bounds);
    if range.iter().any(|&i| d.s.items[i].raster.is_some()) {
        c.clear(0xffffff);
        for &i in &range {
            let it = &d.s.items[i];
            if it.raster.is_some() && render::shape_ink(d, i, 0xffffff, true).is_some() {
                it.draw_picture(&c, cam, extent * 0.5);
            }
        }
        if let Some(id) = layer_image(doc, &c, &raster_clip)? {
            let _ = writeln!(output, "q {w} 0 0 {h} 0 0 cm /Underlay Do Q");
            xobj.set("Underlay", id);
        }
    }
    let draw = |out: &mut String, shape: &Shape, ink: u32| {
        if shape.raster.is_some() {
            return;
        }
        if let Some(region) = region {
            if let Some(s) = crate::clip::shape(shape, region) {
                vector_path(out, &s, cam, extent, ink, d.studio.widths);
            }
        } else {
            vector_path(out, shape, cam, extent, ink, d.studio.widths);
        }
    };
    for i in range {
        let s = &d.s.items[i];
        if s.paths.is_empty() {
            continue;
        }
        let Some(ink) = render::shape_ink(d, i, render::contrast(s.meta.color, true), true) else {
            continue;
        };
        draw(&mut output, s, ink);
        if output.len() > 160 * 1024 * 1024 {
            return Err("单页矢量数据过多，请缩小输出范围。".into());
        }
    }
    if let Some(diff) = &d.studio.compare
        && diff.mode != 2
    {
        for s in diff
            .removed
            .iter()
            .filter(|s| s.bounds.touches(bounds) && !s.paths.is_empty())
        {
            draw(&mut output, s, 0xc63335)
        }
    }
    let old = d.cam;
    d.cam = cam;
    render::base_mode(&c, d, view, true, false, true);
    render::notes(&c, d, view, false);
    d.cam = old;
    if let Some(id) = layer_image(doc, &c, &raster_clip)? {
        let _ = writeln!(output, "q {w} 0 0 {h} 0 0 cm /Review Do Q");
        xobj.set("Review", id);
    }
    output.push_str("Q\n");
    let mut stream = Stream::new(dictionary! {}, output.into_bytes());
    stream.compress().map_err(err)?;
    let content = doc.add_object(stream);
    let res = dictionary! {"XObject"=>xobj};
    let page=doc.add_object(dictionary!{"Type"=>"Page","Parent"=>parent,"MediaBox"=>vec![0.into(),0.into(),w.into(),h.into()],"Resources"=>res,"Contents"=>content});
    Ok(page)
}
// A single image preserves the current 3D projection and depth buffer.
// In particular never publish XY vector paths under a 3D preview.
fn add_spatial_page(doc: &mut Document, parent: ObjectId, d: &Page, size: Pt) -> Res<ObjectId> {
    if d.orbit.visible == 0 || size.x <= 1. || size.y <= 1. {
        return Err("没有可导出的可见三维对象。".into());
    }
    let (w, h) = if size.x >= size.y {
        (1191, 842)
    } else {
        (842, 1191)
    };
    let scale = (2600. / size.x.max(size.y)).min(3.);
    let cw = (size.x * scale).ceil() as i32;
    let ch = (size.y * scale).ceil() as i32;
    let canvas = Canvas::create(cw, ch, scale)?;
    canvas.clear(0xffffff);
    crate::orbit_draw::draw(
        &canvas,
        d,
        r(0., 0., size.x, size.y),
        true,
        false,
        false,
        false,
    );
    let mut image = Stream::new(
        dictionary! {"Type"=>"XObject","Subtype"=>"Image","Width"=>cw,"Height"=>ch,
        "ColorSpace"=>"DeviceRGB","BitsPerComponent"=>8},
        canvas.rgb_bytes(),
    );
    image.compress().map_err(err)?;
    let img = doc.add_object(image);
    let zoom = ((w as f64 - 36.) / size.x).min((h as f64 - 36.) / size.y);
    let (pw, ph) = (size.x * zoom, size.y * zoom);
    let data = format!(
        "q\n{pw:.5} 0 0 {ph:.5} {:.5} {:.5} cm\n/Orbit Do\nQ\n",
        (w as f64 - pw) / 2.,
        (h as f64 - ph) / 2.
    );
    let content = doc.add_object(Stream::new(dictionary! {}, data.into_bytes()));
    let resources = dictionary! {"XObject"=>dictionary!{"Orbit"=>img}};
    Ok(doc.add_object(dictionary!{"Type"=>"Page","Parent"=>parent,"MediaBox"=>vec![0.into(),0.into(),w.into(),h.into()],"Resources"=>resources,"Contents"=>content}))
}
pub fn export(
    pages: &mut [Page],
    active: usize,
    cmd: crate::studio::Cmd,
    view_size: Pt,
    dest: &Path,
) -> Res<usize> {
    use crate::studio::Cmd;
    let mut doc = Document::with_version("1.5");
    let parent = doc.new_object_id();
    let mut kids = Vec::<Object>::new();
    let mut tasks = vec![];
    match cmd {
        Cmd::ExportFramesPdf => {
            if pages[active].studio.frames.is_empty() {
                return Err("请先识别图框或添加矩形范围。".into());
            }
            for &b in &pages[active].studio.frames {
                tasks.push((active, b, 0., Some(Region::rect(b))))
            }
        }
        Cmd::ExportAllPdf => {
            for (i, d) in pages.iter().enumerate() {
                let b = d.s.visible_bounds();
                if b.valid() || (d.orbit.active && d.orbit.visible > 0) {
                    tasks.push((i, b, d.cam.angle, None))
                }
            }
        }
        _ => {
            let d = &pages[active];
            if d.orbit.active {
                tasks.push((active, Bounds::default(), 0., None));
            } else if let Some(region) = &d.studio.region {
                tasks.push((active, region.bounds, 0., Some(region.clone())))
            } else {
                let mid = view_size * 0.5;
                let corners = [p(0., 0.), p(view_size.x, 0.), view_size, p(0., view_size.y)];
                let reg = Region::new(corners.into_iter().map(|q| d.cam.world(q, mid)).collect())?;
                tasks.push((active, reg.bounds, d.cam.angle, Some(reg)));
            }
        }
    }
    if tasks.is_empty() || tasks.len() > 200 {
        return Err("PDF 需要 1 到 200 页可见内容。".into());
    }
    for (i, b, a, reg) in tasks {
        let page = if pages[i].orbit.active && cmd != Cmd::ExportFramesPdf {
            add_spatial_page(&mut doc, parent, &pages[i], view_size)?
        } else {
            add_pdf_page(&mut doc, parent, &mut pages[i], b, a, reg.as_ref())?
        };
        kids.push(page.into());
    }
    let n = kids.len();
    let bytes = complete_pdf(doc, parent, kids)?;
    write_checked(dest, &bytes, "pdf")?;
    Ok(n)
}
fn complete_pdf(mut doc: Document, parent: ObjectId, kids: Vec<Object>) -> Res<Vec<u8>> {
    let n = kids.len();
    doc.objects.insert(
        parent,
        Object::Dictionary(dictionary! {"Type"=>"Pages","Kids"=>kids,"Count"=>n as i64}),
    );
    let root = doc.add_object(dictionary! {"Type"=>"Catalog","Pages"=>parent});
    doc.trailer.set("Root", root);
    let mut bytes = vec![];
    doc.save_to(&mut bytes).map_err(err)?;
    Ok(bytes)
}
// One independently printable PDF per sheet, transported in a single archive.
// Nothing is written until all selected frames have been converted.
pub fn frame_archive(page: &mut Page, dest: &Path) -> Res<usize> {
    use std::io::{Cursor, Write as _};
    use zip::{ZipWriter, write::SimpleFileOptions};
    let frames = page.studio.frames.clone();
    if frames.is_empty() || frames.len() > 200 {
        return Err("请先识别或手动添加图框，最多 200 个。".into());
    }
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let opt = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let mut manifest = String::from("\u{feff}文件名,左下 X,左下 Y,右上 X,右上 Y\r\n");
    let mut total = 0usize;
    for (j, b) in frames.iter().copied().enumerate() {
        let name = format!("sheet-{:03}.pdf", j + 1);
        let mut doc = Document::with_version("1.5");
        let parent = doc.new_object_id();
        let id = add_pdf_page(&mut doc, parent, page, b, 0., Some(&Region::rect(b)))?;
        let bytes = complete_pdf(doc, parent, vec![id.into()])?;
        total += bytes.len();
        if total > 768 * 1024 * 1024 {
            return Err("分图 PDF 超过 768 MiB，请减少图框数量。".into());
        }
        zip.start_file(&name, opt).map_err(err)?;
        zip.write_all(&bytes).map_err(err)?;
        let _ = write!(
            manifest,
            "{name},{},{},{},{}\r\n",
            b.lo.x, b.lo.y, b.hi.x, b.hi.y
        );
    }
    zip.start_file("frames.csv", opt).map_err(err)?;
    zip.write_all(manifest.as_bytes()).map_err(err)?;
    write_checked(dest, &zip.finish().map_err(err)?.into_inner(), "zip")?;
    Ok(frames.len())
}

/// Decode common PDF picture streams without activating actions or loading external files.
/// Only single-filter bounded streams and simple device colours are accepted.
fn raster_data(doc: &Document, image: &Stream) -> Option<std::sync::Arc<crate::raster::Picture>> {
    use ::image::{DynamicImage, GrayImage, RgbImage};
    use std::io::Read;
    let prop = |key: &[u8]| image.dict.get(key).ok().and_then(|o| resolve(doc, o));
    let number = |key: &[u8]| {
        prop(key)?
            .as_i64()
            .ok()
            .and_then(|n| usize::try_from(n).ok())
    };
    let (w, h) = (number(b"Width")?, number(b"Height")?);
    if w == 0 || h == 0 || w > 12000 || h > 12000 || w * h > 36_000_000 {
        return None;
    }
    if image.dict.has(b"SMask") || image.dict.has(b"Mask") || image.dict.has(b"ImageMask") {
        return None;
    }
    let filter = match prop(b"Filter") {
        None => &[][..],
        Some(Object::Array(a)) if a.len() == 1 => a[0].as_name().ok()?,
        Some(f) => f.as_name().ok()?,
    };
    let space = prop(b"ColorSpace")
        .and_then(|o| o.as_name().ok())
        .unwrap_or_default();
    if matches!(filter, b"DCTDecode" | b"DCT") {
        if !matches!(space, b"DeviceRGB" | b"DeviceGray" | b"RGB" | b"G") {
            return None;
        }
        return crate::raster::from_bytes(&image.content).ok();
    }
    let channels = match space {
        b"DeviceRGB" | b"RGB" => 3,
        b"DeviceGray" | b"G" => 1,
        _ => return None,
    };
    let bits = number(b"BitsPerComponent")?;
    if !matches!((bits, channels), (8, _) | (1, 1)) {
        return None;
    }
    if let Some(dp) = prop(b"DecodeParms") {
        let dp = dp.as_dict().ok()?;
        if dp.get(b"Predictor").and_then(Object::as_i64).unwrap_or(1) != 1 {
            return None;
        }
    }
    let row = (w * channels * bits).div_ceil(8);
    let n = row * h;
    let mut data = Vec::new();
    match filter {
        b"FlateDecode" | b"Fl" => {
            flate2::read::ZlibDecoder::new(image.content.as_slice())
                .take((n + 1) as u64)
                .read_to_end(&mut data)
                .ok()?;
        }
        b"" if image.content.len() == n => data.extend_from_slice(&image.content),
        _ => return None,
    }
    if data.len() != n {
        return None;
    }
    if bits == 1 {
        let mut out = Vec::with_capacity(w * h);
        for line in data.chunks_exact(row) {
            for x in 0..w {
                out.push(if line[x / 8] & (0x80 >> (x % 8)) != 0 {
                    255
                } else {
                    0
                })
            }
        }
        data = out;
    }
    if let Some(dec) = prop(b"Decode") {
        let arr = dec.as_array().ok()?;
        if arr.len() != channels * 2 {
            return None;
        }
        for ch in 0..channels {
            let (a, b) = (
                arr[2 * ch].as_float().ok()?,
                arr[2 * ch + 1].as_float().ok()?,
            );
            if a == 1. && b == 0. {
                for c in data.iter_mut().skip(ch).step_by(channels) {
                    *c = 255 - *c
                }
            } else if a != 0. || b != 1. {
                return None;
            }
        }
    }
    let img = if channels == 1 {
        DynamicImage::ImageLuma8(GrayImage::from_raw(w as u32, h as u32, data)?)
    } else {
        DynamicImage::ImageRgb8(RgbImage::from_raw(w as u32, h as u32, data)?)
    };
    Some(crate::raster::picture(img))
}

pub fn batch_dxf(source: &Path, expected: &str, dest: &Path) -> Res<String> {
    use std::io::{Cursor, Write as _};
    use zip::{ZipWriter, write::SimpleFileOptions};
    if fs::metadata(source).map_err(err)?.len() > 256 * 1024 * 1024 {
        return Err("原始 PDF 过大。".into());
    }
    let bytes = fs::read(source).map_err(err)?;
    if reader::sha(&bytes)? != expected {
        return Err("原 PDF 已改变，请重新打开。".into());
    }
    let doc = Document::load_mem(&bytes).map_err(err)?;
    drop(bytes);
    if doc.is_encrypted() {
        return Err("无法读取加密文档。".into());
    }
    let n = doc.get_pages().len();
    if !(1..=200).contains(&n) {
        return Err("单次转换限 1 至 200 页。".into());
    }
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let opt = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let mut report =
        String::from("\u{feff}页码,文件,图元,近似,跳过,原页提示数,回读提示数,状态\r\n");
    let (mut wrote, mut total) = (0, 0usize);
    for j in 0..n {
        let num = j + 1;
        let scene = match decode(source, j, expected, &doc) {
            Ok(s) => s,
            Err(_) => {
                let _ = write!(report, "{num},,0,0,0,0,,解析异常请单页复核\r\n");
                continue;
            }
        };
        let issues: usize = scene.issues.values().sum();
        let pixels = scene.items.iter().filter(|s| s.picture_frame()).count();
        if pixels == scene.items.len() {
            let _ = write!(report, "{num},,0,0,{pixels},{issues},,仅图像或空白页\r\n");
            continue;
        }
        match crate::cad_io::flattened(&scene, None, false) {
            Ok((content, o)) => {
                total += content.len();
                if total > 768 * 1024 * 1024 {
                    return Err("转换数据量过大，请分批另存。".into());
                }
                let name = format!("page-{num:03}.dxf");
                zip.start_file(&name, opt).map_err(err)?;
                zip.write_all(&content).map_err(err)?;
                wrote += 1;
                let _ = write!(
                    report,
                    "{num},{name},{},{},{},{issues},{},纸面坐标需校准\r\n",
                    o.entities, o.approximations, o.skipped, o.alerts
                );
            }
            Err(_) => {
                let _ = write!(
                    report,
                    "{num},,0,0,{pixels},{issues},,导出失败请单页复核\r\n"
                );
            }
        }
    }
    if wrote == 0 {
        return Err("没有可导出的矢量页。纯扫描图不能直接生成 CAD 线条。".into());
    }
    zip.start_file("pages.csv", opt).map_err(err)?;
    zip.write_all(report.as_bytes()).map_err(err)?;
    write_checked(dest, &zip.finish().map_err(err)?.into_inner(), "zip")?;
    Ok(format!("已转换 {wrote}/{n} 页，请查看压缩包内的逐页清单。"))
}
