//! In-memory readback before replacing an export. Compares table and model
//! inventories from one encoder/decoder pair. This is not independent CAD validation.
use crate::{
    measure::num,
    reader::Res,
    studio::{Jump, Report, Sheet},
};
use acadrust::{CadDocument, DwgReader, DxfReader, DxfVersion, EntityType as E};
use std::{
    collections::{BTreeMap, BTreeSet},
    hash::{Hash, Hasher},
    io::Cursor,
    sync::Arc,
};

struct Inventory {
    version: DxfVersion,
    units: i16,
    model: usize,
    layers: BTreeSet<String>,
    kinds: BTreeMap<String, usize>,
    block_refs: BTreeMap<String, usize>,
    text: BTreeMap<u64, usize>,
    caches: usize,
    paper: usize,
    lines: usize,
    lengths: f64,
    circles: usize,
    radii: f64,
    anchors: Option<[f64; 4]>,
}
impl Inventory {
    fn capture(doc: &CadDocument) -> Self {
        let mut s = Self {
            version: doc.version,
            units: doc.header.insertion_units,
            model: 0,
            layers: doc.layers.iter().map(|l| l.name.to_lowercase()).collect(),
            kinds: BTreeMap::new(),
            block_refs: BTreeMap::new(),
            text: BTreeMap::new(),
            caches: 0,
            paper: doc
                .block_records
                .iter()
                .filter(|b| b.is_paper_space())
                .count(),
            lines: 0,
            lengths: 0.,
            circles: 0,
            radii: 0.,
            anchors: None,
        };
        let mut mark = |x: f64, y: f64| {
            if x.is_finite() && y.is_finite() {
                let rect = s.anchors.get_or_insert([x, y, x, y]);
                rect[0] = rect[0].min(x);
                rect[1] = rect[1].min(y);
                rect[2] = rect[2].max(x);
                rect[3] = rect[3].max(y);
            }
        };
        for it in doc.model_space_entities() {
            if matches!(it, E::Block(_) | E::BlockEnd(_) | E::Seqend(_)) {
                continue;
            }
            s.model += 1;
            *s.kinds
                .entry(it.as_entity().entity_type().to_string())
                .or_default() += 1;
            match it {
                E::Line(l) => {
                    s.lines += 1;
                    mark(l.start.x, l.start.y);
                    mark(l.end.x, l.end.y);
                    s.lengths += (l.start.x - l.end.x).hypot(l.start.y - l.end.y);
                }
                E::Circle(c) => {
                    s.circles += 1;
                    s.radii += c.radius;
                    mark(c.center.x, c.center.y);
                }
                E::Arc(a) => {
                    s.circles += 1;
                    s.radii += a.radius;
                    mark(a.center.x, a.center.y);
                }
                E::Text(t) => mark(t.insertion_point.x, t.insertion_point.y),
                E::MText(t) => mark(t.insertion_point.x, t.insertion_point.y),
                E::LwPolyline(poly) => {
                    for v in &poly.vertices {
                        mark(v.location.x, v.location.y);
                    }
                }
                E::Insert(ins) => {
                    *s.block_refs
                        .entry(ins.block_name.to_lowercase())
                        .or_default() += 1;
                }
                _ => {}
            }
        }
        for it in doc.entities() {
            if it
                .common()
                .graphic_data
                .as_ref()
                .is_some_and(|d| !d.is_empty())
            {
                s.caches += 1;
            }
            let text = match it {
                E::Text(t) => &t.value,
                E::MText(t) => &t.value,
                _ => continue,
            };
            // These process-local keys compare multiplicities without retaining another copy of long strings.
            let mut h = std::collections::hash_map::DefaultHasher::new();
            text.hash(&mut h);
            *s.text.entry(h.finish()).or_default() += 1;
        }
        s
    }
}
pub struct Checked {
    pub bytes: Arc<[u8]>,
    pub report: Report,
    pub alerts: usize,
}
fn close(a: f64, b: f64) -> bool {
    a.is_finite() && b.is_finite() && (a - b).abs() <= 1e-8 + 1e-12 * a.abs().max(b.abs())
}
pub fn readback(doc: &CadDocument, bytes: Vec<u8>, dwg: bool, writer: Vec<String>) -> Res<Checked> {
    readback_validated(doc, bytes, dwg, writer, |_| Ok(()))
}
pub fn readback_validated(
    doc: &CadDocument,
    bytes: Vec<u8>,
    dwg: bool,
    writer: Vec<String>,
    validate: impl FnOnce(&CadDocument) -> Res<()> + Send + 'static,
) -> Res<Checked> {
    let format = if dwg { "DWG" } else { "DXF" };
    let before = Inventory::capture(doc);
    let payload: Arc<[u8]> = bytes.into();
    let copy = payload.clone();
    let (after, diagnostics) = std::thread::Builder::new()
        .name("cad-readback".into())
        .stack_size(32 * 1024 * 1024)
        .spawn(move || -> Res<(Inventory, Vec<String>)> {
            let input = Cursor::new(copy);
            let out = if dwg {
                DwgReader::from_stream(input).read_with_stats()
            } else {
                DxfReader::from_reader(input).and_then(|r| r.read_with_stats())
            }
            .map_err(|e| format!("输出数据无法回读，未写入文件。{e}"))?;
            let st = &out.stats;
            if st.skipped_source_records > 0 || st.recovered_errors > 0 {
                return Err(format!(
                    "输出回读跳过 {} 条记录、恢复 {} 项错误，未写入文件。",
                    st.skipped_source_records, st.recovered_errors
                ));
            }
            let notes = st
                .diagnostics
                .iter()
                .take(200)
                .map(|v| format!("{}  {}", v.code, v.message))
                .collect();
            validate(&out.document)?;
            Ok((Inventory::capture(&out.document), notes))
        })
        .map_err(|e| format!("无法启动回读。{e}"))?
        .join()
        .map_err(|_| "回读时出现异常，未写入文件。")??;
    if before.version != after.version {
        return Err(format!(
            "目标版本 {:?}，回读版本 {:?}，未写入文件。",
            before.version, after.version
        ));
    }
    if before.units != after.units {
        return Err(format!(
            "输出单位代码从 {} 变成 {}，未写入文件。",
            before.units, after.units
        ));
    }
    if before.model > 0 && after.model == 0 {
        return Err("回读未找到原有的模型图元，未写入文件。".into());
    }
    let mut report = Report::new(
        "图纸输出回读",
        "同一读写库的结构核对，仍需复核专业对象与实际显示",
    );
    let mut table = Sheet::new("输出回读", &["检查内容", "编码前", "回读后", "结论"]);
    let mut alerts = 0usize;
    let mut row = |label: String, a: String, b: String, same: bool| {
        let state = if same { "一致" } else { "待核对" };
        if !same {
            alerts += 1;
        }
        if report.rows.len() < 800 {
            report.row(
                format!("{label}  ·  {state}"),
                format!("{a}  →  {b}"),
                Jump::None,
            );
            report.color(if same { 0x16806c } else { 0xb24c25 });
        }
        table.push(vec![label.into(), a.into(), b.into(), state.into()]);
    };
    row(
        "格式与版本".into(),
        format!("{format} {:?}", before.version),
        format!("{format} {:?}", after.version),
        true,
    );
    row(
        "单位代码".into(),
        before.units.to_string(),
        after.units.to_string(),
        true,
    );
    for (key, l, r) in [
        ("模型空间图元", before.model, after.model),
        ("图层数", before.layers.len(), after.layers.len()),
        ("纸空间记录", before.paper, after.paper),
        ("全图非空显示缓存", before.caches, after.caches),
        ("模型直线数", before.lines, after.lines),
        ("模型圆及弧数", before.circles, after.circles),
    ] {
        row(key.into(), l.to_string(), r.to_string(), l == r);
    }
    for (key, l, r) in [
        ("模型直线 XY 总长", before.lengths, after.lengths),
        ("圆弧半径合计", before.radii, after.radii),
    ] {
        row(
            key.into(),
            format!("{l:.9}"),
            format!("{r:.9}"),
            close(l, r),
        );
    }
    let text_diff: usize = before
        .text
        .iter()
        .map(|(k, n)| n.saturating_sub(*after.text.get(k).unwrap_or(&0)))
        .sum();
    let extra: usize = after
        .text
        .iter()
        .map(|(k, n)| n.saturating_sub(*before.text.get(k).unwrap_or(&0)))
        .sum();
    row(
        "文字及多行文字内容".into(),
        format!("少 {} 段", text_diff),
        format!("新增或变化 {} 段", extra),
        text_diff == 0 && extra == 0,
    );
    let bounds = |value: Option<[f64; 4]>| {
        value
            .map(|v| v.into_iter().map(num).collect::<Vec<_>>().join(", "))
            .unwrap_or_else(|| "无适用坐标".into())
    };
    row(
        "原始坐标抽样范围".into(),
        bounds(before.anchors),
        bounds(after.anchors),
        match (before.anchors, after.anchors) {
            (None, None) => true,
            (Some(a), Some(b)) => a.into_iter().zip(b).all(|(x, y)| close(x, y)),
            _ => false,
        },
    );
    for (label, pre, post) in [
        ("图元", &before.kinds, &after.kinds),
        ("块引用", &before.block_refs, &after.block_refs),
    ] {
        for name in pre.keys().chain(post.keys()).collect::<BTreeSet<_>>() {
            let a = *pre.get(name).unwrap_or(&0);
            let b = *post.get(name).unwrap_or(&0);
            row(
                format!("{label}  {name}"),
                a.to_string(),
                b.to_string(),
                a == b,
            );
        }
    }
    for name in before.layers.symmetric_difference(&after.layers) {
        let (left, right) = if before.layers.contains(name) {
            ("存在", "缺失")
        } else {
            ("无", "新增")
        };
        row(format!("图层  {name}"), left.into(), right.into(), false);
    }
    report.table(table);
    let mut notes = Sheet::new("写入和读取提示", &["来源", "提示"]);
    for (src, list) in [("写入", writer), ("回读", diagnostics)] {
        for msg in list {
            alerts += 1;
            if report.rows.len() < 800 {
                report.row(format!("{src}提示"), &msg, Jump::None);
            }
            notes.push(vec![src.into(), msg.into()]);
        }
    }
    if !notes.rows.is_empty() {
        report.table(notes);
    }
    report.subtitle = format!("{} 项提示或差异 · 仅核对编码前后结构，可导出清单", alerts);
    if report.rows.len() >= 800 {
        report.row("窗口最多显示 800 项", "请导出完整 Excel 清单", Jump::None);
    }
    Ok(Checked {
        bytes: payload,
        report,
        alerts,
    })
}
