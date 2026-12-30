//! The advertised schemas and the input checks deliberately share one definition.
use crate::reader::Res;
use serde_json::{Value, json};
use std::sync::OnceLock;

fn tool(name: &str, title: &str, description: &str, properties: Value, required: &[&str]) -> Value {
    json!({"name":name,"title":title,"description":description,
 "inputSchema":{"type":"object","properties":properties,"required":required,"additionalProperties":false},
 "annotations":{"readOnlyHint":true,"destructiveHint":false,"idempotentHint":true,"openWorldHint":false}})
}
fn integer(min: usize, max: usize, description: &str) -> Value {
    json!({"type":"integer","minimum":min,"maximum":max,"description":description})
}
fn flag(description: &str) -> Value {
    json!({"type":"boolean","description":description})
}
fn string(description: &str) -> Value {
    json!({"type":"string","maxLength":512,"minLength":1,"description":description})
}
fn point() -> Value {
    json!({"type":"array","minItems":2,"maxItems":2,"items":{"type":"number"},"description":"模型空间 [X,Y]，原图单位。"})
}
fn window() -> Value {
    json!({"type":"array","minItems":4,"maxItems":4,"items":{"type":"number"},"description":"原图单位 [minX,minY,maxX,maxY]，按包围盒相交筛选。"})
}
fn index() -> Value {
    integer(
        0,
        1_499_999,
        "cad_entities 返回的图元序号，从 0 开始，仅对当前图纸快照有效。",
    )
}
fn track() -> Value {
    integer(0, 7_000_000, "图元内的轮廓序号，从 0 开始，默认 0。")
}
fn offset() -> Value {
    integer(
        0,
        20_000_000,
        "从 0 开始。继续读取时传入上次返回的 nextOffset。",
    )
}
fn limit(max: usize) -> Value {
    integer(1, max, "单页最大条数。")
}
pub fn tools() -> &'static [Value] {
    static TOOLS: OnceLock<Vec<Value>> = OnceLock::new();
    TOOLS.get_or_init(||vec![
 tool("cad_open","图纸概况","读取启动参数授权的单张 DWG/DXF 的模型空间快照，返回单位、范围、图层及图元统计和代理缺失。不得传路径。",json!({}),&[]),
 tool("cad_layers","图层清单","列出图层全名、原始开关、冻结、锁定、颜色和展开后的图元数。",json!({"offset":offset(),"limit":limit(100),"query":string("图层名包含的文字。")}),&[]),
 tool("cad_entities","查找图元","按文字、块名、句柄、图层、类型或范围组合查找，返回可用于精确回查的 index 和完整路径 id。默认只查可见图元。",json!({
   "query":string("文字、块名、代理类名、句柄或完整路径。"),"id":string("精确匹配完整图元路径。"),
   "layer":string("图层全名。"),"kind":string("CAD 类型，例如 LINE、ARC、TEXT。"),
   "bbox":window(),"includeHidden":flag("包含图纸中关闭或冻结图层上的图元。"),
   "proxyOnly":flag("只返回代理缓存产生的可绘制图元。"),"offset":offset(),"limit":limit(100)}),&[]),
 tool("cad_entity","图元详情","读取图元元数据、原图坐标、文字、半径、轮廓长度和顶点。bulge 是从该点出发的有向弧凸度。多轮廓用 track 选择。",json!({
   "index":index(),"track":track(),"offset":offset(),"limit":limit(1024)}),&["index"]),
 tool("cad_t3_audit","天正 T3 只读预检","仅检查授权原始 DWG。按块定义统计模型、图块及纸空间中的天正实体和缓存缺失，未读取外参，不调用转换软件，不写文件。",json!({"blockedOnly":flag("仅列不能用缓存展开的对象。"),"offset":offset(),"limit":limit(100)}),&[]),
        tool("cad_proxy_report","代理与缺失报告","按实例状态、类别、图层、路径或展开图元序号回查代理诊断。counts 是全图口径，matchedOccurrences 是筛选结果。",json!({"query":string("匹配类名、原始路径或图层。"),"index":index(),"status":{"type":"string","enum":["all","issues","display","review","partial","missing"]},"offset":offset(),"limit":limit(100)}),&[]),
 tool("cad_annotations","已保存的测量和标注","读取启动时单独授权且与原图匹配的 .tycad 快照。默认仅返回记录概要，指定 record 可分页读取节点。",json!({
    "record":integer(0,4999,"已保存的标注序号，从 0 开始。"),"ring":integer(0,512,"须指定 record。0 为主轮廓，1 起为内环。"),"offset":offset(),"limit":limit(100)}),&[]),
         tool("cad_spaces","布局与外参清单","列出模型中已记录的布局或外参。只返回引用名称和插入信息，不访问被引用文件。",json!({"kind":{"type":"string","enum":["layouts","references"]},"offset":offset(),"limit":limit(100)}),&["kind"]),
        tool("cad_measure_fill","净面积与洞口","测量闭合轮廓或填充。按普通、仅外部或忽略孤岛规则处理填充。周长包括有效内环。",json!({"index":index(),"offset":offset(),"limit":limit(100)}),&["index"]),
        tool("cad_similar","同形图元候选","按轮廓顺序复核同形图元，或查同名块。只含可见图层，结果须复核。",json!({"index":index(),"sameSizeBlock":flag("要求同名块的可见成员经统一平移与旋转后几何相同。"),"bbox":window(),"offset":offset(),"limit":limit(100)}),&["index"]),
        tool("cad_pattern","组合图形识别","以框内完整的 2 至 128 个可见图元为样本，按平移和旋转查找全图的同尺寸组合。包括样本，成员不重复占用。",json!({"bbox":window(),"includeMirrored":flag("另查等尺寸镜像组合，返回 mirrored 标记。"),"offset":offset(),"limit":limit(50)}),&["bbox"]),
        tool("cad_frames","识别图框","识别可见闭合矩形和同层散线拼合的轴向图框。最多返回 200 个候选，图签带原始路径。",json!({"bbox":window(),"offset":offset(),"limit":limit(100)}),&[]),
        tool("cad_table","区域表格提取","从封闭正交网格提取单元格、合并范围和原文坐标，支持整体旋转的网格。按行分页，索引从 0 开始。",json!({"bbox":window(),"part":{"type":"string","enum":["cells","source","merges"]},"offset":offset(),"limit":limit(50)}),&["bbox"]),
        tool("cad_statistics","标注分组统计","按分类、颜色或工具汇总已授权的标注。区域按首点筛选，周长独立于线长。",json!({"groupBy":{"type":"string","enum":["category","color","tool"]},"bbox":window(),"offset":offset(),"limit":limit(100)}),&[]),
        tool("cad_snap","捕捉与拾取","按原图单位在可见图元中捕捉端点、中点、圆心、象限点、直线与圆弧交点等，并独立报告邻近命中。",json!({
   "point":point(),"tolerance":{"type":"number","exclusiveMinimum":0,"maximum":1e12,"description":"捕捉半径，原图单位。"}}),&["point","tolerance"]),
 tool("cad_measure","几何测量","distance 两点，length 连续线，area 闭合轮廓，angle 三点且第二点为顶点，perpendicular 为点与无限直线两点，entity 按 index 量单条轮廓。所有输入均为原图单位。",json!({
   "mode":{"type":"string","enum":["distance","length","area","angle","perpendicular","entity"]},
   "points":{"type":"array","items":point(),"minItems":2,"maxItems":2048},
   "bulges":{"type":"array","description":"仅 length 和 area，按边给出弧凸度。直线为 0，闭合边的凸度放在最后。","items":{"type":"number","minimum":-1e9,"maximum":1e9},"maxItems":2048},
   "index":index(),"track":track()}),&["mode"]),
     tool("cad_model3d","三维模型空间","读取授权图纸中的三维显示几何或生成指定方向 PNG。坐标为原图 XYZ，曲面和曲线已离散，不能当成实体建模参数。默认列出可见对象。",json!({
    "mode":{"type":"string","enum":["objects","instances","topology","features","issues","edges","triangles","preview"]},
    "partIndex":integer(0,749999,"三维对象序号，取自 objects。查看边线、三角面或拓扑时必填。原生几何也可使用 id。预览时聚焦该对象。"),
    "id":{"type":"string","maxLength":2048,"description":"objects、features 或 issues 的完整对象路径，精确匹配。"},
    "instanceId":{"type":"string","maxLength":2048,"description":"instances 返回的块路径。可筛选该块及其嵌套成员。"},
    "includeHidden":flag("查询对象或几何时允许读取隐藏层。预览仍按图纸可见图层。"),
    "offset":offset(),"limit":limit(200),"width":integer(240,1600,"预览宽度，默认 1024。"),"height":integer(180,1200,"预览高度，默认 768。"),
    "yaw":{"type":"number","minimum":-360,"maximum":360,"description":"水平角，单位度。前视为 0，右视为 90。"},
    "pitch":{"type":"number","minimum":-360,"maximum":360,"description":"仰角，单位度。俯视为 90。"},
    "style":{"type":"string","enum":["shaded","hidden","wire"]},"perspective":flag("使用透视投影。"),"paper":flag("白底预览。")}),&[]),
    tool("cad_preview","图纸预览","渲染一张 PNG，附实际可见范围和像素比例。默认使用主要图形范围，可指定 bbox 或 full。仅渲染原图初始可见图层。",json!({
   "bbox":window(),"full":flag("显示所有可见图形，包含远处图元。"),"paper":flag("白色背景，默认深色。"),
   "width":integer(240,1600,"宽度像素，默认 1024。"),"height":integer(180,1200,"高度像素，默认 768。"),
   "includeAnnotations":flag("叠加已明确授权的标注，默认关闭。")}),&[]),
 tool("cad_bim_geometry","BIM 算法几何输入","按图元序号批量提取模型空间 XY 线段和三点弧，单位固定为毫米。保留来源、轮廓和闭合标记。默认排除代理和近似图元。单位未知时停止，不推断墙、楼层或构件。",json!({
   "indices":{"type":"array","items":index(),"minItems":1,"maxItems":128,"description":"取自 cad_entities，不得重复。"},
   "includeApproximate":flag("显式纳入离散近似的曲线，输出会标记。"),"includeProxy":flag("显式纳入代理显示缓存，仅用于复核。"),
   "offset":offset(),"limit":limit(500)}),&["indices"])
 ])
}
pub fn find(name: &str) -> Option<&'static Value> {
    tools().iter().find(|tool| tool["name"] == name)
}
pub fn validate(name: &str, args: &Value) -> Res<()> {
    let schema = &find(name).ok_or("未知工具。")?["inputSchema"];
    let fields = args.as_object().ok_or("工具参数须为 JSON 对象。")?;
    for k in schema["required"].as_array().unwrap() {
        let key = k.as_str().unwrap();
        if !fields.contains_key(key) {
            return Err(format!("缺少参数 {key}。"));
        }
    }
    for (key, value) in fields {
        let def = schema["properties"]
            .get(key)
            .ok_or_else(|| format!("此工具不接受参数 {key}。"))?;
        if !valid(def, value) {
            return Err(format!(
                "参数 {key} 的类型、范围或格式不符合该工具的输入要求。"
            ));
        }
    }
    Ok(())
}
/// Small, closed subset of JSON Schema used exclusively by the definitions above.
fn valid(def: &Value, v: &Value) -> bool {
    if def["enum"].as_array().is_some_and(|a| !a.contains(v)) {
        return false;
    }
    match def["type"].as_str() {
        Some("boolean") => v.is_boolean(),
        Some("integer") | Some("number") => {
            if def["type"] == "integer" && !v.is_u64() {
                return false;
            }
            let Some(n) = v.as_f64() else { return false };
            n.is_finite()
                && def["minimum"].as_f64().is_none_or(|a| n >= a)
                && def["maximum"].as_f64().is_none_or(|b| n <= b)
                && def["exclusiveMinimum"].as_f64().is_none_or(|a| n > a)
        }
        Some("array") => v.as_array().is_some_and(|a| {
            a.len() >= def["minItems"].as_u64().unwrap_or(0) as usize
                && a.len() <= def["maxItems"].as_u64().unwrap_or(2048) as usize
                && a.iter().all(|x| valid(&def["items"], x))
        }),
        Some("string") => v.as_str().is_some_and(|s| {
            !s.trim().is_empty()
                && s.chars().count() <= def["maxLength"].as_u64().unwrap_or(512) as usize
        }),
        _ => false,
    }
}
pub fn get(args: &Value, key: &str, default: usize) -> usize {
    args[key].as_u64().map_or(default, |v| v as usize)
}
pub fn flag_on(args: &Value, key: &str) -> bool {
    args[key].as_bool().unwrap_or(false)
}
