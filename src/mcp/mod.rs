//! Read-only, single-drawing MCP service. A separate stdio process never owns a GUI window.
//! The launcher supplies its file scope. No tool accepts a path, command, script or URL.
mod catalog;
mod geometry;
#[allow(dead_code)]
pub(crate) mod offline;
mod protocol;
mod query;
mod spatial;

use crate::{
    geo::p,
    page::Page,
    reader::{self, Res},
};
use serde_json::{Value, json};
use std::{
    ffi::OsString,
    path::{Component, Path, PathBuf},
};

pub fn is_drawing(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.eq_ignore_ascii_case("dwg") || s.eq_ignore_ascii_case("dxf"))
}

pub(crate) fn local_name(path: &Path) -> Res<String> {
    let name = path.to_str().ok_or("文件路径须为有效的 Unicode 文本。")?;
    let name = name.strip_prefix(r"\\?\").unwrap_or(name);
    let bytes = name.as_bytes();
    if bytes.len() < 3
        || !bytes[0].is_ascii_alphabetic()
        || bytes[1] != b':'
        || !matches!(bytes[2], b'\\' | b'/')
        || name[2..].contains(':')
        || Path::new(name)
            .components()
            .any(|c| matches!(c, Component::ParentDir))
    {
        return Err("请指定本地盘符下的绝对路径，不支持共享路径和数据流。".into());
    }
    let root = [bytes[0] as u16, 58, 92, 0];
    // Removable, fixed, optical or RAM disks. Refuse mapped network drives as well as UNC.
    let drive = unsafe { windows_sys::Win32::Storage::FileSystem::GetDriveTypeW(root.as_ptr()) };
    if !matches!(drive, 2 | 3 | 5 | 6) {
        return Err("MCP 只读取本地磁盘文件。".into());
    }
    Ok(name.to_string())
}
fn checked_file(path: &Path, annotation: bool) -> Res<PathBuf> {
    local_name(path)?;
    let path = path
        .canonicalize()
        .map_err(|e| format!("无法打开配置指定的文件。{e}"))?;
    local_name(&path)?;
    if !path.is_file() {
        return Err("授权目标必须是普通文件。".into());
    }
    if annotation {
        if !path
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("tycad"))
        {
            return Err("只能附带 .tycad 标注文件。".into());
        }
    } else if !is_drawing(&path) {
        return Err("MCP 仅接收 DWG 或 DXF 原图。".into());
    }
    Ok(path)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigFormat {
    Json,
    Codex,
}

/// Export a config for this drawing only. Saved annotations are a separate opt-in.
pub fn viewer_config(page: &Page, notes: bool, format: ConfigFormat) -> Res<String> {
    if page.studio.editor.changed() || page.s.space.is_some() {
        return Err("MCP 只读取磁盘原图。请将工作副本导出为新图并重新打开。".into());
    }
    let command = local_name(&std::env::current_exe().map_err(|e| e.to_string())?)?;
    let src = local_name(&checked_file(&page.s.src, false)?)?;
    if page.s.hash.len() != 64 {
        return Err("当前图纸没有可用的文件指纹。".into());
    }
    let mut args = vec![
        "--mcp".to_string(),
        "--drawing".into(),
        src,
        "--sha256".into(),
        page.s.hash.clone(),
    ];
    if notes {
        if page.journal.dirty() {
            return Err("请先保存标注和比例。".into());
        }
        let path = page
            .annotation
            .as_deref()
            .ok_or("请先按 Ctrl+S 保存标注。")?;
        args.extend([
            "--annotations".into(),
            local_name(&checked_file(path, true)?)?,
        ]);
    }
    let key = format!("tuyue-cad-{}", &page.s.hash[..10]);
    if format == ConfigFormat::Codex {
        // JSON-quoted Windows paths are also valid TOML basic strings. No shell joins arguments.
        let command = serde_json::to_string(&command).map_err(|e| e.to_string())?;
        let args = serde_json::to_string(&args).map_err(|e| e.to_string())?;
        return Ok(format!(
            "[mcp_servers.{key}]\ncommand = {command}\nargs = {args}\ntool_timeout_sec = 120\n"
        ));
    }
    serde_json::to_string_pretty(&json!({"mcpServers":{(key):{"command":command,"args":args}}}))
        .map_err(|e| e.to_string())
}

struct Scope {
    drawing: PathBuf,
    expected: Option<String>,
    notes: Option<PathBuf>,
}
impl Scope {
    fn parse(args: &[OsString]) -> Res<Self> {
        const USAGE: &str = "用法：图阅CAD-Rust.exe --mcp --drawing <DWG/DXF 绝对路径> [--sha256 <原图指纹>] [--annotations <标注绝对路径>]";
        if args.len() % 2 != 0 {
            return Err(USAGE.into());
        }
        let (mut drawing, mut expected, mut notes) = (None, None, None);
        for arg in args.chunks_exact(2) {
            match arg[0].to_str() {
                Some("--drawing") if drawing.is_none() => drawing = Some(PathBuf::from(&arg[1])),
                Some("--sha256") if expected.is_none() => {
                    let s = arg[1].to_str().ok_or(USAGE)?;
                    if s.len() != 64 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
                        return Err("图纸指纹必须是 64 位十六进制 SHA-256。".into());
                    }
                    expected = Some(s.to_ascii_lowercase());
                }
                Some("--annotations") if notes.is_none() => notes = Some(PathBuf::from(&arg[1])),
                _ => return Err(USAGE.into()),
            }
        }
        Ok(Self {
            drawing: drawing.ok_or(USAGE)?,
            expected,
            notes,
        })
    }
    fn load(&self) -> Res<Page> {
        let file = checked_file(&self.drawing, false)?;
        let scene = reader::open_pinned(&file, self.expected.as_deref())?;
        let mut page = Page::new(scene, p(1024., 768.));
        if let Some(notes) = &self.notes {
            let path = checked_file(notes, true)?;
            page.journal
                .load(&page.s, &path)
                .map_err(|e| format!("授权标注读取失败。{e}"))?;
            page.annotation = Some(path);
        }
        Ok(page)
    }
}
struct Server {
    scope: Scope,
    page: Option<Page>,
    t3_audit: Option<crate::t3::Audit>,
}
struct Reply {
    data: Value,
    image: Option<String>,
}
impl Reply {
    fn data(data: Value) -> Self {
        Self { data, image: None }
    }
}
impl Server {
    fn call(&mut self, name: &str, args: &Value) -> Res<Reply> {
        catalog::validate(name, args)?;
        // Lazy load once. All entity indices, annotations and scale belong to this immutable snapshot.
        if self.page.is_none() {
            self.page = Some(self.scope.load()?)
        }
        let d = self.page.as_ref().ok_or("未能载入图纸。")?;
        let mut reply = match name {
            "cad_open" => Reply::data(query::summary(d)),
            "cad_layers" => Reply::data(query::layers(d, args)?),
            "cad_entities" => Reply::data(query::entities(d, args)?),
            "cad_entity" => Reply::data(query::entity(d, args)?),
            "cad_proxy_report" => Reply::data(query::proxy_report(d, args)?),
            "cad_t3_audit" => {
                if self.t3_audit.is_none() {
                    let path = checked_file(&self.scope.drawing, false)?;
                    if path != d.s.src {
                        return Err("授权原图路径已更改。".into());
                    }
                    self.t3_audit = Some(crate::t3::audit(&path, &d.s.hash)?);
                }
                let a = self.t3_audit.as_ref().ok_or("缺少预检结果。")?;
                let blocked = catalog::flag_on(args, "blockedOnly");
                let entries = a
                    .objects
                    .iter()
                    .filter(|v| !blocked || !v.blockers.is_empty())
                    .collect::<Vec<_>>();
                let (slice, mut fields) = query::page_range(args, entries.len(), 25)?;
                fields["status"] = json!(a.state());
                fields["reviewRequired"] = json!(true);
                fields["scope"] =
                    json!("drawing_entity_definitions_including_blocks_and_paper_space");
                fields["tchEntities"] = json!(a.objects.len());
                fields["blocked"] = json!(a.blocked);
                fields["projectedPrimitives"] = json!(a.generated);
                fields["otherProxies"] = json!(a.other_proxy_entities);
                fields["xrefCount"] = json!(a.external_references.len());
                fields["blockers"] = json!(a.blockers.iter().take(40).collect::<Vec<_>>());
                fields["objects"] = json!(&entries[slice]);
                Reply::data(fields)
            }
            "cad_annotations" => Reply::data(query::annotations(d, args)?),
            "cad_spaces" => Reply::data(query::spaces(d, args)?),
            "cad_measure_fill" => Reply::data(query::fill(d, args)?),
            "cad_similar" => Reply::data(query::similar(d, args)?),
            "cad_pattern" => Reply::data(query::pattern(d, args)?),
            "cad_frames" => Reply::data(query::frames(d, args)?),
            "cad_table" => Reply::data(query::table(d, args)?),
            "cad_statistics" => Reply::data(query::statistics(d, args)?),
            "cad_snap" => Reply::data(geometry::snap(d, args)?),
            "cad_measure" => Reply::data(geometry::measure(d, args)?),
            "cad_bim_geometry" => Reply::data(geometry::bim(d, args)?),
            "cad_model3d" => spatial::call(self.page.as_mut().unwrap(), args)?,
            "cad_preview" => geometry::preview(self.page.as_mut().unwrap(), args)?,
            _ => return Err("未知的工具。".into()),
        };
        let d = self.page.as_ref().unwrap();
        reply.data["source"] = json!({"file":d.s.name,"sha256":d.s.hash,"space":if name=="cad_t3_audit" {"drawing_definition_metadata"} else if name=="cad_model3d" {"model_xyz"} else {"model_xy"},"drawingUnit":d.s.unit().0,
       "mmPerUnit":d.scale().mm,"scaleSource":if d.mm_override(){"saved_calibration"}else if d.scale().mm.is_some(){"drawing"}else{"unknown"},
       "annotationsLoaded":d.annotation.is_some()});
        if name == "cad_model3d" {
            reply.data["source"]["mmPerUnit"] = json!(d.s.unit().1);
            reply.data["source"]["scaleSource"] = json!(if d.s.unit().1.is_some() {
                "drawing"
            } else {
                "unknown"
            });
        }
        Ok(reply)
    }
}
pub fn serve(args: &[OsString]) -> Res<()> {
    let scope = Scope::parse(args)?;
    std::thread::Builder::new()
        .name("tuyue-mcp".into())
        .stack_size(24 * 1024 * 1024)
        .spawn(move || {
            protocol::run(Server {
                scope,
                page: None,
                t3_audit: None,
            })
        })
        .map_err(|e| e.to_string())?
        .join()
        .map_err(|_| "MCP 读取线程意外退出。".to_string())?
}
