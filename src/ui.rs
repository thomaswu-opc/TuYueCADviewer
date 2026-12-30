use crate::{app::*, draw::*, geo::*, icons::*, measure::*, page::*, reader::Res, render};
pub const INK: u32 = 0x213344;
pub const SOFT: u32 = 0x667b8d;
pub const MUTE: u32 = 0x8797a5;
pub const RULE: u32 = 0xe2e7ec;
pub const ACCENT: u32 = 0x007962;
pub const TINT: u32 = 0xe2f6ef;
pub const BG: u32 = 0xf7f9fb;
pub const WHITE: u32 = 0xffffff;
pub const MINT: u32 = 0x61e5c1;
pub const TOP: u32 = 0x182734;
pub const TOP_HOVER: u32 = 0x2d4353;
pub struct Ui<'a> {
    pub c: &'a Canvas,
    pub mouse: Pt,
    pub targets: Vec<Target>,
    pub max_scroll: usize,
    pub scrollbar: Option<R>,
}
impl Ui<'_> {
    pub fn hit(&mut self, b: R, action: Action, tip: &str) -> bool {
        self.targets.push(Target {
            rect: b,
            action,
            tip: tip.into(),
            face: None,
        });
        b.inside(self.mouse)
    }
    pub fn button(&mut self, b: R, action: Action, text: &str, tip: &str, active: bool) {
        let hover = self.hit(b, action, tip);
        let ink = if active { ACCENT } else { INK };
        if hover || active {
            self.c
                .rounded(b, 4., if active { TINT } else { 0xe9eef2 }, 0);
        }
        self.c.text(text, b, 12.5, ink, active, 1);
    }
    pub fn small(&mut self, b: R, action: Action, icon: &str, tip: &str, active: bool, dark: bool) {
        let hot = self.hit(b, action, tip);
        let ink = match (active, dark) {
            (true, true) => MINT,
            (true, false) => ACCENT,
            (false, true) => 0xd6e2e9,
            _ => SOFT,
        };
        if hot || active {
            self.c.rounded(
                b,
                5.,
                match (active, dark) {
                    (true, true) => 0x26493f,
                    (true, false) => TINT,
                    (false, true) => TOP_HOVER,
                    _ => RULE,
                },
                0,
            );
        }
        glyph(self.c, icon, b.mid(), 18.5, ink)
    }
    fn header(&mut self, a: &App) {
        let w = a.size.x;
        let c = self.c;
        c.fill(r(0., 0., w, HEADER), TOP);
        brand(c, p(17., 11.), 25.);
        c.text("图阅", r(49., 4., 45., 39.), 17., 0xf3fbfd, true, 0);
        c.text("CAD", r(87., 6., 41., 36.), 13., 0xa5bac9, true, 0);
        c.fill(r(133., 12., 1., 24.), 0x364958);
        let op = r(149., 8., 104., 32.);
        let hover = self.hit(op, Action::Open, "打开 DWG 或 DXF   Ctrl+O");
        c.rounded(op, 5., if hover { 0x92f2d5 } else { MINT }, 0);
        glyph(c, "open", p(170., 24.), 19., 0x123b35);
        c.text("打开图纸", r(184., 8., 66., 32.), 13., 0x163b36, true, 0);
        let start = 271.;
        let stop = w - 290.;
        let count = (((stop - start - 26.) / 137.).floor() as usize).max(1);
        let base = a.current.saturating_sub(count - 1);
        let tabw = ((stop - start - 26.) / (a.pages.len() - base).max(1) as f64).clamp(108., 202.);
        let mut x = start;
        if base > 0 {
            self.small(
                r(start - 12., 9., 23., 29.),
                Action::Switch(base - 1),
                "left",
                "上一个页签",
                false,
                true,
            );
            x += 13.;
        }
        for (i, d) in a.pages.iter().enumerate().skip(base).take(count) {
            let b = r(x, 6., tabw - 4., 36.);
            let enabled = i == a.current;
            let hot = self.hit(b, Action::Switch(i), &d.s.src.to_string_lossy());
            if enabled || hot {
                c.rounded(b, 5., if enabled { 0x304656 } else { TOP_HOVER }, 0);
            }
            let label = if d.journal.dirty() {
                format!("●  {}", d.s.name)
            } else {
                d.s.name.clone()
            };
            glyph(
                c,
                "file",
                p(x + 17., 24.),
                16.,
                if enabled { MINT } else { 0x9db2c3 },
            );
            c.text(
                &label,
                r(x + 29., 6., tabw - 61., 36.),
                12.7,
                if enabled { WHITE } else { 0xbcceD8 },
                enabled,
                0,
            );
            self.small(
                r(x + tabw - 31., 12., 24., 24.),
                Action::Close(i),
                "x",
                "关闭此图纸   Ctrl+W",
                false,
                true,
            );
            x += tabw;
        }
        if !a.pages.is_empty() {
            if base + count < a.pages.len() {
                self.small(
                    r(x, 9., 27., 30.),
                    Action::Switch(base + count),
                    "right",
                    "下一个页签",
                    false,
                    true,
                )
            } else {
                self.small(
                    r(x, 9., 28., 30.),
                    Action::Open,
                    "add",
                    "在新页签打开",
                    false,
                    true,
                )
            }
        }
        let mut edge = w - 11.;
        for (icon, title, action, width, tip) in [
            ("help", "", Action::Help, 34., "使用帮助   F1"),
            ("panel", "", Action::TogglePane, 35., "收起或展开面板   Tab"),
            (
                "save",
                "保存标注",
                Action::Save,
                97.,
                "保存测量和标注   Ctrl+S",
            ),
            (
                "search",
                "查找",
                Action::Search,
                74.,
                "查文字、块名或句柄   Ctrl+F",
            ),
        ] {
            if a.pages.is_empty() && action != Action::Help {
                continue;
            }
            edge -= width;
            let b = r(edge, 8., width - 2., 32.);
            let hot = self.hit(b, action, tip);
            if hot {
                c.rounded(b, 5., TOP_HOVER, 0)
            }
            glyph(c, icon, p(edge + 17., 24.), 18., 0xdbe7ee);
            c.left(title, r(edge + 31., 7., width - 32., 34.), 12.8, 0xdbe7ee);
            if action == Action::TogglePane {
                edge -= 8.;
                c.fill(r(edge, 14., 1., 20.), 0x3d515e);
                edge -= 5.;
            }
        }
    }
    fn tools(&mut self, a: &App) {
        let c = self.c;
        let w = a.size.x;
        let y = HEADER;
        let mini = a.preferences.compact;
        let h = COMMANDS - if mini { 24. } else { 0. };
        c.fill(r(0., y, w, h), WHITE);
        c.fill(r(0., y + h - 1., w, 1.), 0xd9e1e7);
        self.category_bar(a, y);
        let y = y + 32.;
        let Some(d) = a.doc() else { return };
        if d.orbit.active {
            self.spatial_tools(a, d, y, h - 32.);
            return;
        }
        let compact = w < 1150.;
        let short = w < 1010.;
        let tools = &[
            ("select", "选择", Tool::Select, "选择图元   V"),
            ("pan", "平移", Tool::Pan, "平移   H"),
            ("zoom", "框选", Tool::Window, "框选放大   Z"),
            ("fit", "全图", Tool::Select, "显示所有开启图层   F"),
            ("distance", "测距", Tool::Distance, "两点距离   D"),
            ("length", "连续", Tool::Length, "连续长度   L"),
            ("area", "面积", Tool::Area, "面积及周长   A"),
            ("degree", "角度", Tool::Angle, "三点夹角   G"),
            ("perp", "垂距", Tool::Perpendicular, "点到直线   P"),
            ("trace", "量图元", Tool::Trace, "直接量取圆、弧或多段线   Q"),
            (
                "calibrate",
                "比例",
                Tool::Calibrate,
                "用已知距离校准比例   K",
            ),
            ("arrow", "箭头", Tool::Arrow, "箭头标记   R"),
            ("rect", "矩形", Tool::Rect, "矩形标记   M"),
            ("text", "文字", Tool::Note, "添加文字   T"),
            ("count", "计数", Tool::Count, "顺序计数   C"),
        ];
        let right = if short {
            155.
        } else if compact {
            185.
        } else {
            224.
        };
        let mut x = 12.;
        let total = if short { 13. } else { 15. };
        let slot = ((w - 25. - right - 33.) / total).clamp(29., 63.);
        for &(name, title, tool, tip) in tools {
            if short && matches!(tool, Tool::Rect | Tool::Calibrate) {
                continue;
            }
            if matches!(name, "distance" | "arrow") {
                x += 6.;
                c.fill(
                    r(
                        x,
                        y + if mini { 8. } else { 14. },
                        1.,
                        if mini { 25. } else { 37. },
                    ),
                    RULE,
                );
                x += 8.;
            }
            let b = r(x, y + 5., slot - 2., if mini { 31. } else { 55. });
            let action = if name == "fit" {
                Action::Fit
            } else {
                Action::Tool(tool)
            };
            let active = matches!(action,Action::Tool(t) if t==d.tool);
            let hot = self.hit(b, action, tip);
            if active || hot {
                c.rounded(b, 6., if active { TINT } else { 0xf0f4f6 }, 0);
            }
            let ink = if active { ACCENT } else { INK };
            glyph(
                c,
                name,
                p(b.mid().x, y + 21.),
                if compact { 19.6 } else { 21. },
                ink,
            );
            if !mini {
                c.text(title, r(x - 1., y + 34., slot, 23.), 12., ink, active, 1);
            }
            x += slot;
        }
        let step = if short {
            30.
        } else if compact {
            35.
        } else {
            40.
        };
        let mut rx = w - 11.;
        for (icon, cmd, tip, active) in [
            ("more", Action::More, "更多工具与导出", false),
            ("fullscreen", Action::ToggleFull, "全屏   F11", a.full),
            ("sun", Action::Paper, "切换明暗背景   B", a.paper),
            ("redo", Action::Redo, "重做   Ctrl+Y", false),
            ("undo", Action::Undo, "撤销   Ctrl+Z", false),
        ] {
            rx -= step;
            let enabled = match cmd {
                Action::Redo => d.journal.can_redo(),
                Action::Undo => d.journal.can_undo() || !d.pending.is_empty(),
                _ => true,
            };
            let b = r(rx, y + if mini { 3. } else { 15. }, step - 2., 35.);
            if enabled {
                self.small(
                    b,
                    cmd,
                    icon,
                    tip,
                    cmd == Action::More && matches!(d.panel, Pane::More | Pane::Mcp) || active,
                    false,
                )
            } else {
                glyph(c, icon, b.mid(), 18., 0xbac6cd);
            }
            if icon == "sun" {
                rx -= 4.;
                c.fill(r(rx, y + if mini { 7. } else { 19. }, 1., 27.), RULE);
                rx -= 5.;
            }
        }
    }
    fn nav(&mut self, a: &App, d: &Page, b: R) {
        let c = self.c;
        let y = b.base() - 51.;
        let x = b.end() - 192.;
        if b.w >= 310.
            && d.s.space.is_none()
            && !d
                .s
                .src
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("pdf"))
        {
            let button = r(x - 94., y, 85., 36.);
            let hover = self.hit(
                button,
                Action::Spatial(crate::orbit::Command::Toggle),
                "切换二维图纸与三维环绕视口    F4",
            );
            c.rounded(
                button,
                6.,
                if hover { TOP_HOVER } else { 0xf01d2c3a },
                0x405362,
            );
            c.text(
                if d.orbit.active {
                    "二维   F4"
                } else {
                    "三维   F4"
                },
                button,
                12.5,
                if hover || !d.orbit.active {
                    MINT
                } else {
                    WHITE
                },
                true,
                1,
            );
        }
        c.rounded(r(x, y, 175., 36.), 6., 0xf01d2c3a, 0x405362);
        self.small(
            r(x + 4., y + 3., 31., 30.),
            Action::ZoomOut,
            "minus",
            "缩小",
            false,
            true,
        );
        let mut init = Cam::default();
        init.fit(d.s.focus, b.size(), 30.);
        let pct = 100. * d.cam.scale / init.scale;
        let label = if d.orbit.active {
            d.orbit
                .camera
                .preset()
                .map_or("自由", |v| v.title())
                .to_string()
        } else if pct > 9999. {
            format!("{:.1}k%", pct / 1000.)
        } else if pct < 10. {
            format!("{pct:.1}%")
        } else {
            format!("{pct:.0}%")
        };
        let btn = r(x + 36., y + 2., 62., 32.);
        let hover = self.hit(btn, Action::Initial, "恢复初始视图");
        c.center(&label, btn, 12., if hover { MINT } else { 0xebf3f5 });
        self.small(
            r(x + 99., y + 3., 31., 30.),
            Action::ZoomIn,
            "plus",
            "放大",
            false,
            true,
        );
        c.fill(r(x + 132., y + 10., 1., 16.), 0x415462);
        self.small(
            r(x + 138., y + 3., 32., 30.),
            Action::Fit,
            "fit",
            "显示全部可见内容   F",
            false,
            true,
        );
        if a.full {
            self.small(
                r(b.end() - 49., b.y + 14., 34., 34.),
                Action::ToggleFull,
                "fullscreen",
                "退出全屏   F11",
                true,
                true,
            )
        }
    }
    fn status(&mut self, d: &Page, b: R) {
        if d.orbit.active {
            self.spatial_status(d, b);
            return;
        }
        let c = self.c;
        let w = b.w;
        let y = b.y;
        c.fill(b, 0x1c2b38);
        let s = &d.s;
        let un = d.scale();
        let read = if s.missing > 0 {
            format!("{} 个代理待核", s.missing)
        } else if !s.issues.is_empty() {
            format!("读取提示  {}", s.issues.len())
        } else {
            format!("{} 条记录", pretty(s.raw))
        };
        let mut right = w - 10.;
        let width = c.string_width(&read, 12., false) + 17.;
        right -= width;
        let area = r(right, y, width, b.h);
        let hot = self.hit(area, Action::Issues, "查看图纸信息和解析提示");
        c.center(
            &read,
            area,
            12.,
            if !s.issues.is_empty() {
                0xffcd82
            } else if hot {
                MINT
            } else {
                0xc0d0dd
            },
        );
        right -= 5.;
        c.fill(r(right, y + 8., 1., b.h - 16.), 0x3f5362);
        let unit = if d.mm_override() {
            format!("已校准 · {}", un.unit())
        } else {
            un.unit().into()
        };
        let width = c.string_width(&unit, 12., true) + 21.;
        right -= width;
        let area = r(right, y, width, b.h);
        self.hit(area, Action::ToggleUnit, "切换毫米 / 米");
        c.text(&unit, area, 12., MINT, true, 1);
        right -= 70.;
        let sn = r(right, y + 3., 67., b.h - 6.);
        let h = self.hit(sn, Action::ToggleSnap, "对象吸附   F3");
        if d.snap || h {
            c.rounded(sn, 4., if d.snap { 0x254b43 } else { TOP_HOVER }, 0);
        }
        let ink = if d.snap { MINT } else { 0x91a4b4 };
        glyph(c, "snap", p(right + 16., y + b.h / 2.), 15., ink);
        c.left("吸附", r(right + 28., y, 38., b.h), 12., ink);
        right -= 12.;
        let coords = format!("X  {}      Y  {}", num(d.cursor.x), num(d.cursor.y));
        let width = (c.string_width(&coords, 11.5, false) + 14.).min(320.);
        c.right(&coords, r(right - width, y, width, b.h), 11.5, 0xb0c5d3);
        right -= width + 11.;
        let mode = d.tool.title();
        c.text(mode, r(13., y, 68., b.h), 12., MINT, true, 0);
        let x = 26. + c.string_width(mode, 12., true);
        c.fill(r(x, y + 9., 1., 13.), 0x516272);
        c.left(d.tips(), r(x + 12., y, right - x - 15., b.h), 12., 0xc8d6df);
    }
    fn empty(&mut self, b: R, loading: bool) {
        let c = self.c;
        c.fill(b, 0x111c27);
        let mid = b.mid() + p(0., -19.);
        for k in -8i32..=8 {
            for j in -4i32..=4 {
                let q = mid + p(k as f64 * 29., j as f64 * 29. - 61.);
                if k.abs_diff(0) > 3 || j.abs_diff(0) > 2 {
                    c.dot(q, 0.8, 0x304552);
                }
            }
        }
        let state = c.state();
        c.transform(mid + p(-77., -132.), 0., 1., 1.);
        let line = |pts: &[(f64, f64)], ink, w| {
            c.poly(
                &pts.iter().map(|&(x, y)| p(x, y)).collect::<Vec<_>>(),
                ink,
                w,
                false,
            )
        };
        c.fill(r(14., 9., 126., 91.), 0x192c39);
        c.frame(r(14., 9., 126., 91.), 0x598096, 1.);
        line(&[(25., 85.), (25., 25.), (77., 25.), (77., 49.)], MINT, 2.8);
        line(
            &[(90., 25.), (126., 25.), (126., 85.), (77., 85.), (77., 68.)],
            MINT,
            2.8,
        );
        line(&[(25., 60.), (44., 60.), (44., 85.), (62., 85.)], MINT, 2.8);
        line(&[(25., 85.), (34., 85.)], MINT, 2.8);
        line(
            &[(77., 49.), (97., 49.), (97., 62.), (126., 62.)],
            MINT,
            2.8,
        );
        line(&[(77., 49.), (59., 49.)], 0x79b6d8, 1.25);
        c.arc(p(77., 49.), 18., 90., 90., 0x79b6d8, 1.25);
        for x in [5., 147.] {
            line(&[(x, 9.), (x, 100.)], 0x496577, 1.);
            for y in [9., 100.] {
                line(&[(x - 4., y + 4.), (x + 4., y - 4.)], 0x608598, 1.);
            }
        }
        c.restore(state);
        if loading {
            return;
        }
        c.text(
            "拖入图纸，开始看图",
            r(mid.x - 232., mid.y - 5., 464., 46.),
            24.,
            WHITE,
            true,
            1,
        );
        c.center(
            "支持 DWG、DXF、矢量 PDF 和图阅分享包",
            r(mid.x - 227., mid.y + 42., 454., 29.),
            14.,
            0xa9bfce,
        );
        let btn = r(mid.x - 84., mid.y + 94., 168., 43.);
        let hot = self.hit(btn, Action::Open, "打开图纸   Ctrl+O");
        c.rounded(btn, 6., if hot { 0x9ef5d7 } else { MINT }, 0);
        glyph(c, "open", p(mid.x - 50., btn.mid().y), 20., 0x103a32);
        c.text(
            "打开图纸",
            r(mid.x - 33., btn.y, 92., btn.h),
            15.,
            0x103a32,
            true,
            1,
        );
        c.center(
            "Ctrl + O  打开     ·     F1  快捷键     ·     原图只读",
            r(mid.x - 254., mid.y + 148., 508., 24.),
            12.,
            0x8ca5b7,
        );
    }
}
pub fn draw(a: &mut App, c: &Canvas, base: &Canvas, cache: &mut Option<CacheKey>) -> Res<()> {
    let l = a.layout();
    let v = l.view;
    let mut ui = Ui {
        c,
        mouse: a.mouse,
        targets: vec![],
        max_scroll: 0,
        scrollbar: None,
    };
    if let Some(d) = a.doc() {
        let key = a.key();
        if *cache != key {
            base.clear(render::NIGHT);
            if d.orbit.active {
                crate::orbit_draw::draw(
                    base,
                    d,
                    v,
                    a.paper,
                    !a.original,
                    matches!(a.drag, Some(Drag::Orbit(_, _, _, true))),
                    true,
                );
            } else {
                render::base(base, d, v, a.paper, !a.original);
            }
            *cache = key;
        }
        c.copy(base);
        if d.orbit.active {
            ui.spatial_overlay(a, d, v);
        } else {
            let band = if let Some(Drag::Box(q)) = a.drag {
                let b = Bounds::new(q, a.mouse);
                Some(r(b.lo.x, b.lo.y, b.size().x, b.size().y))
            } else {
                None
            };
            render::overlay(c, d, v, a.paper, a.mouse, band);
            if d.s.items.is_empty() || d.visible == 0 {
                let (title, hint) = if d.s.items.is_empty() && d.s.model.has_geometry() {
                    (
                        "本图包含三维几何",
                        "按 F4 进入三维视口查看，或打开读取信息。",
                    )
                } else if d.s.items.is_empty() {
                    (
                        "没有可显示的模型空间图元",
                        "请打开读取信息，核对专业对象的显示缓存。",
                    )
                } else {
                    (
                        "所有图层已隐藏",
                        "在图层面板中恢复原图，或选择需要显示的图层。",
                    )
                };
                c.text(
                    title,
                    r(v.mid().x - 225., v.mid().y - 46., 450., 39.),
                    18.,
                    if a.paper { INK } else { WHITE },
                    true,
                    1,
                );
                c.center(hint, r(v.mid().x - 220., v.mid().y, 440., 30.), 13., MUTE);
            }
        }
        ui.nav(a, d, v);
        if !a.full {
            ui.header(a);
            ui.tools(a);
            ui.status(d, l.status);
            if a.sidebar {
                ui.sidebar(d, l.pane, a.paper, !a.original);
            }
        }
    } else {
        *cache = None;
        let b = r(0., HEADER, l.view.w, a.size.y - HEADER);
        ui.empty(b, a.busy.is_some());
        if a.busy.is_none() {
            ui.start_links(a, b)
        }
        ui.header(a);
        if a.show_tip && a.sidebar {
            ui.help_empty(r(b.end(), HEADER, l.pane.w, b.h))
        }
    }
    let notice = if let Some(n) = &a.busy {
        Some(format!("正在打开  {n}"))
    } else {
        a.notice.as_ref().map(|v| v.0.clone())
    };
    if let Some(msg) = notice {
        let max = (v.w - 50.).max(180.);
        let w = (c.string_width(&msg, 13., false) + 40.).clamp(120., max);
        let rect = r(v.mid().x - w / 2., v.y + 18., w, 38.);
        c.rounded(rect, 6., 0xf1243646, 0x4b6576);
        c.center(&msg, rect, 13., 0xf0fafb);
    }
    if let Some((action, t)) = a.last_hover
        && t.elapsed().as_millis() > 490
        && a.drag.is_none()
        && a.prompt.is_none()
        && let Some(tgt) = ui
            .targets
            .iter()
            .rev()
            .find(|t| t.action == action && t.contains(a.mouse))
        && !tgt.tip.is_empty()
    {
        let width = (c.string_width(&tgt.tip, 12., false) + 22.).min(a.size.x - 10.);
        let x = (a.mouse.x + 9.).min(a.size.x - width - 5.).max(3.);
        let y = if a.mouse.y + 58. > a.size.y {
            a.mouse.y - 36.
        } else {
            a.mouse.y + 21.
        };
        let b = r(x, y, width, 27.);
        c.rounded(b, 4., 0x283a48, 0x506471);
        c.center(&tgt.tip, b, 12., WHITE);
    }
    if a.prompt.is_some() {
        ui.prompt(a);
    }
    a.targets = ui.targets;
    a.max_scroll = ui.max_scroll;
    a.scrollbar = ui.scrollbar;
    Ok(())
}
