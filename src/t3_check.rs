//! Two separate checks: strict in-memory readback of our own replacements,
//! and evidence-based assessment of an independently exported candidate DWG.
use crate::{
    reader::{self, Res},
    studio::{Jump, Report, Sheet},
    t3::{self, Classes, Source},
};
use acadrust::{CadDocument, EntityType as E, Handle, Vector3 as V, entities::hatch::BoundaryEdge};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    hash::{Hash, Hasher},
    path::Path,
};

fn keep(e: &E) -> bool {
    !matches!(e, E::Block(_) | E::BlockEnd(_) | E::Seqend(_))
}
fn kind(e: &E) -> &'static str {
    e.as_entity().entity_type()
}
fn xyz(v: V) -> [f64; 3] {
    [v.x, v.y, v.z]
}
fn tag(e: &E) -> String {
    match e {
        E::Text(t) => t.value.clone(),
        E::MText(t) => t.value.clone(),
        E::Insert(i) => i.block_name.clone(),
        _ => reader::proxy_name(e).unwrap_or("").to_owned(),
    }
}
fn coords(e: &E) -> Vec<f64> {
    let mut v = Vec::new();
    match e {
        E::Line(l) => {
            v.extend(xyz(l.start));
            v.extend(xyz(l.end));
        }
        E::Arc(a) => {
            v.extend(xyz(a.center));
            v.extend([
                a.radius,
                a.start_angle.cos(),
                a.start_angle.sin(),
                a.end_angle.cos(),
                a.end_angle.sin(),
            ]);
            v.extend(xyz(a.normal));
        }
        E::Circle(c) => {
            v.extend(xyz(c.center));
            v.push(c.radius);
            v.extend(xyz(c.normal));
        }
        E::LwPolyline(p) => {
            v.extend([p.elevation, p.is_closed as u8 as f64, p.constant_width]);
            v.extend(xyz(p.normal));
            for pt in &p.vertices {
                v.extend([
                    pt.location.x,
                    pt.location.y,
                    pt.bulge,
                    pt.start_width,
                    pt.end_width,
                ]);
            }
        }
        E::Text(t) => {
            v.extend(xyz(t.insertion_point));
            v.extend([
                t.height,
                t.rotation.sin(),
                t.rotation.cos(),
                t.width_factor,
                t.oblique_angle,
                t.generation_flags as f64,
            ]);
        }
        E::MText(t) => {
            v.extend(xyz(t.insertion_point));
            v.push(t.height);
        }
        E::Insert(i) => {
            v.extend(xyz(i.insert_point));
            v.extend([i.x_scale(), i.y_scale(), i.z_scale()]);
            v.push(i.rotation);
        }
        E::Hatch(h) => {
            v.extend([h.elevation, h.is_solid as u8 as f64, h.paths.len() as f64]);
            for path in &h.paths {
                for edge in &path.edges {
                    if let BoundaryEdge::Polyline(p) = edge {
                        v.push(p.is_closed as u8 as f64);
                        for q in &p.vertices {
                            v.extend(xyz(*q))
                        }
                    }
                }
            }
        }
        _ => {}
    }
    v
}
fn close(a: f64, b: f64) -> bool {
    a.is_finite() && b.is_finite() && (a - b).abs() <= 1e-8 + 1e-13 * a.abs().max(b.abs())
}
fn fingerprint(s: &str) -> u64 {
    let mut val = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut val);
    val.finish()
}
struct Expected {
    owner: Handle,
    kind: &'static str,
    layer: u64,
    text: u64,
    hidden: bool,
    geometry: Option<Vec<f64>>,
}
pub struct Proof {
    rows: HashMap<Handle, Expected>,
    layers: BTreeSet<String>,
    spaces: HashMap<Handle, String>,
    replaced: HashSet<Handle>,
}
impl Proof {
    pub fn capture(doc: &CadDocument, replaced: HashSet<Handle>) -> Res<Self> {
        let mut rows = HashMap::new();
        for e in doc.entities().filter(|e| keep(e)) {
            let c = e.common();
            let geometry = replaced.contains(&c.handle).then(|| coords(e));
            if geometry
                .as_ref()
                .is_some_and(|v| v.is_empty() || v.iter().any(|n| !n.is_finite()))
            {
                return Err(format!(
                    "普通图元 #{} 缺少可靠坐标。",
                    reader::handle(c.handle)
                ));
            }
            if c.handle.is_null()
                || rows
                    .insert(
                        c.handle,
                        Expected {
                            owner: c.owner_handle,
                            kind: kind(e),
                            layer: fingerprint(&c.layer.to_lowercase()),
                            text: fingerprint(&tag(e)),
                            hidden: c.invisible,
                            geometry,
                        },
                    )
                    .is_some()
            {
                return Err("待写图纸存在空句柄或句柄冲突。".into());
            }
        }
        if !replaced.iter().all(|h| rows.contains_key(h)) {
            return Err("替换句柄没有实际对应图元。".into());
        }
        Ok(Self {
            rows,
            replaced,
            layers: doc.layers.iter().map(|l| l.name.to_lowercase()).collect(),
            spaces: doc
                .block_records
                .iter()
                .map(|b| (b.handle, b.name.clone()))
                .collect(),
        })
    }
    pub fn verify(self, d: &CadDocument) -> Res<()> {
        let classes = Classes::new(d);
        if d.entities().any(|e| classes.target(e).is_some()) {
            return Err("回读仍含天正实体，未写入结果。".into());
        }
        let layer_set: BTreeSet<_> = d.layers.iter().map(|l| l.name.to_lowercase()).collect();
        if !self.layers.is_subset(&layer_set) {
            return Err("回读时丢失图层，已取消保存。".into());
        }
        let blocks: HashMap<_, _> = d
            .block_records
            .iter()
            .map(|b| (b.handle, b.name.as_str()))
            .collect();
        if self
            .spaces
            .iter()
            .any(|(h, n)| blocks.get(h).is_none_or(|s| !s.eq_ignore_ascii_case(n)))
        {
            return Err("回读改变了原始块或布局，未写入文件。".into());
        }
        let mut links = HashMap::with_capacity(self.replaced.len());
        for b in d.block_records.iter() {
            for h in &b.entity_handles {
                if self.replaced.contains(h) && links.insert(*h, b.handle).is_some() {
                    return Err("回读时图元在块内重复出现。".into());
                }
            }
        }
        for (h, was) in self.rows {
            let bad = || {
                format!(
                    "回读图元 #{} 缺失，或类型、归属、图层、可见性、文字或替换坐标改变。已取消写入。",
                    reader::handle(h)
                )
            };
            let e = d.get_entity(h).ok_or_else(bad)?;
            let c = e.common();
            if was.kind != kind(e)
                || was.owner != c.owner_handle
                || was.layer != fingerprint(&c.layer.to_lowercase())
                || was.hidden != c.invisible
                || was.text != fingerprint(&tag(e))
            {
                return Err(bad());
            }
            if let Some(v) = was.geometry {
                let actual = coords(e);
                if links.get(&h) != Some(&was.owner)
                    || actual.len() != v.len()
                    || !actual.into_iter().zip(v).all(|(a, b)| close(a, b))
                {
                    return Err(bad());
                }
            }
        }
        Ok(())
    }
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Inventory {
    pub hash: String,
    pub version: String,
    pub unit_code: i16,
    pub model_entities: usize,
    pub model_ordinary: usize,
    pub other_proxies: usize,
    pub tch_entities: usize,
    pub layers: BTreeSet<String>,
    pub paper_spaces: usize,
    pub external_references: BTreeSet<String>,
    pub classes: BTreeMap<String, usize>,
    pub skipped: usize,
    pub recovered: usize,
    pub tch_by_layer: BTreeMap<String, usize>,
    pub ordinary_by_layer: BTreeMap<String, usize>,
    pub ordinary_by_type: BTreeMap<String, usize>,
    pub ordinary_entities: usize,
    #[serde(skip)]
    anchors: BTreeMap<u64, usize>,
}
// Compare unchanged model-space geometry as a multiset. Handles may change
// during professional export. Matching anchors alone cannot certify a drawing.
fn anchor(e: &E) -> Option<u64> {
    if !matches!(
        e,
        E::Line(_)
            | E::LwPolyline(_)
            | E::Text(_)
            | E::MText(_)
            | E::Circle(_)
            | E::Arc(_)
            | E::Insert(_)
    ) {
        return None;
    }
    let mut key = std::collections::hash_map::DefaultHasher::new();
    kind(e).hash(&mut key);
    tag(e).hash(&mut key);
    let mut v = coords(e);
    if matches!(e, E::Line(_)) && v[..3] > v[3..] {
        v.rotate_left(3)
    }
    for x in v {
        if !x.is_finite() || x.abs() >= 1e14 {
            return None;
        }
        ((x * 1e4).round() as i64).hash(&mut key);
    }
    Some(key.finish())
}
impl Inventory {
    pub fn capture(src: &Source) -> Self {
        let doc = &src.doc;
        let classes = Classes::new(doc);
        let mut v = Self {
            hash: src.hash.clone(),
            version: src.version.clone(),
            unit_code: doc.header.insertion_units,
            layers: doc.layers.iter().map(|l| l.name.to_lowercase()).collect(),
            paper_spaces: doc
                .block_records
                .iter()
                .filter(|b| b.is_paper_space())
                .count(),
            external_references: doc
                .block_records
                .iter()
                .filter(|b| b.flags.is_xref || b.flags.is_xref_overlay)
                .map(|b| b.name.to_lowercase())
                .collect(),
            skipped: src.skipped,
            recovered: src.recovered,
            ..Default::default()
        };
        for e in doc.entities().filter(|e| keep(e)) {
            let layer = e.common().layer.to_lowercase();
            if let Some((name, _)) = classes.target(e) {
                v.tch_entities += 1;
                *v.tch_by_layer.entry(layer).or_default() += 1;
                *v.classes.entry(name.to_owned()).or_default() += 1
            } else if reader::proxy_name(e).is_some() {
                v.other_proxies += 1
            } else {
                v.ordinary_entities += 1;
                *v.ordinary_by_layer.entry(layer).or_default() += 1;
                *v.ordinary_by_type.entry(kind(e).to_owned()).or_default() += 1;
            }
        }
        for e in doc.model_space_entities().filter(|e| keep(e)) {
            v.model_entities += 1;
            if reader::proxy_name(e).is_none() {
                v.model_ordinary += 1;
                if let Some(k) = anchor(e) {
                    *v.anchors.entry(k).or_default() += 1
                }
            }
        }
        v
    }
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Comparison {
    pub source: Inventory,
    pub result: Inventory,
    pub common: usize,
    pub sample: usize,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
    pub status: &'static str,
    pub review_required: bool,
}
pub fn compare(original: &Path, sha: &str, candidate: &Path) -> Res<Comparison> {
    let a = Inventory::capture(&t3::parse(t3::source(original, sha)?)?);
    let b = Inventory::capture(&t3::parse(t3::read_new(candidate)?)?);
    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    let sample = a.anchors.values().sum::<usize>();
    let common = a
        .anchors
        .iter()
        .map(|(h, n)| (*n).min(b.anchors.get(h).copied().unwrap_or(0)))
        .sum::<usize>();
    if a.hash == b.hash {
        errors.push("输出与原图字节完全相同，不能作为转换结果".into())
    }
    if a.tch_entities == 0 {
        warnings.push("源文件没有明确识别到天正实体，无法证明发生了天正转换".into())
    }
    if b.tch_entities > 0 {
        errors.push(format!("结果仍有 {} 个天正实体", b.tch_entities))
    }
    if b.skipped + b.recovered > 0 {
        errors.push(format!(
            "结果跳过 {} 条记录、恢复 {} 项错误，不能排除漏图",
            b.skipped, b.recovered
        ))
    }
    if a.skipped + a.recovered > 0 {
        warnings.push("源图读取有跳过或恢复，缺少完整对照".into())
    }
    if a.unit_code != b.unit_code {
        errors.push(format!("单位代码变化 {} → {}", a.unit_code, b.unit_code))
    }
    if a.unit_code == 0 || b.unit_code == 0 {
        warnings.push("没有明确图纸单位，需先校准实际尺寸".into())
    }
    if b.model_ordinary == 0 {
        errors.push("结果没有可识别的普通模型图元".into())
    }
    if b.other_proxies > a.other_proxies {
        errors.push("结果中其他代理数量增加，可能发生代理改名或降级".into())
    } else if b.other_proxies > 0 {
        warnings.push(format!("结果另有 {} 个其他自定义实体", b.other_proxies))
    }
    if b.paper_spaces < a.paper_spaces {
        warnings.push("纸空间数量减少，请核对布局".into())
    }
    if a.external_references != b.external_references || !a.external_references.is_empty() {
        warnings.push("存在或改变了外部参照，须另行核对".into())
    }
    if !a.layers.is_subset(&b.layers) {
        warnings.push(format!(
            "结果缺少 {} 个原图层",
            a.layers.difference(&b.layers).count()
        ))
    }
    let mut unchanged = 0;
    for layer in a.tch_by_layer.keys() {
        let before = a.ordinary_by_layer.get(layer).copied().unwrap_or(0);
        let after = b.ordinary_by_layer.get(layer).copied().unwrap_or(0);
        if after <= before {
            unchanged += 1;
            if unchanged <= 30 {
                warnings.push(format!("天正图层「{layer}」普通图元未增加（{before} → {after}），请核对图元是否丢失或移层"))
            }
        }
    }
    if unchanged > 30 {
        warnings.push(format!(
            "共 {unchanged} 个天正图层未见普通图元增加，详见图层对照"
        ))
    }
    if sample == 0 {
        warnings.push("缺少可比的原模型普通图元，不能自动确认同源".into())
    } else if common == 0 {
        errors.push("没有相同的原图定位图元，可能选错图纸或整体坐标变化".into())
    } else if common < sample {
        warnings.push(format!(
            "普通模型定位图元仅匹配 {common}/{sample}，需核对坐标和图元变化"
        ))
    }
    if a.tch_entities > 0
        && b.tch_entities == 0
        && a.ordinary_by_type == b.ordinary_by_type
        && a.ordinary_by_layer == b.ordinary_by_layer
        && a.anchors == b.anchors
    {
        errors.push(
            "天正对象消失，但普通图元的分层、类型数量和定位样本均未变化，疑似只删除了代理。".into(),
        )
    } else if a.tch_entities > 0 && b.ordinary_entities <= a.ordinary_entities {
        warnings.push("全图普通图元没有增加，需确认原天正对象是否真正落图".into())
    }
    if a.tch_entities > 0 && b.model_ordinary <= a.model_ordinary {
        warnings.push("模型空间普通图元没有增加，请检查块定义和布局中的变化".into())
    }
    let status = if !errors.is_empty() {
        "blocked"
    } else if !warnings.is_empty() {
        "review"
    } else {
        "structural_match"
    };
    Ok(Comparison {
        source: a,
        result: b,
        common,
        sample,
        errors,
        warnings,
        status,
        review_required: true,
    })
}
impl Comparison {
    pub fn report(&self) -> Report {
        let title = match self.status {
            "blocked" => "结果存在阻断问题",
            "review" => "需人工复核",
            "structural_match" => "结构相符，待核对图形",
            _ => "未判断",
        };
        let mut r = Report::new(
            "T3 输出核对",
            format!(
                "{title} · 天正对象 {} → {}",
                self.source.tch_entities, self.result.tch_entities
            ),
        );
        let mut table = Sheet::new("T3 输出核对", &["核对内容", "原图", "候选 DWG"]);
        let a = &self.source;
        let b = &self.result;
        r.row(
            title,
            "核对全图实体与模型定位图元，不证明专业语义及显示完整性",
            Jump::None,
        );
        let mut cautions = Sheet::new("风险提示", &["类别", "说明"]);
        for (label, list) in [("阻断", &self.errors), ("待核对", &self.warnings)] {
            for reason in list {
                r.row(label, reason, Jump::None);
                r.color(if label == "阻断" {
                    0xb24c25
                } else {
                    0xc38116
                });
                cautions.push(vec![label.into(), reason.into()]);
            }
        }
        for (k, x, y) in [
            ("天正实体", a.tch_entities, b.tch_entities),
            ("其他代理", a.other_proxies, b.other_proxies),
            ("全图普通图元", a.ordinary_entities, b.ordinary_entities),
            ("模型图元", a.model_entities, b.model_entities),
            ("模型普通图元", a.model_ordinary, b.model_ordinary),
            ("定位图元匹配", self.sample, self.common),
            ("图层", a.layers.len(), b.layers.len()),
            ("纸空间", a.paper_spaces, b.paper_spaces),
            (
                "外参",
                a.external_references.len(),
                b.external_references.len(),
            ),
            ("跳过", a.skipped, b.skipped),
            ("恢复", a.recovered, b.recovered),
        ] {
            r.row(k, format!("{x} → {y}"), Jump::None);
            table.push(vec![k.into(), x.into(), y.into()]);
        }
        for (k, x, y) in [
            ("单位代码", a.unit_code.to_string(), b.unit_code.to_string()),
            ("版本", a.version.clone(), b.version.clone()),
            ("文件 SHA-256", a.hash.clone(), b.hash.clone()),
        ] {
            table.push(vec![k.into(), x.into(), y.into()])
        }
        for name in a
            .classes
            .keys()
            .chain(b.classes.keys())
            .collect::<BTreeSet<_>>()
        {
            table.push(vec![
                name.into(),
                a.classes.get(name).copied().unwrap_or(0).into(),
                b.classes.get(name).copied().unwrap_or(0).into(),
            ])
        }
        r.table(table);
        let mut layers = Sheet::new(
            "天正图层对照",
            &[
                "图层",
                "原天正实体",
                "剩余天正实体",
                "原普通图元",
                "现普通图元",
                "普通图元变化",
            ],
        );
        for layer in a
            .tch_by_layer
            .keys()
            .chain(b.tch_by_layer.keys())
            .collect::<BTreeSet<_>>()
        {
            let src = a.tch_by_layer.get(layer).copied().unwrap_or(0);
            let left = b.tch_by_layer.get(layer).copied().unwrap_or(0);
            let before = a.ordinary_by_layer.get(layer).copied().unwrap_or(0);
            let after = b.ordinary_by_layer.get(layer).copied().unwrap_or(0);
            let change = after as i64 - before as i64;
            if layers.rows.len() < 80 {
                r.row(
                    format!("图层  {layer}"),
                    format!("天正 {src} → {left} · 普通 {before} → {after}（{change:+}）"),
                    Jump::None,
                );
            }
            layers.push(vec![
                layer.into(),
                src.into(),
                left.into(),
                before.into(),
                after.into(),
                (change as f64).into(),
            ]);
        }
        if !layers.rows.is_empty() {
            r.table(layers)
        }
        if !cautions.rows.is_empty() {
            r.table(cautions)
        }
        r
    }
}
