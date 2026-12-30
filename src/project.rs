//! Offline, append-by-copy project snapshots. An archive contains a bounded catalog,
//! content-addressed original drawings and review JSON. No user-provided paths are extracted.
use crate::{
    delivery::entry,
    measure::{Review, write_checked},
    page::Page,
    reader::{self, Res},
    scene::Scene,
    studio::*,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs,
    io::{Cursor, Write},
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};
const MIB: usize = 1024 * 1024;
const MAX_TOTAL: usize = 768 * MIB;
const MAX_REVISIONS: usize = 300;

#[derive(Clone, Serialize, Deserialize)]
pub struct Revision {
    name: String,
    format: String,
    drawing: String,
    review: String,
    marks: usize,
    utc: u64,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Catalog {
    version: u32,
    entries: Vec<Revision>,
}
pub struct OpenProject {
    pub index: usize,
    pub catalog: Catalog,
    pub manifest_hash: String,
}
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn valid_hash(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}
fn catalog(file: &Path) -> Res<(ZipArchive<fs::File>, Catalog, String)> {
    let src = fs::File::open(file).map_err(err)?;
    if src.metadata().map_err(err)?.len() > 812 * (MIB as u64) {
        return Err("项目超过容量上限。".into());
    }
    let mut archive = ZipArchive::new(src).map_err(err)?;
    if archive.len() > MAX_REVISIONS * 2 + 1 {
        return Err("项目条目过多。".into());
    }
    let bytes = entry(&mut archive, "project.json", MIB as u64)?;
    let hash = reader::sha(&bytes)?;
    let data: Catalog = serde_json::from_slice(&bytes).map_err(err)?;
    if data.version != 1
        || data.entries.is_empty()
        || data.entries.len() > MAX_REVISIONS
        || data.entries.iter().any(|r| {
            !matches!(r.format.as_str(), "dwg" | "dxf")
                || !valid_hash(&r.drawing)
                || !valid_hash(&r.review)
                || r.name.len() > 1024
                || r.name.contains(['/', '\\', '\0', '\n', '\r'])
                || r.marks > 5000
        })
    {
        return Err("项目目录无效或版本不受支持。".into());
    }
    Ok((archive, data, hash))
}
fn blob(archive: &mut ZipArchive<fs::File>, digest: &str, review: bool) -> Res<Vec<u8>> {
    let bytes = entry(
        archive,
        &format!("objects/{digest}"),
        (if review { 64 } else { 512 }) * MIB as u64,
    )?;
    if reader::sha(&bytes)? != digest {
        return Err("项目内容指纹不符，已停止读取。".into());
    }
    Ok(bytes)
}
pub fn open(
    path: &Path,
    index: Option<usize>,
    expected: Option<&str>,
    layout: Option<&str>,
) -> Res<Scene> {
    let (mut archive, catalog, hash) = catalog(path)?;
    if expected.is_some_and(|v| v != hash) {
        return Err("项目目录已更新，请重新打开。".into());
    }
    let i = index.unwrap_or(catalog.entries.len() - 1);
    let entry = catalog.entries.get(i).ok_or("未找到该项目修订。")?;
    let drawing = blob(&mut archive, &entry.drawing, false)?;
    let mut scene = reader::from_bytes(path, &entry.format, drawing, Some(&entry.drawing), layout)?;
    if layout.is_none() {
        let review: Review =
            serde_json::from_slice(&blob(&mut archive, &entry.review, true)?).map_err(err)?;
        review.validate()?;
        if entry.marks != review.marks.len() {
            return Err("标注记录数与目录不一致。".into());
        }
        scene.attached = Some(review);
    }
    let label = if let Some(k) = layout {
        scene
            .layouts
            .iter()
            .find(|(_, space, _)| space == k)
            .map(|(s, _, _)| format!(" · {s}"))
            .unwrap_or_default()
    } else {
        String::new()
    };
    scene.name = format!("{} · 修订 {}{label}", entry.name, i + 1);
    scene.project = Some(OpenProject {
        index: i,
        catalog,
        manifest_hash: hash,
    });
    Ok(scene)
}

struct Writer {
    zip: ZipWriter<Cursor<Vec<u8>>>,
    added: HashSet<String>,
    total: usize,
    catalog: Catalog,
}
impl Writer {
    fn new() -> Self {
        Self {
            zip: ZipWriter::new(Cursor::new(vec![])),
            added: HashSet::new(),
            total: 0,
            catalog: Catalog {
                version: 1,
                entries: vec![],
            },
        }
    }
    fn add_bytes(&mut self, name: &str, data: &[u8]) -> Res<()> {
        let opt = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        self.zip.start_file(name, opt).map_err(err)?;
        self.zip.write_all(data).map_err(err)
    }
    fn put(&mut self, digest: &str, content: &[u8]) -> Res<()> {
        if !self.added.insert(digest.to_owned()) {
            return Ok(());
        }
        self.total += content.len();
        if self.total > MAX_TOTAL {
            return Err("项目未压缩数据超过 768 MiB，请按专业或楼栋拆分。".into());
        }
        self.add_bytes(&format!("objects/{digest}"), content)
    }
    fn inherit(&mut self, path: &Path, expected: Option<&str>) -> Res<()> {
        let (mut archive, prior, hash) = catalog(path)?;
        if expected.is_some_and(|v| v != hash) {
            return Err("项目目录已变化，请重新打开再添加修订。".into());
        }
        for r in &prior.entries {
            for (key, review) in [(&r.drawing, false), (&r.review, true)] {
                if !self.added.contains(key) {
                    let bytes = blob(&mut archive, key, review)?;
                    self.put(key, &bytes)?;
                }
            }
        }
        self.catalog = prior;
        Ok(())
    }
    fn snapshot(&mut self, d: &Page) -> Res<()> {
        if d.studio.editor.changed() || d.s.space.is_some() {
            return Err("请先把改动的二维内容另存为图纸，布局请回到模型页。".into());
        }
        d.journal.doc.validate()?;
        let (name, format) = if let Some(p) = &d.s.project {
            let r = &p.catalog.entries[p.index];
            if !self.added.contains(&r.drawing) {
                let (mut z, _, sha) = catalog(&d.s.src)?;
                if sha != p.manifest_hash {
                    return Err("项目已经变化。".into());
                }
                self.put(&r.drawing, &blob(&mut z, &r.drawing, false)?)?;
            }
            (r.name.clone(), r.format.clone())
        } else {
            if !crate::mcp::is_drawing(&d.s.src)
                || fs::metadata(&d.s.src).map_err(err)?.len() > 512 * MIB as u64
            {
                return Err("每张图须为不超过 512 MiB 的 DWG 或 DXF 原图。".into());
            }
            let bytes = fs::read(&d.s.src).map_err(err)?;
            if reader::sha(&bytes)? != d.s.hash {
                return Err("磁盘上的图纸已变化，请重新打开。".into());
            }
            self.put(&d.s.hash, &bytes)?;
            (
                d.s.name.clone(),
                d.s.src
                    .extension()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_ascii_lowercase(),
            )
        };
        let bytes = serde_json::to_vec(&d.journal.doc).map_err(err)?;
        if bytes.len() > 64 * MIB {
            return Err("单张图的标注超过 64 MiB。".into());
        }
        let digest = reader::sha(&bytes)?;
        self.put(&digest, &bytes)?;
        let utc = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        if self
            .catalog
            .entries
            .iter()
            .any(|r| r.drawing == d.s.hash && r.review == digest && r.name == name)
        {
            return Ok(());
        }
        if self.catalog.entries.len() >= MAX_REVISIONS {
            return Err("项目已达 300 条修订。".into());
        }
        self.catalog.entries.push(Revision {
            name,
            format,
            drawing: d.s.hash.clone(),
            review: digest,
            marks: d.journal.doc.marks.len(),
            utc,
        });
        Ok(())
    }
    fn finish(mut self, dest: &Path) -> Res<usize> {
        let count = self.catalog.entries.len();
        if count == 0 {
            return Err("没有可打包的图纸。".into());
        }
        let data = serde_json::to_vec(&self.catalog).map_err(err)?;
        if data.len() > MIB {
            return Err("项目目录超过上限。".into());
        }
        self.add_bytes("project.json", &data)?;
        let bytes = self.zip.finish().map_err(err)?.into_inner();
        write_checked(dest, &bytes, "typroj")?;
        Ok(count)
    }
}
pub fn eligible(d: &Page) -> bool {
    d.s.space.is_none()
        && !d.studio.editor.changed()
        && (crate::mcp::is_drawing(&d.s.src) || d.s.project.is_some())
}
pub fn create(pages: &[Page], dest: &Path) -> Res<usize> {
    let mut wr = Writer::new();
    for d in pages.iter().filter(|d| eligible(d)) {
        wr.snapshot(d)?;
    }
    wr.finish(dest)
}
pub fn append(d: &Page, base: &Path, dest: &Path) -> Res<usize> {
    if dest.exists() && dest.canonicalize().map_err(err)? == base.canonicalize().map_err(err)? {
        return Err("请用新文件名保留旧修订。".into());
    }
    let mut wr = Writer::new();
    wr.inherit(base, d.s.project.as_ref().map(|p| p.manifest_hash.as_str()))?;
    let old = wr.catalog.entries.len();
    wr.snapshot(d)?;
    if old == wr.catalog.entries.len() {
        return Err("已有完全相同的图纸和标注，未生成重复修订。".into());
    }
    wr.finish(dest)
}
impl Page {
    pub fn project_report(&mut self) -> Res<()> {
        let p = self
            .s
            .project
            .as_ref()
            .ok_or("请通过“打开”载入一个图阅项目。")?;
        let mut rep = Report::new(
            "项目修订",
            format!("共 {} 条 · 点击修订以新页签打开", p.catalog.entries.len()),
        );
        let mut sh = Sheet::new(
            "项目目录",
            &[
                "修订号",
                "图纸",
                "标注数",
                "图纸 SHA-256",
                "标注 SHA-256",
                "UTC 时间戳",
            ],
        );
        for (i, row) in p.catalog.entries.iter().enumerate().rev() {
            let tag = if p.index == i { "当前" } else { "打开" };
            rep.row(
                format!("{}  ·  {}", i + 1, row.name),
                format!(
                    "{tag}    {} 条标注    指纹 {}…",
                    row.marks,
                    &row.drawing[..10]
                ),
                Jump::Command(Cmd::ProjectRevision(i)),
            );
            sh.push(vec![
                (i + 1).into(),
                (&row.name).into(),
                row.marks.into(),
                (&row.drawing).into(),
                (&row.review).into(),
                (row.utc as f64).into(),
            ]);
        }
        rep.table(sh);
        self.report(rep);
        Ok(())
    }
}
impl OpenProject {
    pub fn is_latest(&self) -> bool {
        self.index + 1 == self.catalog.entries.len()
    }
}
