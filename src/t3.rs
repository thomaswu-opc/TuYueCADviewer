//! Whole-database TCH audit and conservative conversion. A T3 DWG is a
//! compatibility deliverable, not a different AC10xx file version.
use crate::{
    reader::{self, Res},
    studio::{Jump, Report, Sheet},
    t3_check, t3_primitives,
};
use acadrust::{
    CadDocument, DwgReader, DwgWriter, EntityType as E, Handle, classes::DxfClass,
    entities::ExtendedEntityData as X,
};
use serde::Serialize;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    io::{Cursor, Read, Write},
    path::Path,
    sync::Arc,
};

pub const MAX_INPUT: u64 = 1024 * 1024 * 1024;
pub fn read_new(path: &Path) -> Res<Vec<u8>> {
    if !path
        .extension()
        .is_some_and(|v| v.eq_ignore_ascii_case("dwg"))
    {
        return Err("此操作只接受原始 DWG 图纸。".into());
    }
    let file = fs::File::open(path).map_err(|e| format!("无法打开 DWG。{e}"))?;
    if !file
        .metadata()
        .is_ok_and(|m| m.is_file() && (16..=MAX_INPUT).contains(&m.len()))
    {
        return Err("DWG 文件为空、过短或超过 1 GiB。".into());
    }
    let mut bytes = Vec::new();
    file.take(MAX_INPUT + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_INPUT
        || !bytes.starts_with(b"AC")
        || bytes.len() < 16
        || !bytes[2..6].iter().all(u8::is_ascii_digit)
    {
        return Err("文件头不是受支持的 DWG，无法进行 T3 处理。".into());
    }
    Ok(bytes)
}
pub fn source(path: &Path, expected: &str) -> Res<Vec<u8>> {
    let bytes = read_new(path)?;
    if reader::sha(&bytes)? != expected {
        return Err("磁盘原图已更改，请重新打开。".into());
    }
    Ok(bytes)
}
pub fn fresh(path: &Path, bytes: &[u8], ext: &str) -> Res<()> {
    if !path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(ext))
        || !path
            .file_name()
            .is_some_and(|n| !n.to_string_lossy().contains(':'))
    {
        return Err(format!("请选择新的 .{ext} 文件。"));
    }
    // Write alongside the target. A process interruption must not leave
    // a partial DWG where an external converter or the user expects one.
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_WRITE_THROUGH, MoveFileExW};
    if path
        .try_exists()
        .map_err(|e| format!("不能确认新文件名。{e}"))?
    {
        return Err("仅新建文件，不能覆盖原图或已有结果。".into());
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let partial = path.with_file_name(format!(".tyt3-{:x}-{stamp:x}.tmp", std::process::id()));
    let mut file = fs::File::create_new(&partial).map_err(|e| format!("无法新建临时文件。{e}"))?;
    let result = file.write_all(bytes).and_then(|_| file.sync_all());
    drop(file);
    let publish = result.and_then(|_| {
        let wide = |p: &Path| {
            p.as_os_str()
                .encode_wide()
                .chain(Some(0))
                .collect::<Vec<_>>()
        };
        let (name, dest) = (wide(&partial), wide(path));
        // No MOVEFILE_REPLACE_EXISTING, even if another writer won the race.
        if unsafe { MoveFileExW(name.as_ptr(), dest.as_ptr(), MOVEFILE_WRITE_THROUGH) } == 0 {
            Err(std::io::Error::last_os_error())
        } else {
            Ok(())
        }
    });
    if let Err(e) = publish {
        let _ = fs::remove_file(&partial);
        return Err(format!("另存失败，未覆盖已有文件。{e}"));
    }
    Ok(())
}

pub struct Source {
    pub doc: CadDocument,
    pub hash: String,
    pub version: String,
    pub skipped: usize,
    pub recovered: usize,
    pub notices: Vec<String>,
}
pub fn parse(bytes: Vec<u8>) -> Res<Source> {
    let hash = reader::sha(&bytes)?;
    let out = DwgReader::from_stream(Cursor::new(bytes))
        .read_with_stats()
        .map_err(|e| format!("无法解析 DWG 结构。{e}"))?;
    let st = out.stats;
    if out.document.entities().count() > 2_000_000 {
        return Err("图元数超过整图转换限制。".into());
    }
    Ok(Source {
        doc: out.document,
        hash,
        version: st.source_version,
        skipped: st.skipped_source_records as usize,
        recovered: st.recovered_errors as usize,
        notices: st
            .diagnostics
            .iter()
            .take(100)
            .map(|d| format!("{}  {}", d.code, d.message))
            .collect(),
    })
}

fn tch_name(name: &str) -> bool {
    let n = name.trim().to_ascii_uppercase();
    n.starts_with("TCH_") || n.starts_with("TARCH_") || n.starts_with("TCHDB_")
}
fn vendor(c: &DxfClass) -> bool {
    let app = c.application_name.to_ascii_uppercase();
    tch_name(&c.dxf_name)
        || app.contains("TCH_KERN")
        || app.contains("TANGENT.COM.CN")
        || app.contains("天正")
        || app.starts_with("TARCH")
}
pub struct Classes<'a> {
    doc: &'a CadDocument,
    by_number: HashMap<i32, &'a DxfClass>,
}
impl<'a> Classes<'a> {
    pub fn new(doc: &'a CadDocument) -> Self {
        let mut by_number = HashMap::new();
        for c in doc
            .classes
            .iter()
            .filter(|c| c.class_number >= 500 && c.is_an_entity)
        {
            by_number.insert(c.class_number as i32, c);
        }
        Self { doc, by_number }
    }
    pub fn target<'b>(&'b self, e: &'b E) -> Option<(&'b str, &'b str)> {
        let name = reader::proxy_name(e)?;
        let mut class = self.doc.classes.get_by_name(name);
        if class.is_none() || name.is_empty() || name.eq_ignore_ascii_case("ACAD_PROXY_ENTITY") {
            let key = match e {
                E::Unknown(u) => u.dwg_type_code as i32,
                E::Extended(ex) => match &ex.data {
                    X::Proxy(p) => p.class_id,
                    _ => -1,
                },
                _ => -1,
            };
            if let Some(&known) = self.by_number.get(&key)
                && (name.is_empty()
                    || name.eq_ignore_ascii_case("ACAD_PROXY_ENTITY")
                    || name.eq_ignore_ascii_case("AcDbProxyEntity")
                    || name.eq_ignore_ascii_case(&known.cpp_class_name))
            {
                class = Some(known);
            }
        }
        if let Some(c) = class
            && vendor(c)
        {
            return Some((&c.dxf_name, &c.cpp_class_name));
        }
        tch_name(name).then_some((name, ""))
    }
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub handle: String,
    pub class: String,
    pub layer: String,
    pub owner: String,
    pub hidden: bool,
    pub cache_bytes: usize,
    pub geometry_count: usize,
    pub blockers: Vec<String>,
    pub warnings: Vec<String>,
    pub output_handles: Vec<String>,
}
#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Audit {
    pub source_sha256: String,
    pub version: String,
    pub unit_code: i16,
    pub skipped_records: usize,
    pub recovered_errors: usize,
    pub other_proxy_entities: usize,
    pub external_references: Vec<String>,
    pub objects: Vec<Entry>,
    pub blocked: usize,
    pub generated: usize,
    pub classes: BTreeMap<String, usize>,
    pub notes: Vec<String>,
    pub blockers: Vec<String>,
}
impl Audit {
    pub fn state(&self) -> &'static str {
        if !self.blockers.is_empty() || self.blocked > 0 {
            "native_required"
        } else if self.objects.is_empty() {
            "no_tch_identified"
        } else {
            "cache_eligible"
        }
    }
    pub fn title(&self) -> &'static str {
        match self.state() {
            "no_tch_identified" => "未识别到天正实体",
            "cache_eligible" => "可尝试离线转普通 DWG",
            _ => "需要专业导出或复核源图",
        }
    }
    pub fn report(&self) -> Report {
        let mut r = Report::new(
            "天正 T3 预检",
            format!(
                "{} · {} 个对象，{} 个受阻",
                self.title(),
                self.objects.len(),
                self.blocked
            ),
        );
        let mut head = Sheet::new("T3 预检", &["项目", "数值或说明"]);
        for (key, value) in [
            ("建议", self.title().to_owned()),
            ("原图 SHA-256", self.source_sha256.clone()),
            ("版本", self.version.clone()),
            ("图纸单位代码", self.unit_code.to_string()),
            ("天正类数", self.classes.len().to_string()),
            ("天正实体", self.objects.len().to_string()),
            ("不能离线替换", self.blocked.to_string()),
            ("预计普通图元", self.generated.to_string()),
            ("其他代理实体", self.other_proxy_entities.to_string()),
            ("外部参照", self.external_references.len().to_string()),
            ("跳过记录", self.skipped_records.to_string()),
            ("恢复错误", self.recovered_errors.to_string()),
        ] {
            head.push(vec![key.into(), value.into()]);
        }
        r.row(
            self.title(),
            format!(
                "{} 类 · {} 个实体 · 按块定义统计，含关闭和冻结层",
                self.classes.len(),
                self.objects.len()
            ),
            Jump::None,
        );
        for s in &self.blockers {
            r.row("整图阻断", s, Jump::None);
            r.color(0xb24c25);
            head.push(vec!["阻断".into(), s.into()])
        }
        for s in &self.external_references {
            head.push(vec!["外部参照".into(), s.into()]);
        }
        for s in &self.notes {
            head.push(vec!["提示".into(), s.into()]);
        }
        if self.other_proxy_entities > 0 {
            r.row(
                "另有其他自定义实体",
                format!(
                    "{} 个未按天正对象处理，需单独核对",
                    self.other_proxy_entities
                ),
                Jump::None,
            )
        }
        if !self.external_references.is_empty() {
            r.row(
                "存在外部参照",
                format!(
                    "{} 处。只处理主图，外参应单独转换",
                    self.external_references.len()
                ),
                Jump::None,
            )
        }
        if self.unit_code == 0 {
            r.row(
                "原图未指定单位",
                "先用已知尺寸校准，禁止直接推定为毫米",
                Jump::None,
            )
        }
        r.table(head);
        let mut rows = Sheet::new(
            "天正对象",
            &[
                "原始句柄",
                "天正类",
                "所属块或空间",
                "图层",
                "源隐藏",
                "缓存字节",
                "普通图元",
                "阻断原因",
                "待核对",
                "普通图元句柄",
            ],
        );
        let mut links = Sheet::new(
            "对象对应关系",
            &["原始句柄", "原始类", "所属块或空间", "普通图元句柄"],
        );
        for item in self
            .objects
            .iter()
            .filter(|v| !v.blockers.is_empty())
            .chain(self.objects.iter().filter(|v| v.blockers.is_empty()))
        {
            let errors = item.blockers.join("，");
            let warnings = item.warnings.join("，");
            let handles = if item.output_handles.len() > 400 {
                "详见对象对应关系".into()
            } else {
                item.output_handles.join(",")
            };
            rows.push(vec![
                item.handle.clone().into(),
                (&item.class).into(),
                (&item.owner).into(),
                (&item.layer).into(),
                (if item.hidden { "是" } else { "否" }).into(),
                item.cache_bytes.into(),
                item.geometry_count.into(),
                (&errors).into(),
                (&warnings).into(),
                handles.into(),
            ]);
            for h in &item.output_handles {
                links.push(vec![
                    (&item.handle).into(),
                    (&item.class).into(),
                    (&item.owner).into(),
                    h.into(),
                ]);
            }
            if r.rows.len() < 800 {
                let why = if !errors.is_empty() {
                    errors.clone()
                } else if !warnings.is_empty() {
                    warnings
                } else {
                    format!("可展开 {} 个普通图元", item.geometry_count)
                };
                r.row(
                    format!("#{}  {}  ·  {}", item.handle, item.class, item.layer),
                    format!("{}  ·  {why}", item.owner),
                    Jump::None,
                );
                if !errors.is_empty() {
                    r.color(0xb24c25)
                }
            }
        }
        if self.objects.len() > 790 {
            r.row("仅显示前 800 行", "导出 Excel 查看完整清单", Jump::None);
        }
        r.table(rows);
        if !links.rows.is_empty() {
            r.table(links)
        }
        r
    }
}

struct Change {
    slot: usize,
    id: Handle,
    owner: Handle,
    parts: Vec<E>,
}
fn plan(source: &Source, retain: bool) -> Res<(Audit, Vec<Change>)> {
    let doc = &source.doc;
    let classes = Classes::new(doc);
    let mut a = Audit {
        source_sha256: source.hash.clone(),
        version: source.version.clone(),
        unit_code: doc.header.insertion_units,
        skipped_records: source.skipped,
        recovered_errors: source.recovered,
        notes: source.notices.clone(),
        ..Default::default()
    };
    if source.skipped > 0 || source.recovered > 0 {
        a.blockers.push(format!(
            "原图跳过 {} 条记录，恢复 {} 项错误，不能保证所有对象已读取",
            source.skipped, source.recovered
        ));
    }
    let mut owners = HashMap::new();
    for b in doc.block_records.iter() {
        owners.insert(b.handle, b);
        if b.flags.is_xref || b.flags.is_xref_overlay {
            a.external_references.push(b.name.clone())
        }
    }
    let mut target_handles = HashSet::new();
    let mut work = Vec::new();
    let mut bytes = 0usize;
    for e in doc.entities() {
        let Some((name, cpp)) = classes.target(e) else {
            if reader::proxy_name(e).is_some() {
                a.other_proxy_entities += 1
            }
            continue;
        };
        if a.objects.len() >= 100_000 {
            return Err("整图超过 10 万个天正对象，请分图或使用专业导出。".into());
        }
        let c = e.common();
        let owner = owners.get(&c.owner_handle).copied();
        let hidden = c.invisible
            || doc
                .layers
                .get(&c.layer)
                .is_some_and(|l| l.is_off() || l.is_frozen());
        let mut entry = Entry {
            handle: reader::handle(c.handle),
            class: name.into(),
            owner: owner.map_or_else(|| "未归属".into(), |b| b.name.clone()),
            layer: c.layer.clone(),
            hidden,
            ..Default::default()
        };
        *a.classes.entry(name.to_string()).or_default() += 1;
        if c.handle.is_null() || !target_handles.insert(c.handle) {
            entry.blockers.push("原始句柄为空或重复".into())
        }
        if owner.is_none() {
            entry.blockers.push("未找到所属空间或块定义".into())
        }
        if let Some(b) = owner
            && (b.flags.is_xref || b.flags.is_xref_overlay || b.flags.is_external)
        {
            entry
                .blockers
                .push("外参内部对象，需单独转换对应外参".into())
        }
        if doc.layers.get(&c.layer).is_none() {
            entry.blockers.push("原始图层不存在".into())
        }
        let raw = t3_primitives::graphics(e);
        entry.cache_bytes = raw.as_deref().map_or(0, <[u8]>::len);
        bytes = bytes.saturating_add(entry.cache_bytes);
        if bytes > 384 * 1024 * 1024 {
            return Err("天正缓存合计超过 384 MiB，请改用专业导出。".into());
        }
        match raw.as_deref() {
            None => entry
                .blockers
                .push("没有完整显示缓存，需天正解释器或兼容转换器".into()),
            Some(raw) if entry.blockers.is_empty() => {
                match t3_primitives::explode(e, raw, &doc.header.code_page, name, cpp) {
                    Ok(out) => {
                        entry.geometry_count = out.pieces.len();
                        a.generated += entry.geometry_count;
                        if a.generated > 400_000 {
                            return Err("预计展开超过 40 万个普通图元，请分区处理。".into());
                        }
                        entry.warnings = out.warnings.into_iter().map(str::to_string).collect();
                        if retain {
                            work.push(Change {
                                slot: a.objects.len(),
                                id: c.handle,
                                owner: c.owner_handle,
                                parts: out.pieces,
                            })
                        }
                    }
                    Err(error) => entry.blockers.push(error),
                }
            }
            _ => {}
        }
        if !entry.blockers.is_empty() {
            a.blocked += 1
        }
        a.objects.push(entry);
    }
    // A second pass over membership avoids O(number of proxies × block size).
    let mut membership = HashMap::new();
    for br in doc.block_records.iter() {
        for h in &br.entity_handles {
            if target_handles.contains(h) {
                if membership.insert(*h, br.handle).is_some() {
                    a.blockers
                        .push(format!("句柄 #{} 在块中重复出现", reader::handle(*h)))
                }
            }
        }
    }
    if target_handles.iter().any(|h| {
        doc.get_entity(*h)
            .is_none_or(|e| membership.get(h) != Some(&e.common().owner_handle))
    }) {
        a.blockers.push("天正图元的块归属与成员表不一致".into())
    }
    for c in doc
        .classes
        .iter()
        .filter(|c| c.is_an_entity && vendor(c) && c.instance_count > 0)
    {
        let seen = a
            .classes
            .iter()
            .filter(|(n, _)| n.eq_ignore_ascii_case(&c.dxf_name))
            .map(|(_, v)| *v)
            .sum::<usize>();
        if seen == 0 && a.other_proxy_entities > 0 {
            a.blockers.push(format!(
                "类表声明 {} 有实例，但未能匹配实体，存在未识别代理",
                c.dxf_name
            ));
        } else if seen != c.instance_count as usize {
            a.notes.push(format!(
                "类表 {} 声明 {} 项，实际扫描 {seen} 项，需核对",
                c.dxf_name, c.instance_count
            ));
        }
    }
    if a.other_proxy_entities > 0 {
        a.notes
            .push("其他厂商代理未展开。清单只对识别为天正的实体负责。".into());
    }
    if a.unit_code == 0 {
        a.notes.push("原图未指定单位，不能默认按毫米建模。".into());
    }
    if !a.external_references.is_empty() {
        a.notes
            .push("不读取、绑定或重写外部参照文件。请同时核对外参路径和其中的天正对象。".into());
    }
    Ok((a, work))
}
pub fn audit(path: &Path, hash: &str) -> Res<Audit> {
    plan(&parse(source(path, hash)?)?, false).map(|v| v.0)
}

pub struct Conversion {
    pub audit: Audit,
    pub checked: Option<crate::interchange::Checked>,
}
impl Conversion {
    pub fn report(&self) -> Report {
        let mut r = self.audit.report();
        if let Some(ref checked) = self.checked {
            r.title = "T3 兼容副本 · 图阅离线转换".into();
            r.subtitle = format!(
                "{} 个天正实体 → {} 个普通图元 · 回读提示 {}",
                self.audit.objects.len(),
                self.audit.generated,
                checked.alerts
            );
            r.rows.clear();
            r.row(
                "已检查普通图元和空间归属",
                "基于显示缓存展开，未使用天正原生导出。请核对显示与工程数量。",
                Jump::None,
            );
            for v in &self.audit.objects {
                if r.rows.len() >= 600 {
                    break;
                }
                r.row(
                    format!("#{}  {}  →  {} 个图元", v.handle, v.class, v.geometry_count),
                    format!("{} · {}  {}", v.owner, v.layer, v.warnings.join("，")),
                    Jump::None,
                );
            }
            r.sheets.extend(checked.report.sheets.iter().cloned());
            r.rows.extend(checked.report.rows.iter().take(180).cloned());
        }
        r
    }
}
pub fn convert(src: &Path, expected: &str) -> Res<Conversion> {
    let input = parse(source(src, expected)?)?;
    let (mut audit, work) = plan(&input, true)?;
    if audit.state() != "cache_eligible" {
        return Ok(Conversion {
            audit,
            checked: None,
        });
    }
    let mut doc = input.doc;
    let mut additions: HashMap<Handle, Vec<Handle>> = HashMap::new();
    let mut generated = HashSet::new();
    let mut touched = HashSet::new();
    for change in work {
        let row = &mut audit.objects[change.slot];
        let mut parts = change.parts.into_iter();
        let first = parts.next().ok_or("替换记录没有几何，已取消。")?;
        if first.common().handle != change.id
            || first.common().owner_handle != change.owner
            || doc.replace_entity_arc(change.id, Arc::new(first)).is_none()
        {
            return Err(format!("无法保留 #{} 句柄和块归属。", row.handle));
        }
        row.output_handles.push(row.handle.clone());
        if !generated.insert(change.id) {
            return Err("原始句柄冲突。".into());
        }
        touched.insert(change.owner);
        let extra = additions.entry(change.id).or_default();
        for piece in parts {
            if !piece.common().handle.is_null() || piece.common().owner_handle != change.owner {
                return Err("新图元归属无效。".into());
            }
            let h = doc
                .add_entity(piece)
                .map_err(|e| format!("无法增加普通图元。{e}"))?;
            if !generated.insert(h) {
                return Err("普通图元句柄冲突。".into());
            }
            extra.push(h);
            row.output_handles.push(reader::handle(h));
        }
    }
    if generated.len() != audit.generated {
        return Err("普通图元总数与预检不一致，停止保存。".into());
    }
    // add_entity appends siblings to their owning block. Relocate them next
    // to the original drawing slot without changing other members' order.
    for block in doc
        .block_records
        .iter_mut()
        .filter(|b| touched.contains(&b.handle))
    {
        let old = std::mem::take(&mut block.entity_handles);
        let mut ordered = Vec::with_capacity(old.len());
        for h in &old {
            if let Some(parts) = additions.get(h) {
                ordered.push(*h);
                ordered.extend_from_slice(parts);
            } else if !generated.contains(h) {
                ordered.push(*h)
            }
        }
        if ordered.len() != old.len() {
            return Err("块成员数量异常，停止保存。".into());
        }
        block.entity_handles = ordered;
        block.preview_data.clear();
    }
    // Class numbers are positional DWG metadata. Removing an unused entry
    // would renumber unrelated vendor classes, so only clear instance counts.
    for name in audit.classes.keys() {
        if let Some(entry) = doc.classes.get_mut_by_name(name) {
            entry.instance_count = 0
        }
    }
    let proof = t3_check::Proof::capture(&doc, generated)?;
    let notes = crate::cad_io::writer_notes(&doc);
    let out =
        DwgWriter::write_to_vec(&doc).map_err(|e| format!("DWG 编码失败，请改用专业导出。{e}"))?;
    let checked =
        crate::interchange::readback_validated(&doc, out, true, notes, move |d| proof.verify(d))?;
    Ok(Conversion {
        audit,
        checked: Some(checked),
    })
}

fn cli_action(args: &[std::ffi::OsString]) -> Res<(i32, serde_json::Value)> {
    use serde_json::json;
    let command = args.first().and_then(|s| s.to_str()).unwrap_or("");
    let src = Path::new(&args[1]);
    let hash = reader::sha(&read_new(src)?)?;
    let mut out = json!({"schema":"tuyue.t3.v1","operation":command,"sourceSha256":hash,"reviewRequired":true});
    let code = match command {
        "--t3-audit" => {
            let a = audit(src, &hash)?;
            out["status"] = json!(a.state());
            out["audit"] = json!(&a);
            if a.state() == "native_required" { 3 } else { 0 }
        }
        "--t3-export" => {
            let c = convert(src, &hash)?;
            out["audit"] = json!(&c.audit);
            if let Some(checked) = c.checked {
                out["status"] = json!("cache_converted");
                out["mode"] = json!("graphics_cache");
                out["readbackNotices"] = json!(checked.alerts);
                out["outputSha256"] = json!(reader::sha(&checked.bytes)?);
                fresh(Path::new(&args[2]), &checked.bytes, "dwg")?;
                0
            } else {
                out["status"] = json!(c.audit.state());
                3
            }
        }
        "--t3-check" => {
            let result = t3_check::compare(src, &hash, Path::new(&args[2]))?;
            out["status"] = json!(result.status);
            out["comparison"] = json!(&result);
            match result.status {
                "blocked" => 3,
                "review" => 4,
                _ => 0,
            }
        }
        _ => return Err("无法识别 T3 子命令。".into()),
    };
    Ok((code, out))
}
pub fn cli(args: &[std::ffi::OsString]) -> i32 {
    let ok = matches!(
        (args.first().and_then(|a| a.to_str()), args.len()),
        (Some("--t3-audit"), 3) | (Some("--t3-export" | "--t3-check"), 4)
    );
    if !ok {
        eprintln!(
            "--t3-audit input.dwg report.json | --t3-export input.dwg output.dwg report.json | --t3-check input.dwg candidate.dwg report.json"
        );
        return 2;
    }
    let report = Path::new(args.last().unwrap());
    if !report
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("json"))
        || !report
            .file_name()
            .is_some_and(|v| !v.to_string_lossy().contains(':'))
    {
        return 2;
    }
    // Reserve the report before doing any conversion. Never overwrite a user file.
    let Ok(mut f) = fs::File::create_new(report) else {
        return 2;
    };
    let (code, data) = match std::panic::catch_unwind(|| cli_action(args)) {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => (
            2,
            serde_json::json!({"schema":"tuyue.t3.v1","status":"error","message":e}),
        ),
        Err(_) => (
            2,
            serde_json::json!({"schema":"tuyue.t3.v1","status":"error","message":"图纸读写异常，停止处理"}),
        ),
    };
    if serde_json::to_writer_pretty(&mut f, &data).is_err() || f.sync_all().is_err() {
        return 2;
    }
    code
}

pub fn batch(paths: Vec<std::path::PathBuf>, destination: &Path) -> Res<(String, Report)> {
    use zip::{ZipWriter, write::SimpleFileOptions};
    if paths.is_empty() || paths.len() > 64 {
        return Err("一次选择 1 至 64 张 DWG。".into());
    }
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let opt = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let mut manifest = String::from(
        "\u{feff}序号,图纸,处理结果,天正图元,受阻图元,预计普通图元,回读提示,输出路径,详情\r\n",
    );
    let mut report = Report::new("天正 T3 批量离线转换", "原图未修改");
    let mut sh = Sheet::new(
        "批次",
        &[
            "序号",
            "图纸",
            "处理结果",
            "天正实体",
            "受阻",
            "普通图元",
            "回读提示",
            "输出路径",
            "报告",
        ],
    );
    let mut total = 0usize;
    let mut count = 0usize;
    let csv = |s: &str| {
        let mut s = s.replace(['\r', '\n', '\t'], " ");
        if s.trim_start().starts_with(['=', '+', '-', '@']) {
            s.insert(0, '\'')
        }
        format!("\"{}\"", s.replace('"', "\"\""))
    };
    for (i, path) in paths.iter().enumerate() {
        let no = i + 1;
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        let prefix = format!("{no:03}");
        let info = format!("{prefix}/report.json");
        let (mut saved, mut n, mut blocked, mut estimated, mut alerts) =
            (String::new(), 0usize, 0usize, 0usize, 0usize);
        let mut status: String;
        let mut row =
            serde_json::json!({"schema":"tuyue.t3.v1","input":name,"reviewRequired":true});
        let result = std::panic::catch_unwind(|| -> Res<Conversion> {
            let hash = reader::sha(&read_new(path)?)?;
            convert(path, &hash)
        })
        .unwrap_or_else(|_| Err("读取或转写异常".into()));
        match result {
            Err(e) => {
                status = "处理失败".into();
                row["error"] = serde_json::json!(e);
            }
            Ok(result) => {
                n = result.audit.objects.len();
                blocked = result.audit.blocked;
                estimated = result.audit.generated;
                status = result.audit.title().into();
                row["audit"] = serde_json::json!(&result.audit);
                if let Some(checked) = result.checked {
                    alerts = checked.alerts;
                    total = total.saturating_add(checked.bytes.len());
                    if total > 640 * 1024 * 1024 {
                        return Err("批量输出超过 640 MiB，请减少单批文件数。".into());
                    }
                    let stem: String = path
                        .file_stem()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .chars()
                        .filter(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '#'))
                        .take(64)
                        .collect();
                    saved = format!("{prefix}/{stem}_t3.dwg");
                    zip.start_file(&saved, opt).map_err(|e| e.to_string())?;
                    zip.write_all(&checked.bytes).map_err(|e| e.to_string())?;
                    row["outputSha256"] = serde_json::json!(reader::sha(&checked.bytes)?);
                    row["readbackNotices"] = serde_json::json!(alerts);
                    status = "已按显示缓存转换，待人工复核".into();
                    count += 1;
                }
            }
        }
        row["result"] = serde_json::json!(&status);
        let data = serde_json::to_vec_pretty(&row).map_err(|e| e.to_string())?;
        total = total.saturating_add(data.len());
        if total > 640 * 1024 * 1024 {
            return Err("输出数据量过大，请分批转换。".into());
        }
        zip.start_file(&info, opt).map_err(|e| e.to_string())?;
        zip.write_all(&data).map_err(|e| e.to_string())?;
        manifest.push_str(&format!(
            "{no},{},{},{n},{blocked},{estimated},{alerts},{},{}\r\n",
            csv(&name),
            csv(&status),
            csv(&saved),
            csv(&info)
        ));
        report.row(
            format!("{no:02}  {name}"),
            format!("{status} · {n} 个对象，{blocked} 个受阻"),
            Jump::None,
        );
        if saved.is_empty() {
            report.color(0xb24c25)
        }
        sh.push(vec![
            no.into(),
            name.into(),
            status.into(),
            n.into(),
            blocked.into(),
            estimated.into(),
            alerts.into(),
            saved.into(),
            info.into(),
        ]);
    }
    zip.start_file("index.csv", opt)
        .map_err(|e| e.to_string())?;
    zip.write_all(manifest.as_bytes())
        .map_err(|e| e.to_string())?;
    fresh(
        destination,
        &zip.finish().map_err(|e| e.to_string())?.into_inner(),
        "zip",
    )?;
    let msg = format!(
        "已写入 {count}/{} 张兼容图纸。未输出的文件请查看 ZIP 内的 index.csv 和逐图报告。",
        paths.len()
    );
    report.subtitle = msg.clone();
    report.table(sh);
    Ok((msg, report))
}
