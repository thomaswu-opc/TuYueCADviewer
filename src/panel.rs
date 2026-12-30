use crate::{app::*, draw::*, geo::*, icons::*, measure::*, page::*, render, ui::*};
const HELP: &[(&str, &str)] = &[
    ("Ctrl+O", "打开 / 拖入图纸"),
    ("Ctrl+Tab", "切换图纸"),
    ("Ctrl+W", "关闭当前页签"),
    ("Ctrl+F", "文字、块名、句柄"),
    ("F4", "二维图纸 / 三维视口"),
    ("滚轮 / 中键", "缩放 / 平移"),
    ("V / H", "选择 / 平移"),
    ("F / Z", "全图 / 框选放大"),
    ("D / L / A", "测距 / 连续 / 面积"),
    ("Ctrl+单击", "选择时增减，测量时沿边"),
    ("G / P", "三点夹角 / 点到直线"),
    ("Q", "量取线、圆、闭合轮廓"),
    ("K", "按已知长度校准比例"),
    ("R / M", "箭头 / 矩形"),
    ("T / C", "文字 / 顺序计数"),
    ("F3 / Alt", "开关吸附 / 临时关闭"),
    ("按住 Shift", "水平或垂直正交"),
    ("右键 / Enter", "完成连续长度或面积"),
    ("退格 / Esc", "撤一点 / 取消操作"),
    ("Ctrl+Z / Y", "标注撤销 / 重做"),
    ("Ctrl+Alt+Z / Y", "图元撤销 / 重做"),
    ("Ctrl+R", "矩形选区"),
    ("Shift+Enter", "多行文字换行"),
    ("Ctrl+S", "保存测量和标注"),
    ("Ctrl+E", "导出测量表格"),
    ("Ctrl+P", "打印选区或视图"),
    ("B / Tab", "切换底色 / 侧栏"),
    ("F11", "全屏 / 退出全屏"),
];
const ORBIT_HELP: &[(&str, &str)] = &[
    ("F4", "返回二维 / 恢复三维"),
    ("左键拖动", "绕按下位置环绕"),
    ("动态中心", "右键恢复自动选点"),
    ("中键拖动", "平移视图"),
    ("Shift+中键", "强制环绕"),
    ("滚轮", "以光标为中心缩放"),
    ("单击", "拾取边线或表面"),
    ("双击", "将拾取点设为中心"),
    ("Enter", "聚焦选中对象"),
    ("Shift+D", "三维两点测距"),
    ("Ctrl+C", "复制测距或对象句柄"),
    ("F / Home", "全图 / 等轴测复位"),
    ("V / H", "环绕 / 平移"),
    ("方向键", "每步旋转 10°"),
    ("0 / 5", "等轴测 / 透视切换"),
    ("1 / 3 / 7", "前视 / 右视 / 俯视"),
    ("配合 Ctrl", "后视 / 左视 / 仰视"),
    ("W", "着色 / 消隐 / 线框"),
    ("Alt+左右", "前后视角"),
    ("右键", "三维菜单"),
    ("Esc", "清除选择或测距"),
    ("F11", "全屏 / 退出全屏"),
];
pub fn multiline(prompt: &Prompt) -> bool {
    matches!(
        prompt,
        Prompt::Leader(..)
            | Prompt::Note(_)
            | Prompt::Extra(
                crate::studio::Cmd::EditNote
                    | crate::studio::Cmd::EditText
                    | crate::studio::Cmd::Side,
                _
            )
    )
}
pub fn prompt_rect(size: Pt, multi: bool) -> R {
    let w = 468f64.min((size.x - 22.).max(280.));
    let h = if multi { 270. } else { 194. };
    r((size.x - w) / 2., (size.y - h) / 2., w, h)
}
pub fn input_rect(size: Pt, multi: bool) -> R {
    let b = prompt_rect(size, multi);
    r(
        b.x + 25.,
        b.y + 74.,
        b.w - 50.,
        if multi { 104. } else { 28. },
    )
}
impl Ui<'_> {
    pub fn prompt(&mut self, a: &App) {
        let c = self.c;
        c.fill(r(0., 0., a.size.x, a.size.y), 0x710b151e);
        let multi = multiline(a.prompt.as_ref().unwrap());
        let b = prompt_rect(a.size, multi);
        c.rounded(b, 9., WHITE, 0xd7e0e9);
        let (title, note) = match a.prompt.as_ref().unwrap() {
            Prompt::LayerFilter => ("筛选图层", "按图层全名查找，清空内容后显示全部。"),
            Prompt::Search => (
                "在图纸中查找",
                "输入图中文字、图块名称或十六进制句柄，如 E7D。",
            ),
            Prompt::Calibrate(_) => (
                "比例校准",
                "输入这段距离的实际长度（毫米），当前全部测量将更新。",
            ),
            Prompt::Leader(..) => ("添加引线说明", "文字会跟随引线末端。"),
            Prompt::CadText(_) => (
                "添加 CAD 文字",
                "将文字放入二维工作副本，导出 DWG 或 DXF 后保留。",
            ),
            Prompt::Extra(c, _) => crate::review_tools::prompt(*c),
            Prompt::Note(_) => ("添加文字标注", "文字单独保存在标注文件中，原图保持只读。"),
        };
        c.text(
            title,
            r(b.x + 20., b.y + 10., b.w - 40., 32.),
            16.,
            INK,
            true,
            0,
        );
        c.left(note, r(b.x + 20., b.y + 37., b.w - 39., 26.), 12., SOFT);
        c.rounded(input_rect(a.size, multi).inset(-5.), 4., WHITE, ACCENT);
        if let Some((msg, _)) = &a.notice {
            c.left(
                msg,
                r(b.x + 20., b.base() - 86., b.w - 35., 23.),
                11.5,
                0xb34a35,
            )
        }
        if multi {
            c.left(
                "Shift+Enter 换行",
                r(b.x + 20., b.base() - 51., 175., 33.),
                12.,
                SOFT,
            );
        }
        let cancel = r(b.end() - 192., b.base() - 51., 78., 33.);
        self.button(cancel, Action::CancelInput, "取消", "Esc", false);
        let yes = r(b.end() - 104., b.base() - 51., 82., 33.);
        let h = self.hit(yes, Action::AcceptInput, "Enter");
        c.rounded(yes, 5., if h { 0x036553 } else { ACCENT }, 0);
        c.text("确定", yes, 13., WHITE, true, 1);
    }
    pub fn help_empty(&mut self, b: R) {
        self.c.fill(b, BG);
        self.c.text(
            "使用帮助",
            r(b.x + 12., b.y + 9., b.w - 53., 32.),
            15.,
            INK,
            true,
            0,
        );
        self.small(
            r(b.end() - 40., b.y + 11., 28., 28.),
            Action::Help,
            "x",
            "关闭",
            false,
            false,
        );
        for (i, &(k, v)) in HELP.iter().enumerate() {
            self.pair(
                b,
                b.y + 48. + i as f64 * ((b.h - 58.) / HELP.len() as f64).min(30.),
                k,
                v,
            );
        }
    }
    pub(crate) fn title(&self, b: R, y: f64, text: &str) {
        self.c
            .text(text, r(b.x + 14., y, b.w - 26., 32.), 14., INK, true, 0);
    }
    fn divider(&self, b: R, y: f64) {
        self.c.fill(r(b.x + 15., y, b.w - 30., 1.), RULE);
    }
    pub(crate) fn pair(&self, b: R, y: f64, key: &str, value: &str) {
        self.c.left(key, r(b.x + 14., y, 78., 25.), 12., SOFT);
        self.c
            .left(value, r(b.x + 94., y, b.w - 105., 25.), 12., INK);
    }
    pub(crate) fn scroll(
        &mut self,
        d: &Page,
        b: R,
        y: f64,
        end: f64,
        row: f64,
        n: usize,
    ) -> std::ops::Range<usize> {
        let slots = ((end - y) / row).floor().max(1.) as usize;
        self.max_scroll = n.saturating_sub(slots);
        let start = d.offset.min(self.max_scroll);
        if self.max_scroll > 0 {
            let height = (end - y - 5.).max(30.);
            let bar = (height * slots as f64 / n as f64).max(24.).min(height);
            let left = b.end() - 6.;
            self.c
                .rounded(r(left, y + 2., 3.8, height), 1.9, 0xe9edf0, 0);
            self.c.rounded(
                r(
                    left,
                    y + 2. + (height - bar) * start as f64 / self.max_scroll as f64,
                    3.8,
                    bar,
                ),
                1.9,
                0xa7b7c2,
                0,
            );
            self.scrollbar = Some(r(left - 3., y, 9., height - bar));
        }
        start..(start + slots).min(n)
    }
    pub fn sidebar(&mut self, d: &Page, b: R, paper: bool, plain: bool) {
        let c = self.c;
        let state = c.state();
        c.clip(b);
        c.fill(b, BG);
        c.fill(r(b.x, b.y, 1., b.h), RULE);
        let tw = (b.w - 16.) / 3.;
        let mode = d.panel;
        c.fill(r(b.x, b.y, b.w, 46.), WHITE);
        c.fill(r(b.x, b.y + 45., b.w, 1.), RULE);
        for (i, (caption, pane)) in [
            ("图层", Pane::Layers),
            ("属性", Pane::Properties),
            ("测量标注", Pane::History),
        ]
        .into_iter()
        .enumerate()
        {
            let tab = r(b.x + 8. + i as f64 * tw, b.y + 2., tw, 42.);
            let h = self.hit(tab, Action::Pane(pane), "");
            let active = mode == pane;
            c.text(
                caption,
                tab,
                13.,
                if active || h { ACCENT } else { SOFT },
                active,
                1,
            );
            if active {
                let x = tab.mid().x;
                let width = if i == 2 { 58. } else { 36. };
                c.fill(r(x - width / 2., b.y + 43., width, 3.), 0x079c81);
            }
        }
        let y = b.y + 55.;
        let x = b.x + 14.;
        let w = b.w - 28.;
        match mode {
            Pane::Layers => {
                let filter = r(x, y + 3., w, 34.);
                let h = self.hit(filter, Action::Filter, "查找完整图层名");
                c.rounded(filter, 5., WHITE, if h { 0x77bcab } else { 0xd4dfe6 });
                glyph(c, "search", p(x + 17., y + 20.), 16., MUTE);
                c.left(
                    if d.filter.is_empty() {
                        "筛选图层"
                    } else {
                        &d.filter
                    },
                    r(x + 29., y + 3., w - 59., 34.),
                    12.4,
                    if d.filter.is_empty() { MUTE } else { INK },
                );
                if !d.filter.is_empty() {
                    self.small(
                        r(filter.end() - 28., y + 7., 24., 25.),
                        Action::ClearFilter,
                        "x",
                        "清除筛选",
                        false,
                        false,
                    );
                }
                self.button(
                    r(x - 4., y + 43., 46., 28.),
                    Action::Layers(Some(true)),
                    "全显",
                    "打开全部图层",
                    false,
                );
                self.button(
                    r(x + 44., y + 43., 46., 28.),
                    Action::Layers(Some(false)),
                    "全隐",
                    "隐藏全部图层",
                    false,
                );
                self.button(
                    r(b.end() - 90., y + 43., 78., 28.),
                    Action::Layers(None),
                    "恢复原图",
                    "恢复原始图层开关",
                    true,
                );
                self.divider(b, y + 79.);
                let mut ids =
                    d.s.layers
                        .iter()
                        .enumerate()
                        .filter(|(_, l)| {
                            d.filter.is_empty()
                                || l.name.to_lowercase().contains(&d.filter.to_lowercase())
                        })
                        .map(|(i, _)| i)
                        .collect::<Vec<_>>();
                let count = |i: usize| {
                    if d.orbit.active {
                        d.s.model.layer_counts.get(i).copied().unwrap_or(0)
                    } else {
                        d.s.layers[i].count
                    }
                };
                ids.sort_by(|&i, &j| {
                    let (l, r) = (&d.s.layers[i], &d.s.layers[j]);
                    (count(i) == 0, l.short(), &l.name).cmp(&(count(j) == 0, r.short(), &r.name))
                });
                let top = y + 84.;
                let rows = self.scroll(d, b, top, b.base() - 39., 32., ids.len());
                if ids.is_empty() {
                    c.center("没有匹配的图层", r(x, top + 10., w, 26.), 12., SOFT);
                }
                for (n, j) in rows.enumerate() {
                    let i = ids[j];
                    let l = &d.s.layers[i];
                    let y = top + n as f64 * 32.;
                    let row = r(b.x + 7., y, b.w - 43., 31.);
                    let hot = self.hit(row, Action::Layer(i), &format!("{}    单击开关", l.name));
                    let only = d.solo.as_ref().is_some_and(|x| x.0 == i);
                    if only || hot {
                        c.rounded(
                            r(row.x, row.y, b.w - 15., 31.),
                            4.,
                            if only { TINT } else { 0xeaf0f3 },
                            0,
                        );
                    }
                    let tone = if l.active() { 0x566d7e } else { 0xaab6bf };
                    glyph(
                        c,
                        if l.active() { "eye" } else { "eyeoff" },
                        p(x + 7., y + 15.),
                        16.,
                        tone,
                    );
                    let color = render::layer_ink(l.short(), l.color, paper, plain);
                    c.rounded(
                        r(x + 24., y + 10., 10., 10.),
                        2.,
                        if l.active() { color } else { 0xd5dce1 },
                        0xb9c5cc,
                    );
                    let mut name = l.short().to_string();
                    if d.studio.locked.contains(&i) {
                        name.insert_str(0, "[锁] ");
                    }
                    if l.frozen {
                        name.insert_str(0, "[冻] ");
                    }
                    if (j > 0 && d.s.layers[ids[j - 1]].short() == l.short())
                        || (j + 1 < ids.len() && d.s.layers[ids[j + 1]].short() == l.short())
                    {
                        name.push_str(" · ");
                        name.push_str(l.name.split(['-', '$']).next().unwrap_or(""));
                    }
                    c.left(
                        &name,
                        r(x + 40., y, b.w - 128., 31.),
                        12.3,
                        if l.active() { INK } else { MUTE },
                    );
                    c.right(&pretty(count(i)), r(b.end() - 83., y, 43., 31.), 11., SOFT);
                    self.small(
                        r(b.end() - 35., y + 3., 25., 25.),
                        Action::Solo(i),
                        "solo",
                        if only {
                            "退出独显"
                        } else {
                            "只显示这一层"
                        },
                        only,
                        false,
                    );
                }
                c.fill(r(b.x + 1., b.base() - 38., b.w - 1., 38.), 0xeff3f6);
                c.left(
                    &format!(
                        "已开 {} / {} 层   ·   可见 {} 个图元",
                        d.s.layers.iter().filter(|l| l.active()).count(),
                        d.s.layers.len(),
                        pretty(if d.orbit.active {
                            d.orbit.visible
                        } else {
                            d.visible
                        })
                    ),
                    r(x, b.base() - 38., w, 38.),
                    11.8,
                    SOFT,
                );
            }
            Pane::Properties if d.orbit.active => self.spatial_properties(d, b, y),
            Pane::Properties => {
                let mut y = y;
                if let Some(i) = d.sel {
                    let it = &d.s.items[i];
                    let u = d.scale();
                    self.title(
                        b,
                        y,
                        &format!(
                            "{}{}",
                            if it.meta.proxy.is_empty() {
                                ""
                            } else {
                                "代理 · "
                            },
                            it.name()
                        ),
                    );
                    y += 36.;
                    let mut data = vec![
                        ("句柄", it.short_id().to_string()),
                        ("图层", d.s.layers[it.meta.layer].short().to_string()),
                    ];
                    if !it.meta.block.is_empty() {
                        data.push(("图块", it.meta.block.clone()));
                    }
                    if !it.meta.proxy.is_empty() {
                        data.push(("原始类型", it.meta.proxy.clone()));
                    }
                    if let Some(l) = &it.label {
                        data.push(("内容", l.value.clone()));
                    }
                    if let Some(rad) = it.radius {
                        data.push(("半径", u.length(rad)));
                    }
                    if d.uneditable(it) {
                        data.push(("编辑", "图层或父层已锁定".into()));
                    }
                    if it.kind == "HATCH" {
                        let name = match it.hatch_style {
                            0 => "普通",
                            1 => "仅外部",
                            2 => "忽略孤岛",
                            _ => "未知",
                        };
                        data.push((
                            "填充规则",
                            if it.hatch_uncertain {
                                format!("{name} · 待核对")
                            } else {
                                format!("{name} · 忽略 {} 环", it.hatch_ignored_loops)
                            },
                        ));
                    }
                    if !it.picture_frame() && it.length() > 1e-10 {
                        data.push((
                            if it.kind == "ARC" {
                                "弧长"
                            } else if it.approx {
                                "近似长度"
                            } else {
                                "长度"
                            },
                            u.length(it.length()),
                        ));
                    }
                    if !it.picture_frame()
                        && !it.hatch_uncertain
                        && it.paths.len() == 1
                        && it.paths[0].closed
                    {
                        let k = &it.paths[0].knots;
                        if k.len() <= 512 && simple(k) {
                            data.push((
                                if it.approx {
                                    "近似面积"
                                } else {
                                    "轮廓面积"
                                },
                                u.area(measures(k, true).1),
                            ));
                        } else {
                            data.push(("轮廓面积", "按 Q 量取并检查边界".to_string()));
                        }
                    }
                    for (j, (_, q)) in it
                        .anchors
                        .iter()
                        .filter(|(k, _)| k == "端点")
                        .take(2)
                        .enumerate()
                    {
                        data.push((
                            if j == 0 { "第一点" } else { "第二点" },
                            format!("{} , {}", num(q.x), num(q.y)),
                        ));
                    }
                    if let Some((_, q)) = it.anchors.iter().find(|(kind, _)| kind == "圆心") {
                        data.push(("圆心", format!("{} , {}", num(q.x), num(q.y))));
                    }
                    for (key, value) in data {
                        self.pair(b, y, key, &value);
                        self.hit(r(x, y, w, 25.), Action::CopyId, &value);
                        y += 26.;
                    }
                    self.button(
                        r(x, y + 4., 58., 29.),
                        Action::Locate(i),
                        "定位",
                        "缩放至选中图元",
                        true,
                    );
                    self.button(
                        r(x + 61., y + 4., 74., 29.),
                        Action::CopyId,
                        "复制句柄",
                        "复制完整图元路径",
                        false,
                    );
                    self.button(
                        r(x + 134., y + 4., 69., 29.),
                        Action::KeepLayer,
                        "独显层",
                        "只看所属层",
                        false,
                    );
                    y += 48.;
                    self.divider(b, y);
                    y += 10.;
                } else {
                    c.left(
                        "单击图元查看几何参数和所属图层。",
                        r(x, y, w, 32.),
                        12.,
                        SOFT,
                    );
                    y += 44.;
                    self.divider(b, y);
                    y += 10.;
                }
                self.title(b, y, "图纸信息");
                y += 37.;
                for (key, v) in [
                    ("文件", d.s.name.clone()),
                    ("格式", d.s.version.clone()),
                    ("原图单位", d.s.unit().0.into()),
                    ("实体记录", pretty(d.s.raw)),
                    ("图块实例", pretty(d.s.inserts)),
                    ("图层", pretty(d.s.layers.len())),
                    ("代理对象", pretty(d.s.proxy)),
                    ("视图", "模型空间 · XY 投影".into()),
                    ("读取与展开", format!("{:.0} ms", d.s.ms)),
                ] {
                    if y + 29. > b.base() - 41. {
                        break;
                    }
                    self.pair(b, y, key, &v);
                    y += 26.;
                }
                self.button(
                    r(x, y + 4., 98., 29.),
                    Action::Issues,
                    "读取信息",
                    "查看解析提示",
                    true,
                );
            }
            Pane::History => self.history(d, b, y),
            Pane::Search => {
                self.title(b, y, "查找结果");
                let query = r(x, y + 38., w, 33.);
                let h = self.hit(query, Action::Search, "修改查找内容   Ctrl+F");
                c.rounded(query, 4., WHITE, if h { ACCENT } else { RULE });
                glyph(c, "search", p(x + 15., query.mid().y), 15., SOFT);
                c.left(&d.search, r(x + 26., query.y, w - 84., 33.), 12.8, INK);
                c.right(
                    &format!("{} 项", d.results.len()),
                    r(query.end() - 61., query.y, 55., 33.),
                    11.,
                    SOFT,
                );
                let y = y + 85.;
                let rows = self.scroll(d, b, y, b.base() - 6., 52., d.results.len());
                if d.results.is_empty() {
                    c.center("没有找到匹配的图元", r(x, y, w, 30.), 12.5, SOFT);
                }
                for (j, i) in rows.enumerate() {
                    let index = d.results[i];
                    let it = &d.s.items[index];
                    let yy = y + j as f64 * 52.;
                    let row = r(x - 5., yy, w + 10., 50.);
                    let name = it
                        .label
                        .as_ref()
                        .map(|t| t.value.as_str())
                        .unwrap_or(it.name());
                    let hot = self.hit(
                        row,
                        Action::Result(index),
                        &format!("#{}  {}", it.meta.id, name),
                    );
                    let active = d.sel == Some(index);
                    if active || hot {
                        c.rounded(row, 5., if active { TINT } else { RULE }, 0)
                    }
                    c.text(
                        name,
                        r(x + 3., yy + 1., w - 77., 25.),
                        13.,
                        if active { ACCENT } else { INK },
                        true,
                        0,
                    );
                    c.right(
                        &format!("#{}", it.short_id()),
                        r(x + w - 76., yy, 71., 25.),
                        11.5,
                        SOFT,
                    );
                    c.left(
                        d.s.layers[it.meta.layer].short(),
                        r(x + 3., yy + 22., w - 5., 23.),
                        11.5,
                        SOFT,
                    );
                }
            }
            Pane::Issues => {
                self.title(b, y, "读取信息");
                let mut y = y + 36.;
                for (name, val) in [
                    ("图纸", d.s.name.clone()),
                    ("版本", d.s.version.clone()),
                    ("原图单位", d.s.unit().0.into()),
                    ("读取实体", pretty(d.s.raw)),
                    (
                        "可见图元",
                        pretty(if d.orbit.active {
                            d.orbit.visible
                        } else {
                            d.visible
                        }),
                    ),
                    ("代理对象", pretty(d.s.proxy)),
                    ("缓存显示", pretty(d.s.shown)),
                    ("缓存待核", pretty(d.s.missing)),
                    ("读取与展开", format!("{:.1} ms", d.s.ms)),
                ] {
                    self.pair(b, y, name, &val);
                    y += 24.;
                }
                self.divider(b, y + 5.);
                y += 13.;
                let lines =
                    d.s.issues
                        .iter()
                        .map(|(s, n)| format!("{s}  × {n}"))
                        .chain(d.s.details.iter().cloned())
                        .collect::<Vec<_>>();
                if lines.is_empty() {
                    c.left("读取器没有报告额外提示。", r(x, y, w, 28.), 12., ACCENT);
                }
                if d.s.missing > 0 {
                    c.text(
                        "请用原专业软件核对缺失图形。",
                        r(x, y, w, 28.),
                        12.,
                        0xb25824,
                        true,
                        0,
                    );
                    y += 30.;
                }
                let rows = self.scroll(d, b, y, b.base() - 5., 29., lines.len());
                for (j, i) in rows.enumerate() {
                    let rr = r(x, y + j as f64 * 29., w, 29.);
                    c.left(
                        &lines[i],
                        rr,
                        11.9,
                        if i < d.s.issues.len() { 0xab5527 } else { SOFT },
                    );
                    self.hit(rr, Action::Issues, &lines[i]);
                }
            }
            Pane::Help => {
                let help = if d.orbit.active { ORBIT_HELP } else { HELP };
                self.title(
                    b,
                    y,
                    if d.orbit.active {
                        "三维浏览与测距"
                    } else {
                        "浏览与测量"
                    },
                );
                let rows = self.scroll(d, b, y + 39., b.base() - 8., 27., help.len());
                for (j, i) in rows.enumerate() {
                    let (k, v) = help[i];
                    self.pair(b, y + 38. + j as f64 * 27., k, v);
                }
            }
            Pane::Report => self.report_panel(d, b, y),
            Pane::Mcp => {
                self.title(b, y, "MCP 接入");
                let y = y + 38.;
                self.pair(b, y, "图纸", &d.s.name);
                self.pair(b, y + 26., "传输", "本机标准输入输出");
                self.pair(b, y + 52., "权限", "只读 · 限定当前文件");
                self.divider(b, y + 87.);
                if crate::mcp::is_drawing(&d.s.src) {
                    use crate::mcp::ConfigFormat;
                    let button_width = (w - 8.) / 2.;
                    for (row, notes) in [false, true].into_iter().enumerate() {
                        let top = y + 95. + row as f64 * 71.;
                        if notes && (d.annotation.is_none() || d.journal.dirty()) {
                            c.left(
                                "按 Ctrl+S 保存后可附带标注和比例。",
                                r(x, top, w, 26.),
                                11.7,
                                SOFT,
                            );
                            continue;
                        }
                        c.text(
                            if notes {
                                "图纸和已保存标注"
                            } else {
                                "仅当前图纸"
                            },
                            r(x, top, w, 24.),
                            12.3,
                            INK,
                            true,
                            0,
                        );
                        for (col, (format, title, tip)) in [
                            (ConfigFormat::Json, "复制 JSON", "通用 MCP 客户端配置"),
                            (
                                ConfigFormat::Codex,
                                "复制 Codex 配置",
                                "适用于 Codex 的 TOML 配置片段",
                            ),
                        ]
                        .into_iter()
                        .enumerate()
                        {
                            let rect = r(
                                x + (button_width + 8.) * col as f64,
                                top + 27.,
                                button_width,
                                31.,
                            );
                            let hover = self.hit(rect, Action::CopyMcp { notes, format }, tip);
                            c.rounded(
                                rect,
                                5.,
                                if hover { TINT } else { WHITE },
                                if hover { ACCENT } else { RULE },
                            );
                            c.text(title, rect, 12., ACCENT, true, 1);
                        }
                    }
                    self.divider(b, y + 243.);
                    c.left(
                        "客户端独立读取文件，配置含本机路径。",
                        r(x, y + 251., w, 24.),
                        11.5,
                        SOFT,
                    );
                } else {
                    c.left(
                        "请打开原始 DWG 或 DXF 图纸。",
                        r(x, y + 98., w, 28.),
                        12.,
                        INK,
                    );
                    c.left(
                        "解析目录不能直接提供给 MCP。",
                        r(x, y + 125., w, 28.),
                        12.,
                        SOFT,
                    );
                }
            }
            Pane::More => {
                self.title(b, y, "更多工具");
                let commands = [
                    (Action::Pane(Pane::Mcp), "panel", "MCP 接入", ""),
                    (
                        Action::Tool(Tool::Calibrate),
                        "calibrate",
                        "按已知距离校准比例",
                        "K",
                    ),
                    (Action::ResetScale, "undo", "恢复原图比例", ""),
                    (Action::Tool(Tool::Rect), "rect", "矩形标注", "M"),
                    (Action::Tool(Tool::Line), "line", "画辅助线", ""),
                    (Action::Rotate, "rotate", "逆时针旋转 90°", ""),
                    (Action::North, "fit", "恢复图纸方向", ""),
                    (
                        Action::Colors,
                        "layer",
                        if plain {
                            "切换 CAD 原色"
                        } else {
                            "切换清晰配色"
                        },
                        "",
                    ),
                    (Action::Previous, "left", "上一个视图", "Alt+←"),
                    (Action::Next, "right", "下一个视图", "Alt+→"),
                    (Action::Bookmark, "save", "记住当前视图", ""),
                    (Action::Recall, "solo", "回到记忆视图", ""),
                    (Action::LoadNotes, "open", "载入测量与标注", ""),
                    (Action::SaveAs, "save", "标注另存为", ""),
                    (Action::Csv, "export", "测量统计导出 CSV", "Ctrl+E"),
                    (Action::Snapshot, "export", "导出当前视图 PNG", ""),
                    (Action::Print, "file", "打印选区或视图", "Ctrl+P"),
                    (Action::Issues, "help", "读取信息", ""),
                ];
                let rows = self.scroll(d, b, y + 39., b.base() - 6., 34., commands.len());
                for (j, i) in rows.enumerate() {
                    let (action, icon, name, key) = commands[i];
                    let row = r(x - 4., y + 39. + j as f64 * 34., w + 8., 32.);
                    if self.hit(row, action, name) {
                        c.rounded(row, 4., RULE, 0)
                    }
                    glyph(c, icon, p(x + 11., row.mid().y), 16.5, SOFT);
                    c.left(name, r(x + 30., row.y, w - 77., 32.), 12.5, INK);
                    c.right(key, r(x + w - 57., row.y, 55., 32.), 11.5, SOFT);
                }
            }
        }
        c.restore(state)
    }
}
