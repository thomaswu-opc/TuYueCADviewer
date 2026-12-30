//! Live orientation, object information and orbit commands. The orientation
//! cube and the drawing share the exact same camera basis.
use crate::{
    app::*,
    draw::*,
    geo::*,
    measure::{num, pretty},
    menus,
    orbit::{Command as O, Preset as P, Style as M},
    page::*,
    spatial::dot,
    ui::*,
};
use Action::Spatial as S;
impl Ui<'_> {
    pub fn spatial_tools(&mut self, a: &App, d: &Page, y: f64, h: f64) {
        let o = &d.orbit;
        let w = a.size.x;
        let mut x = 11.;
        let top = y + (h - 32.) / 2.;
        let facing = o.camera.preset();
        let tight = w < 960.;
        let commands = [
            (
                O::Toggle,
                "返回二维",
                "返回二维图纸并恢复上次视角    F4",
                82.,
                false,
                0.,
            ),
            (
                O::Orbit,
                "环绕",
                "左键拖动旋转    V",
                54.,
                !o.pan && !o.measuring,
                0.,
            ),
            (O::Pan, "平移", "左键拖动平移    H", 54., o.pan, 0.),
            (
                O::Fit,
                "全图",
                "当前方向显示所有可见对象    F",
                54.,
                false,
                0.,
            ),
            (
                O::Home,
                "复位",
                "恢复正交等轴测全图    Home",
                54.,
                false,
                1000.,
            ),
            (
                O::View(P::Iso),
                "等轴测",
                "等轴测    0",
                65.,
                facing == Some(P::Iso),
                0.,
            ),
            (
                O::View(P::Top),
                "俯视",
                "俯视    7",
                50.,
                facing == Some(P::Top),
                740.,
            ),
            (
                O::View(P::Front),
                "前视",
                "前视    1",
                50.,
                facing == Some(P::Front),
                820.,
            ),
            (
                O::View(P::Right),
                "右视",
                "右视    3",
                50.,
                facing == Some(P::Right),
                900.,
            ),
            (
                O::Mode(M::Shaded),
                "着色",
                "着色带边    W 切换显示模式",
                52.,
                o.style == M::Shaded,
                0.,
            ),
            (
                O::Mode(M::Hidden),
                "消隐",
                "按面遮挡背后边线",
                52.,
                o.style == M::Hidden,
                660.,
            ),
            (
                O::Mode(M::Wire),
                "线框",
                "显示全部边线",
                52.,
                o.style == M::Wire,
                0.,
            ),
            (
                O::Perspective,
                if o.camera.perspective {
                    "透视投影"
                } else {
                    "正交投影"
                },
                "切换正交与透视投影    5",
                82.,
                o.camera.perspective,
                0.,
            ),
        ];
        for (i, (cmd, label, tip, width, on, min)) in commands.into_iter().enumerate() {
            if w < min {
                continue;
            }
            if matches!(i, 1 | 5 | 9 | 12) {
                let gap = if tight { 12. } else { 22. };
                self.c.fill(r(x + gap * 0.5, top + 6., 1., 20.), 0xd6dfe5);
                x += gap;
            }
            if x + width > w - 95. {
                break;
            }
            self.button(r(x, top, width - 2., 32.), S(cmd), label, tip, on);
            x += width;
        }
        if x + 91. < w - 92. {
            self.button(
                r(x + 8., top, 83., 32.),
                S(O::Distance),
                "三维测距",
                "点取三维几何上的两点    Shift+D",
                o.measuring,
            );
        }
        let b = r(w - 87., top, 76., 32.);
        let hot = self.hit(
            b,
            Action::Menu(menus::SPATIAL),
            "视角、聚焦和显示设置    右键",
        );
        if hot {
            self.c.rounded(b, 4., TINT, 0);
        }
        self.c
            .text("三维菜单", r(b.x, b.y, 63., b.h), 12.4, ACCENT, true, 1);
        let m = p(b.end() - 10., b.mid().y);
        self.c.poly(
            &[m + p(-3., -1.5), m + p(0., 1.5), m + p(3., -1.5)],
            ACCENT,
            1.4,
            false,
        );
    }
    fn orientation(&mut self, d: &Page, anchor: Pt, paper: bool) {
        let c = self.c;
        let [right, up, eye] = d.orbit.camera.axes();
        let x = vec3(1., 0., 0.);
        let y = vec3(0., 1., 0.);
        let z = vec3(0., 0., 1.);
        let screen = |v| anchor + p(dot(v, right), -dot(v, up)) * 27.;
        for (normal, u, v, front, back, light, shade) in [
            (x, y, z, P::Right, P::Left, 0xc6d7e2, 0x47647b),
            (y, x, z, P::Back, P::Front, 0xdbe7ee, 0x385469),
            (z, x, y, P::Top, P::Bottom, 0xeaf2f7, 0x587991),
        ] {
            let amount = dot(eye, normal);
            if amount.abs() < 1e-4 {
                continue;
            }
            let side = if amount > 0. { front } else { back };
            let n = normal * amount.signum();
            let quad = [n - u - v, n + u - v, n + u + v, n - u + v].map(screen);
            let center = screen(n);
            let mut bounds = Bounds::default();
            for pt in quad {
                bounds.extend(pt)
            }
            let target = Target {
                action: S(O::View(side)),
                rect: r(bounds.lo.x, bounds.lo.y, bounds.size().x, bounds.size().y),
                face: Some(quad),
                tip: format!("切换至{}", side.title()),
            };
            let hot = target.contains(self.mouse);
            self.targets.push(target);
            let selected = d.orbit.camera.preset() == Some(side);
            let color = if hot || selected {
                if paper { 0xb2f1db } else { 0x146855 }
            } else if paper {
                light
            } else {
                shade
            };
            let stroke = if paper { 0x728a9a } else { 0x9fb8c9 };
            c.polygon(&quad, color);
            c.poly(
                &[quad[0], quad[1], quad[2], quad[3], quad[0]],
                stroke,
                1.,
                false,
            );
            if amount.abs() > 0.35 {
                c.text(
                    side.title().trim_end_matches('视'),
                    r(center.x - 10., center.y - 10., 20., 20.),
                    12.,
                    if paper { INK } else { WHITE },
                    true,
                    1,
                );
            }
        }
        let b = r(anchor.x - 42., anchor.y + 49., 84., 23.);
        let hover = self.hit(
            b,
            Action::Menu(menus::DIRECTIONS),
            "选择六面视图、等轴测或透视投影",
        );
        c.rounded(
            b,
            4.,
            if paper {
                if hover { TINT } else { 0xf5ffffff }
            } else if hover {
                TOP_HOVER
            } else {
                0xed1d3041
            },
            if paper { 0xd1dde4 } else { 0x405767 },
        );
        c.center("切换方向", b, 11.8, if paper { ACCENT } else { MINT });
    }
    pub fn spatial_overlay(&mut self, a: &App, d: &Page, b: R) {
        let c = self.c;
        let saved = c.state();
        c.clip(b);
        let o = &d.orbit;
        let foreground = if a.paper { INK } else { WHITE };
        let active = if a.paper { ACCENT } else { MINT };
        if o.visible == 0 {
            c.text(
                "当前没有可见的三维对象",
                r(b.x, b.mid().y - 35., b.w, 30.),
                17.,
                foreground,
                true,
                1,
            );
            let rect = r(b.mid().x - 66., b.mid().y + 8., 132., 33.);
            self.hit(rect, Action::Layers(Some(true)), "打开并解冻所有图层");
            c.rounded(rect, 4., ACCENT, 0);
            c.center("显示全部图层", rect, 12.5, WHITE);
        }
        if b.w > 355. && b.h > 245. {
            self.orientation(
                d,
                p(b.end() - 75., b.y + if a.full { 95. } else { 66. }),
                a.paper,
            );
        }
        if b.w > 465. && b.h > 195. {
            let m = p(b.x + 69., b.base() - 72.);
            let [x, y, z] = o.camera.axes();
            let mut arrows = [
                (
                    "X",
                    p(x.x, -y.x),
                    z.x,
                    if a.paper { 0xb63730 } else { 0xff8174 },
                ),
                (
                    "Y",
                    p(x.y, -y.y),
                    z.y,
                    if a.paper { 0x11734f } else { 0x70deb0 },
                ),
                (
                    "Z",
                    p(x.z, -y.z),
                    z.z,
                    if a.paper { 0x2465bb } else { 0x72baff },
                ),
            ];
            arrows.sort_by(|a, b| a.2.total_cmp(&b.2));
            for (s, dir, depth, color) in arrows {
                if dir.len() < 0.12 {
                    c.dot(m, 5., color);
                    c.dot(m, 3., if a.paper { WHITE } else { TOP });
                    if depth > 0. {
                        c.dot(m, 1.4, color)
                    }
                    continue;
                }
                let tip = m + dir * 38.;
                let u = dir.unit();
                c.line(m, tip, color, 1.7);
                c.polygon(
                    &[
                        tip,
                        tip - u * 6. + u.perp() * 2.8,
                        tip - u * 6. - u.perp() * 2.8,
                    ],
                    color,
                );
                let q = tip + u * 10.;
                c.text(s, r(q.x - 7., q.y - 9., 14., 18.), 11., color, true, 1);
            }
            c.dot(m, 2.5, foreground);
        }
        if let Some(hit) = o.selected {
            let point = xy(o.camera.projector(b).project(hit.point));
            if b.inside(point) {
                c.dot(point, 4.5, TOP);
                c.dot(point, 3., MINT);
            }
            if a.notice.is_none() && a.busy.is_none() && b.w >= 410. {
                let obj = &d.s.model.parts[hit.index];
                let label = format!(
                    "{}    {}    #{}",
                    obj.kind,
                    d.s.layers[obj.layer].short(),
                    obj.id
                );
                let width = (c.string_width(&label, 12.5, false) + 26.).clamp(125., b.w - 174.);
                let block = r(b.x + 16., b.y + 16., width, 32.);
                let hot = self.hit(
                    block,
                    Action::Pane(Pane::Properties),
                    "查看选中对象的 XYZ、边线与三角面",
                );
                c.rounded(
                    block,
                    5.,
                    if hot { TOP_HOVER } else { 0xee1c2e3d },
                    0x476071,
                );
                c.left(
                    &label,
                    r(block.x + 12., block.y, block.w - 22., block.h),
                    12.5,
                    MINT,
                );
            }
        }
        if o.measuring {
            self.ruler_overlay(a, d, b);
        }
        if matches!(a.drag, Some(Drag::Orbit(_, _, false, true))) {
            let q = o.camera.pivot_screen(b);
            if b.inside(q) {
                for axis in [p(1., 0.), p(0., 1.)] {
                    for side in [-1., 1.] {
                        c.line(q + axis * (4. * side), q + axis * (11. * side), active, 1.4)
                    }
                }
                c.dot(q, 2., active)
            }
        }
        c.restore(saved);
    }
}
impl Ui<'_> {
    pub fn spatial_status(&mut self, d: &Page, b: R) {
        let c = self.c;
        let o = &d.orbit;
        let m = &d.s.model;
        c.fill(b, 0x1c2b38);
        let mut extra = Vec::new();
        if !m.bounds.spatial() {
            extra.push("平面几何".to_string())
        }
        if m.array_limit || m.placement_limit {
            extra.push("实例信息受限".into())
        }
        if m.sampling.limited > 0 || m.sampling.unverified > 0 || m.sampling.solid_floor {
            extra.push("弦差待核".into())
        } else if m.sampling.mm_per_unit.is_none() && m.sampling.controlled > 0 {
            extra.push("单位未定".into())
        }
        if m.instance_limit {
            extra.push("线框回退受限".into())
        }
        if m.truncated {
            extra.push("部分载入".into())
        }
        if m.wire_only > 0 {
            extra.push(format!("{} 个仅边线", pretty(m.wire_only)))
        }
        if m.missing > 0 {
            extra.push(format!("{} 个未绘出", pretty(m.missing)))
        }
        if d.s.missing > 0 {
            extra.push(format!("{} 个代理待核", pretty(d.s.missing)))
        }
        let summary = if extra.is_empty() {
            format!(
                "{} 条边线    {} 个三角面",
                pretty(m.lines.len()),
                pretty(m.faces.len())
            )
        } else {
            extra.join("   ·   ")
        };
        let width = (c.string_width(&summary, 12., false) + 32.).min(b.w * 0.45);
        let region = r(b.end() - width, b.y, width - 6., b.h);
        let hover = self.hit(region, Action::Issues, "查看三维几何及原图的读取提示");
        c.center(
            &summary,
            region,
            12.,
            if hover {
                MINT
            } else if !extra.is_empty() {
                0xffce82
            } else {
                0xcbd9e3
            },
        );
        let mode = format!(
            "三维   /   {}",
            if o.measuring {
                "测距"
            } else if o.pan {
                "平移"
            } else {
                "环绕"
            }
        );
        c.text(&mode, r(14., b.y, 90., b.h), 12., MINT, true, 0);
        for x in [102., region.x - 3.] {
            c.fill(r(x, b.y + 8., 1., b.h - 16.), 0x435564);
        }
        let hint = if o.measuring {
            match o.ruler.len() {
                0 => "单击可见面或边线取第一点    可拖动旋转    Esc 退出",
                1 => "单击取第二点    可旋转、平移或缩放后继续",
                _ => "显示几何近似值    Ctrl+C 复制    单击重新测量    Esc 退出",
            }
        } else if o.pan {
            "左键平移    Shift + 中键旋转    V 恢复环绕"
        } else if o.selected.is_some() {
            "双击设置旋转中心    Enter 聚焦    Esc 取消选择"
        } else if region.x > 600. {
            "左键拖动旋转    中键平移    滚轮缩放    双击设置旋转中心    右键菜单"
        } else {
            "左键旋转    中键平移    滚轮缩放"
        };
        c.left(hint, r(115., b.y, region.x - 130., b.h), 12., 0xc8d6df);
    }
    pub fn spatial_properties(&mut self, d: &Page, b: R, y: f64) {
        let x = b.x + 14.;
        let w = b.w - 28.;
        let Some(hit) = d.orbit.selected else {
            self.title(
                b,
                y,
                if d.orbit.camera.pinned {
                    "三维视口  ·  指定旋转中心"
                } else {
                    "三维视口  ·  动态旋转中心"
                },
            );
            for (n, (key, value)) in [
                ("显示方式", d.orbit.style.name().to_string()),
                (
                    "投影",
                    if d.orbit.camera.perspective {
                        "透视".into()
                    } else {
                        "正交".into()
                    },
                ),
                ("可见对象", pretty(d.orbit.visible)),
                ("边线", pretty(d.s.model.lines.len())),
                ("三角面", pretty(d.s.model.faces.len())),
                ("旋转中心 X", num(d.orbit.camera.pivot.x)),
                ("Y", num(d.orbit.camera.pivot.y)),
                ("Z", num(d.orbit.camera.pivot.z)),
                (
                    "曲线弦差目标",
                    if d.s.model.sampling.mm_per_unit.is_none() {
                        "相对值 · 单位未定".into()
                    } else {
                        format!("{} mm", crate::spatial_curve::POINT_MM)
                    },
                ),
            ]
            .into_iter()
            .enumerate()
            {
                self.pair(b, y + 39. + n as f64 * 26., key, &value);
            }
            self.c.left(
                "单击边线或表面查看对象属性。",
                r(x, y + 290., w, 28.),
                12.,
                SOFT,
            );
            self.c.left(
                "双击拾取点，围绕该点旋转。",
                r(x, y + 317., w, 28.),
                12.,
                SOFT,
            );
            return;
        };
        let part = &d.s.model.parts[hit.index];
        let q = hit.point;
        self.title(b, y, &format!("三维对象  ·  {}", part.kind));
        let mut top = y + 39.;
        for (label, cmd, tip) in [
            ("聚焦", O::Focus, "以选中对象为中心缩放    Enter"),
            ("设为中心", O::Center, "围绕拾取点旋转"),
            (
                "复制路径",
                O::CopyId,
                "复制块、阵列单元和图元句柄组成的路径    Ctrl+C",
            ),
        ]
        .into_iter()
        {
            let i = match cmd {
                O::Focus => 0.,
                O::Center => 1.,
                _ => 2.,
            };
            self.button(
                r(x + i * w / 3., top, w / 3. - 2., 30.),
                S(cmd),
                label,
                tip,
                cmd == O::Focus,
            );
        }
        top += 42.;
        let unit = d.s.unit().0;
        let extent = part.bounds.hi - part.bounds.lo;
        let mut rows = vec![
            ("对象路径", part.id.clone()),
            (
                "源句柄",
                crate::spatial_instances::leaf(&part.id).to_string(),
            ),
            ("几何来源", part.description().to_string()),
            ("图层", d.s.layers[part.layer].name.clone()),
            ("原图单位", unit.to_string()),
            ("拾取 X", num(q.x)),
            ("拾取 Y", num(q.y)),
            ("拾取 Z", num(q.z)),
            ("X 范围", num(extent.x)),
            ("Y 范围", num(extent.y)),
            ("Z 范围", num(extent.z)),
            ("边线", pretty(part.edges)),
            ("三角面", pretty(part.faces)),
        ];
        if let Some(ins) = d.s.model.container(&part.id) {
            rows.insert(3, ("所属块", ins.block.clone()));
            if ins.array() {
                rows.insert(
                    4,
                    (
                        "阵列单元",
                        format!(
                            "第 {} / {} 行  第 {} / {} 列",
                            ins.row + 1,
                            ins.rows,
                            ins.column + 1,
                            ins.columns
                        ),
                    ),
                );
            }
        }
        if let Some(info) =
            d.s.model
                .bodies
                .definitions
                .get(crate::spatial_instances::leaf(&part.id))
        {
            rows.push((
                "原生定义",
                format!(
                    "{}  {} 壳  {} 面",
                    info.format,
                    pretty(info.shells),
                    pretty(info.faces)
                ),
            ));
            rows.push((
                "定义边 / 顶点",
                format!("{} / {}", pretty(info.edges), pretty(info.vertices)),
            ));
        }
        let visible = self.scroll(d, b, top, b.base() - 10., 26., rows.len());
        for (j, i) in visible.enumerate() {
            let (key, value) = &rows[i];
            let row = top + j as f64 * 26.;
            self.pair(b, row, key, value);
            self.hit(
                r(x, row, w, 25.),
                S(O::CopyId),
                &format!("{key}    {value}    单击复制完整对象路径"),
            );
        }
    }
}

impl Page {
    fn spatial_readout(&self) -> Option<(String, String)> {
        let [a, b] = self.orbit.ruler.as_slice() else {
            return None;
        };
        let delta = b.point - a.point;
        let units = self.s.unit().0;
        let main = format!(
            "空间距离  ≈ {} {}     水平  ≈ {} {}",
            num(crate::spatial::len(delta)),
            units,
            num(xy(delta).len()),
            units
        );
        let detail = format!(
            "ΔX  {}     ΔY  {}     ΔZ  {}  {}",
            num(delta.x),
            num(delta.y),
            num(delta.z),
            units
        );
        Some((main, detail))
    }
    pub fn spatial_distance(&self) -> Option<String> {
        let (summary, delta) = self.spatial_readout()?;
        let mut result = format!("{summary}\r\n{delta}");
        for (i, pick) in self.orbit.ruler.iter().enumerate() {
            let q = pick.point;
            let id = &self.s.model.parts[pick.index].id;
            result.push_str(&format!(
                "\r\n{}  #{}    X {}    Y {}    Z {}",
                if i == 0 { "A" } else { "B" },
                id,
                num(q.x),
                num(q.y),
                num(q.z)
            ));
        }
        result.push_str("\r\n取自三维显示几何，曲线与曲面可能已离散。");
        Some(result)
    }
}
impl Ui<'_> {
    fn ruler_overlay(&mut self, a: &App, d: &Page, b: R) {
        let o = &d.orbit;
        let pr = o.camera.projector(b);
        let c = self.c;
        let color = if a.paper { 0x965700 } else { 0xffcf72 };
        let screen = |hit: &crate::orbit::Pick| xy(pr.project(hit.point));
        if let Some(first) = o.ruler.first() {
            let target = o
                .ruler
                .get(1)
                .map(screen)
                .or_else(|| (a.drag.is_none() && b.inside(self.mouse)).then_some(self.mouse));
            if let Some(other) = target
                && let Some(line) = crate::orbit_draw::guide(screen(first), other, b)
            {
                c.poly(&line, color, 1.8, o.ruler.len() < 2)
            }
        }
        for (i, pt) in o.ruler.iter().enumerate() {
            let q = screen(pt);
            if b.inside(q) {
                c.dot(q, 5., if a.paper { WHITE } else { TOP });
                c.dot(q, 3.4, color);
                c.text(
                    if i == 0 { "A" } else { "B" },
                    r(q.x + 5., q.y - 22., 18., 19.),
                    12.,
                    color,
                    true,
                    1,
                );
            }
        }
        if let Some((top, detail)) = d.spatial_readout() {
            let width = (c
                .string_width(&top, 13., true)
                .max(c.string_width(&detail, 12., false))
                + 30.)
                .min((b.w - 160.).max(215.));
            let rect = r(b.x + 16., b.y + 16., width, 68.);
            let hover = self.hit(
                rect,
                S(O::CopyDistance),
                "单击复制测距数据与两点 XYZ    Ctrl+C",
            );
            c.rounded(
                rect,
                5.,
                if hover { TOP_HOVER } else { 0xf41d2f3e },
                0x4a6376,
            );
            c.text(
                &top,
                r(rect.x + 13., rect.y + 6., width - 26., 26.),
                13.,
                0xffd081,
                true,
                0,
            );
            c.left(
                &detail,
                r(rect.x + 13., rect.y + 32., width - 26., 25.),
                12.,
                0xe5f2f8,
            );
        }
    }
}
