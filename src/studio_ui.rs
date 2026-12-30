use crate::{app::*, draw::*, geo::*, menus, page::*, studio::*, ui::*};
impl Ui<'_> {
    pub fn category_bar(&mut self, app: &App, y: f64) {
        let c = self.c;
        let w = app.size.x;
        c.fill(r(0., y, w, 32.), 0xf3f6f8);
        c.fill(r(0., y + 31., w, 1.), RULE);
        let tight = w < 980.;
        let slot = ((w - 136.) / 10.).clamp(52., 71.);
        let mut x = 9.;
        for (idx, &label) in menus::CATEGORIES.iter().enumerate() {
            let b = r(x, y + 3., slot - 2., 25.);
            let hover = self.hit(b, Action::Menu(idx), &format!("{label}工具"));
            if hover {
                c.rounded(b, 4., 0xdce7ed, 0)
            }
            let ink = if hover { ACCENT } else { INK };
            c.text(
                label,
                r(x + 2., y + 2., slot - 16., 26.),
                12.6,
                ink,
                hover,
                1,
            );
            let q = p(x + slot - 13., y + 15.);
            c.poly(
                &[q + p(-3., -1.), q + p(0., 2.), q + p(3., -1.)],
                SOFT,
                1.2,
                false,
            );
            x += slot;
        }
        if let Some(d) = app.doc() {
            let active = !d.orbit.active && d.studio.region.is_some();
            let label = if active {
                "清除选区"
            } else if !d.orbit.active && d.studio.compare.is_some() {
                "切换差异"
            } else {
                "MCP 接入"
            };
            let action = if active {
                Action::Do(Cmd::ClearRegion)
            } else if !d.orbit.active && d.studio.compare.is_some() {
                Action::Do(Cmd::DiffMode)
            } else {
                Action::Pane(Pane::Mcp)
            };
            let b = r(w - 94., y + 3., 82., 25.);
            if b.x > x {
                let hover = self.hit(b, action, label);
                if hover || active {
                    c.rounded(b, 4., TINT, 0)
                }
                c.text(label, b, 12., ACCENT, true, 1);
            }
            if !tight && x + 135. < b.x && !d.orbit.active {
                let name = if d.studio.group.is_empty() {
                    "未分类"
                } else {
                    &d.studio.group
                };
                let caption = format!("标注  ·  {}", name);
                let b = r((b.x - 146.).max(x), y + 3., 137., 24.);
                self.hit(b, Action::Do(Cmd::ManageGroups), "切换标注分类");
                c.right(&caption, b, 11.8, SOFT);
            }
        }
    }
    pub fn report_panel(&mut self, d: &Page, b: R, y: f64) {
        let c = self.c;
        let data = &d.studio.report;
        let x = b.x + 14.;
        let w = b.w - 28.;
        let head = if data.title.is_empty() {
            "分析结果"
        } else {
            &data.title
        };
        self.title(b, y, head);
        let sub = r(x, y + 32., w, 25.);
        c.left(&data.subtitle, sub, 11.8, SOFT);
        self.hit(sub, Action::Do(Cmd::Report), &data.subtitle);
        let mut top = y + 65.;
        if !data.sheets.is_empty() {
            let bw = (w - 8.) / 2.;
            self.button(
                r(x, top, bw, 30.),
                Action::Do(Cmd::CopyReport),
                "复制结果",
                "复制为制表符分隔的表格",
                false,
            );
            self.button(
                r(x + bw + 8., top, bw, 30.),
                Action::Do(Cmd::ExportXlsx),
                "导出 Excel",
                "导出数据、单位和来源",
                true,
            );
            top += 40.;
        }
        c.fill(r(x, top, w, 1.), RULE);
        top += 6.;
        if data.rows.is_empty() {
            c.center("没有匹配的记录", r(x, top + 4., w, 32.), 12.5, SOFT);
            return;
        }
        let rows = self.scroll(d, b, top, b.base() - 8., 51., data.rows.len());
        for (j, idx) in rows.enumerate() {
            let row = &data.rows[idx];
            let box1 = r(x - 5., top + j as f64 * 51., w + 10., 49.);
            let hot = self.hit(
                box1,
                Action::Do(Cmd::LocateRow(idx)),
                &format!("{}  {}", row.title, row.hint),
            );
            let selected = match row.jump {
                Jump::Shape(i) => d.sel == Some(i),
                Jump::Record(i) => d.highlighted == Some(i),
                _ => false,
            };
            if hot || selected {
                c.rounded(box1, 5., if selected { TINT } else { RULE }, 0)
            }
            let left = if row.color != 0 {
                c.rounded(r(x, box1.y + 9., 4., 30.), 2., row.color, 0);
                x + 11.
            } else {
                x + 2.
            };
            c.text(
                &row.title,
                r(left, box1.y + 1., box1.end() - left - 6., 24.),
                12.7,
                if selected { ACCENT } else { INK },
                true,
                0,
            );
            c.left(
                &row.hint,
                r(left, box1.y + 24., box1.end() - left - 6., 22.),
                11.7,
                SOFT,
            );
        }
    }
    pub fn start_links(&mut self, a: &App, b: R) {
        let c = self.c;
        let y = b.mid().y + 164.;
        if y + 35. > b.base() {
            return;
        }
        let total = if a.latest.is_empty() { 204. } else { 330. };
        let mut x = b.mid().x - total / 2.;
        for (title, op, width) in [
            ("最近图纸", Cmd::RecentMenu, 124.),
            ("矢量 PDF", Cmd::OpenPdf, 106.),
            ("关于图阅", Cmd::Info, 98.),
        ] {
            if op == Cmd::RecentMenu && a.latest.is_empty() {
                continue;
            }
            let button = r(x, y, width - 4., 28.);
            let over = self.hit(button, Action::Do(op), title);
            if over {
                c.rounded(button, 4., 0x253b4c, 0)
            }
            c.center(title, button, 12.5, if over { MINT } else { 0xb6cad9 });
            x += width;
        }
    }
}
