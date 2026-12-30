use crate::{app::*, draw::*, geo::*, measure::*, page::*, ui::*};
impl Ui<'_> {
    pub fn history(&mut self, d: &Page, b: R, y: f64) {
        let c = self.c;
        let x = b.x + 14.;
        let w = b.w - 28.;
        let records = &d.journal.doc.marks;
        c.text(
            &format!("测量与标注  {}", records.len()),
            r(x, y, w - 86., 30.),
            14.,
            INK,
            true,
            0,
        );
        self.small(
            r(b.end() - 78., y, 29., 29.),
            Action::Save,
            "save",
            "保存至独立标注文件   Ctrl+S",
            false,
            false,
        );
        self.small(
            r(b.end() - 42., y, 29., 29.),
            Action::LoadNotes,
            "open",
            "载入本图标注",
            false,
            false,
        );
        let y = y + 38.;
        c.left("标记颜色", r(x, y, 75., 26.), 12., SOFT);
        for (i, &ink) in COLORS.iter().enumerate() {
            let pt = p(x + 83. + i as f64 * 29., y + 13.);
            let h = self.hit(
                r(pt.x - 12., pt.y - 13., 24., 26.),
                Action::Color(ink),
                "用于下一个标记",
            );
            if h || ink == d.color {
                c.ring(pt, 10., if h { INK } else { SOFT }, 1.25);
            }
            c.dot(pt, 7.3, ink);
        }
        c.fill(r(x, y + 36., w, 1.), RULE);
        let scale = d.scale();
        let (mut len, mut area, mut count) = (0., 0., 0usize);
        for m in records {
            match m.tool {
                Tool::Distance | Tool::Length | Tool::Perpendicular => len += m.values().0,
                Tool::Area => area += m.values().1,
                Tool::Count => count += 1,
                _ => {}
            }
        }
        let y = y + 48.;
        if records.is_empty() {
            c.text(
                "选择工具后，在图上依次取点。",
                r(x, y, w, 28.),
                12.5,
                INK,
                true,
                0,
            );
            let lines = [
                ("测距", "依次点起点、终点"),
                ("连续 / 面积", "右键或 Enter 完成"),
                ("沿弧测量", "按 Ctrl 单击轮廓"),
                ("三点夹角", "第二点为顶点"),
                ("垂距", "先选点，再点直线"),
                ("量图元", "点整段或闭合轮廓"),
                ("正交", "按住 Shift"),
                ("暂停吸附", "按住 Alt"),
                ("撤回一点", "Backspace"),
            ];
            for (i, (key, val)) in lines.iter().enumerate() {
                let y = y + 37. + i as f64 * 29.;
                c.left(key, r(x, y, 79., 26.), 12., SOFT);
                c.left(val, r(x + 82., y, w - 82., 26.), 12.2, INK);
            }
            self.button(
                r(x, y + 317., 109., 32.),
                Action::Tool(Tool::Calibrate),
                "校准比例",
                "输入一段已知的实际长度",
                true,
            );
            if d.mm_override() {
                self.button(
                    r(x + 115., y + 317., 98., 32.),
                    Action::ResetScale,
                    "恢复比例",
                    "还原图纸原始比例",
                    false,
                );
            }
            return;
        }
        c.rounded(r(x, y, w, 82.), 5., 0xeaf1f3, 0);
        for (i, (k, v)) in [
            ("长度合计", scale.length(len)),
            ("面积合计", scale.area(area)),
            ("计数合计", format!("{count} 个")),
        ]
        .iter()
        .enumerate()
        {
            let line = y + 4. + i as f64 * 24.;
            c.left(k, r(x + 8., line, 65., 25.), 11.8, SOFT);
            c.text(v, r(x + 76., line, w - 85., 25.), 12.4, INK, true, 2);
        }
        let y = y + 92.;
        self.button(
            r(x, y, w * 0.39, 30.),
            Action::Csv,
            "导出 CSV",
            "导出全部标记与原始坐标   Ctrl+E",
            true,
        );
        self.button(
            r(x + w * 0.4, y, w * 0.37, 30.),
            Action::CopyAll,
            "复制全部",
            "复制为表格",
            false,
        );
        self.button(
            r(x + w * 0.78, y, w * 0.22, 30.),
            Action::Clear,
            "清空",
            "清空标记，可撤销",
            false,
        );
        let top = y + 42.;
        let slots = (((b.base() - top - 5.) / 93.).floor() as usize).max(1);
        self.max_scroll = records.len().saturating_sub(slots);
        let start = d.offset.min(self.max_scroll);
        if self.max_scroll > 0 {
            let height = (b.base() - top - 7.).max(35.);
            let h = (height * slots as f64 / records.len() as f64).max(20.);
            c.rounded(
                r(
                    b.end() - 6.,
                    top + (height - h) * start as f64 / self.max_scroll as f64,
                    3.7,
                    h,
                ),
                1.8,
                0xa5b7c2,
                0,
            );
            self.scrollbar = Some(r(b.end() - 10., top, 10., height - h));
        }
        for n in 0..slots.min(records.len() - start) {
            let i = records.len() - 1 - start - n;
            let m = &records[i];
            let y = top + n as f64 * 93.;
            let row = r(x - 4., y, w + 7., 88.);
            let hover = self.hit(row, Action::Record(i), "定位这条标注");
            if hover || d.highlighted == Some(i) {
                c.rounded(row, 5., if hover { 0xeaf3f4 } else { WHITE }, 0xdce5e9);
            } else {
                c.fill(r(x, y, w, 1.), RULE);
            }
            c.dot(p(x + 9., y + 17.), 4., m.color);
            c.left(
                &format!(
                    "{:02}  {}  ·  {}{}",
                    i + 1,
                    m.tool.title(),
                    m.category(),
                    if d.shown_mark(m) { "" } else { "  隐藏" }
                ),
                r(x + 18., y + 3., w - 82., 27.),
                12.,
                SOFT,
            );
            self.small(
                r(x + w - 56., y + 4., 25., 25.),
                Action::Copy(i),
                "copy",
                "复制测量值",
                false,
                false,
            );
            self.small(
                r(x + w - 27., y + 4., 25., 25.),
                Action::Remove(i),
                "x",
                "移除这一条，可撤销",
                false,
                false,
            );
            c.text(
                &m.result(scale),
                r(x + 2., y + 29., w - 5., 29.),
                16.4,
                0x193e47,
                true,
                0,
            );
            c.left(
                &m.description(scale),
                r(x + 2., y + 57., w - 4., 23.),
                11.5,
                SOFT,
            );
        }
    }
}
