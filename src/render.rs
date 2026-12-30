use crate::{draw::*, geo::*, measure::*, page::*, scene::*};
use std::collections::BTreeMap;
pub const NIGHT: u32 = 0x111a24;
pub const PAPER: u32 = 0xfafbf9;
pub fn contrast(c: u32, paper: bool) -> u32 {
    if c == 0xffffff || c == 0 {
        return if paper { 0x29313a } else { 0xd7e3ed };
    }
    let (rd, g, b) = ((c >> 16) & 255, (c >> 8) & 255, c & 255);
    let y = (rd * 3 + g * 6 + b) / 10;
    if paper && y > 145 {
        return ((rd * 57 / 100) << 16) | ((g * 57 / 100) << 8) | (b * 57 / 100);
    }
    if !paper && y < 74 {
        return (((rd + 72).min(255)) << 16) | (((g + 80).min(255)) << 8) | (b + 84).min(255);
    }
    c
}
pub fn layer_ink(name: &str, base: u32, paper: bool, plain: bool) -> u32 {
    if !plain {
        return contrast(base, paper);
    }
    let u = name.to_uppercase();
    let has = |keys: &[&str]| keys.iter().any(|key| u.contains(key));
    if has(&["WALL-CONC", "墙柱"]) {
        if paper { 0x2b3952 } else { 0xb3bfec }
    } else if has(&["A-DOOR", "门扇"]) {
        if paper { 0x9d5518 } else { 0xffbc70 }
    } else if has(&["A-DIM"]) {
        if paper { 0xa25e64 } else { 0xa7626c }
    } else if has(&["A-FLOR", "SYMB-NAME"]) {
        if paper { 0x007368 } else { 0x83dacc }
    } else if has(&["WALL", "墙", "COLU", "柱", "轴墙"]) {
        if paper { 0x1a2836 } else { 0xe1e9ee }
    } else if has(&["GRID", "轴网", "AXIS", "轴线"]) {
        if paper { 0xc47b79 } else { 0xb26f79 }
    } else if has(&["DIMS", "DIM-", "尺寸", "标注", "DIM_"]) {
        if paper { 0x3d7a79 } else { 0x70bdb7 }
    } else if has(&["DOOR", "窗", "门", "WIND", "玻璃"]) {
        if paper { 0x0c777d } else { 0x58bdb9 }
    } else if has(&["FURN", "家具", "装修", "设备"]) {
        if paper { 0x627c8f } else { 0x92a9bc }
    } else if has(&["ANNO", "TEXT", "文字"]) {
        if paper { 0x735421 } else { 0xe3c18a }
    } else if has(&["HATH", "HATCH", "填充", "图案"]) {
        if paper { 0x9ba6af } else { 0x62727e }
    } else {
        if !paper {
            match base {
                0xff0000 => return 0xe77a79,
                0x00ff00 => return 0x62cfa8,
                0x0000ff => return 0x7094e0,
                0xffff00 => return 0xe2c46d,
                0x00ffff => return 0x71c2d4,
                0xff00ff => return 0xca87d0,
                _ => {}
            }
        }
        let v = contrast(base, paper);
        if v == 0xd7e3ed || v == 0x29313a {
            return v;
        }
        let wash = |x: u32| {
            if paper {
                x * 77 / 100 + 16
            } else {
                x * 66 / 100 + 72
            }
        };
        (wash((v >> 16) & 255) << 16) | (wash((v >> 8) & 255) << 8) | wash(v & 255)
    }
}
fn path(t: &Track, cam: Cam, mid: Pt) -> Vec<Pt> {
    if t.knots.len() == 2 && !t.closed && t.knots[0].bulge == 0. {
        return vec![
            cam.screen(t.knots[0].pt, mid),
            cam.screen(t.knots[1].pt, mid),
        ];
    }
    flatten(&t.knots, t.closed, 0.23 / cam.scale)
        .iter()
        .map(|&q| cam.screen(q, mid))
        .collect()
}
pub fn base(c: &Canvas, d: &Page, a: R, paper: bool, plain: bool) {
    base_mode(c, d, a, paper, plain, false)
}
pub fn base_mode(c: &Canvas, d: &Page, a: R, paper: bool, plain: bool, labels_only: bool) {
    let state = c.state();
    c.clip(a);
    c.fill(
        a,
        if labels_only {
            0xffffff
        } else if paper {
            PAPER
        } else {
            NIGHT
        },
    );
    let mid = a.mid();
    let cam = d.cam;
    let range = d.s.range(cam.visible(mid, a.size()).grow(5. / cam.scale));
    let layers =
        d.s.layers
            .iter()
            .map(|l| layer_ink(l.short(), l.color, paper, plain))
            .collect::<Vec<_>>();
    let mut batches = BTreeMap::<u32, Vec<Vec<Pt>>>::new();
    let mut labels = Vec::new();
    if !labels_only {
        for &i in &range {
            let it = &d.s.items[i];
            if it.raster.is_some() && shape_ink(d, i, 0xffffff, paper).is_some() {
                it.draw_picture(c, cam, mid)
            }
        }
    }
    for i in range {
        let it = &d.s.items[i];
        if it.raster.is_some() {
            continue;
        }
        let ink = if plain {
            layers[it.meta.layer]
        } else {
            contrast(it.meta.color, paper)
        };
        let Some(ink) = shape_ink(d, i, ink, paper) else {
            continue;
        };
        if let Some(l) = &it.label {
            labels.push((l, ink));
        }
        if labels_only || it.paths.is_empty() {
            continue;
        }
        if it.kind == "POINT" {
            let pt = cam.screen(it.paths[0].knots[0].pt, mid);
            if a.inside(pt) {
                c.dot(pt, 1.15, ink)
            }
            continue;
        }
        if it.bounds.span() * cam.scale < 0.26 {
            continue;
        }
        if d.studio.widths && it.stroke * cam.scale > 1. && it.kind != "HATCH" {
            for t in &it.paths {
                c.poly(
                    &path(t, cam, mid),
                    ink,
                    (it.stroke * cam.scale).min(400.),
                    false,
                )
            }
            continue;
        }
        if it.filled || it.kind == "HATCH" {
            let lines = it
                .paths
                .iter()
                .map(|t| path(t, cam, mid))
                .collect::<Vec<_>>();
            let hatch = it
                .hatch
                .map(|(angle, step)| (-angle - cam.angle, step * cam.scale, ink | 0x85000000));
            c.path(
                &lines,
                if it.filled { Some(ink) } else { None },
                Some((
                    if it.kind == "HATCH" {
                        ink | 0x96000000
                    } else {
                        ink
                    },
                    0.82,
                )),
                hatch,
            );
        } else {
            let group = batches.entry(ink).or_default();
            for t in &it.paths {
                if t.knots.len() > 1 {
                    group.push(path(t, cam, mid));
                }
            }
            if group.len() > 3000 {
                c.path(group, None, Some((ink, 0.85)), None);
                group.clear();
            }
        }
    }
    for (ink, group) in &batches {
        if !group.is_empty() {
            c.path(group, None, Some((*ink, 0.85)), None);
        }
    }
    if let Some(diff) = &d.studio.compare
        && diff.mode != 2
    {
        let view = cam.visible(mid, a.size());
        for it in diff.removed.iter().filter(|s| s.bounds.touches(view)) {
            let ink = if paper { 0xc63335 } else { 0xff7169 };
            if let Some(l) = &it.label {
                labels.push((l, ink))
            }
            if !labels_only {
                for t in &it.paths {
                    c.poly(&path(t, cam, mid), ink, 1.65, false)
                }
            }
        }
    }
    for (l, ink) in labels {
        let h = l.size * cam.scale;
        if !(2.15..=700.).contains(&h) || l.value.is_empty() {
            continue;
        }
        c.text_family(if d.studio.font.is_empty() {
            &l.family
        } else {
            &d.studio.font
        });
        let at = cam.screen(l.origin, mid);
        let saved = c.state();
        c.transform(at, -l.angle - cam.angle, l.width, 1.);
        let count = l.value.lines().count().max(1) as f64;
        let lh = h * 1.38;
        let mut y = -(1. - l.valign as f64 * 0.5) * count * lh;
        for line in l.value.lines().take(250) {
            let w = c.string_width(line, h * 1.09, false).max(h) + 2.;
            c.text(
                line,
                r(-w * l.align as f64 * 0.5, y, w, lh + 1.),
                h * 1.09,
                ink,
                false,
                0,
            );
            y += lh;
        }
        c.restore(saved);
    }
    c.text_family("");
    c.restore(state);
}
pub fn bubble(c: &Canvas, label: &str, at: Pt, view: R, ink: u32, small: bool) {
    let size = if small { 11.5 } else { 13. };
    let w = (c.string_width(label, size, true) + 14.).clamp(24., (view.w - 12.).max(24.));
    let h = if small { 22. } else { 26. };
    let x = (at.x - w / 2.).clamp(view.x + 6., (view.end() - w - 6.).max(view.x + 6.));
    let y = (at.y - h / 2.).clamp(view.y + 6., (view.base() - h - 6.).max(view.y + 6.));
    c.rounded(r(x, y, w, h), 4., 0xf31b2733, ink | 0x90000000);
    c.text(label, r(x + 2., y - 0.5, w - 4., h), size, ink, true, 1);
}
fn draw_mark(c: &Canvas, d: &Page, m: &Mark, a: R, preview: bool, focus: bool) {
    if m.nodes.is_empty() {
        return;
    }
    let coord = |pt: Pt| d.cam.screen(pt, a.mid());
    let first = coord(m.nodes[0].pt);
    let last = coord(m.nodes.last().unwrap().pt);
    let ink = m.color;
    let width = (if focus { 2.2 } else { 1.75 }) * m.size.sqrt();
    let mut at = (first + last) * 0.5 + p(0., -18.);
    match m.tool {
        Tool::Pick => {
            let mut pts = m.nodes.iter().map(|k| coord(k.pt)).collect::<Vec<_>>();
            if matches!(
                d.studio.picking,
                Some(crate::studio::Cmd::Region | crate::studio::Cmd::DrawRect)
            ) && m.nodes.len() == 2
            {
                let lo = m.nodes[0].pt;
                let hi = m.nodes[1].pt;
                pts = vec![
                    first,
                    coord(p(hi.x, lo.y)),
                    last,
                    coord(p(lo.x, hi.y)),
                    first,
                ];
            } else if matches!(d.studio.picking, Some(crate::studio::Cmd::DrawCircle))
                && m.nodes.len() == 2
            {
                c.ring(first, first.dist(last), ink, width);
            }
            c.poly(&pts, ink, width, true);
            for pt in pts {
                c.dot(pt, 2.4, ink)
            }
            return;
        }
        Tool::Photo => {
            draw_photo(c, m, first, a);
            return;
        }
        Tool::Sketch => {
            let ps = m.nodes.iter().map(|n| coord(n.pt)).collect::<Vec<_>>();
            c.poly(&ps, ink, width, preview);
            return;
        }
        Tool::Ellipse | Tool::Cloud => {
            let b = Bounds::new(m.nodes[0].pt, m.nodes.last().unwrap().pt);
            let mut pts = Vec::new();
            let ctr = b.center();
            let half = b.size() * 0.5;
            if m.tool == Tool::Ellipse {
                for i in 0..=120 {
                    let t = i as f64 * std::f64::consts::TAU / 120.;
                    pts.push(coord(ctr + p(half.x * t.cos(), half.y * t.sin())));
                }
            } else {
                let v = [b.lo, p(b.hi.x, b.lo.y), b.hi, p(b.lo.x, b.hi.y), b.lo];
                for pair in v.windows(2) {
                    let (a, b) = (coord(pair[0]), coord(pair[1]));
                    let n = (a.dist(b) / 15.).round().clamp(1., 512.) as usize;
                    let delta = (b - a) / n as f64;
                    for i in 0..n {
                        for k in 0..=10 {
                            let t = k as f64 / 10.;
                            let pt = a
                                + delta * (i as f64 + t)
                                + delta.perp() * (0.31 * (std::f64::consts::PI * t).sin());
                            pts.push(pt)
                        }
                    }
                }
            }
            c.poly(&pts, ink, width, preview);
            return;
        }
        Tool::Count => {
            if a.inside(first) {
                c.dot(first, 12.5 * m.size, ink);
                c.ring(first, 12.5 * m.size, 0x142331, 1.2);
                c.text(
                    &m.text,
                    r(
                        first.x - 16. * m.size,
                        first.y - 11. * m.size,
                        32. * m.size,
                        22. * m.size,
                    ),
                    12. * m.size,
                    0x11202c,
                    true,
                    1,
                );
            }
            return;
        }
        Tool::Note => {
            if first.x < a.end()
                && first.x > a.x - 220.
                && first.y > a.y - 30.
                && first.y < a.base()
            {
                c.dot(first, 3.5, ink);
                c.line(first, first + p(13., -13.), ink, 1.5);
                let w = m
                    .text
                    .lines()
                    .map(|line| c.string_width(line, 13. * m.size, true))
                    .fold(0., f64::max);
                sized_text(c, &m.text, first + p(20. + w / 2., -21.), a, ink, m.size);
            }
            return;
        }
        Tool::Rect => {
            let b = Bounds::new(m.nodes[0].pt, m.nodes.last().unwrap().pt);
            let v = [b.lo, p(b.hi.x, b.lo.y), b.hi, p(b.lo.x, b.hi.y), b.lo].map(coord);
            c.polygon(&v, ink | 0x16000000);
            c.poly(&v, ink, width, false);
            return;
        }
        Tool::Arrow | Tool::Leader => {
            if m.tool == Tool::Leader && a.inside(last) {
                sized_text(c, &m.text, last + p(0., -14. * m.size), a, ink, m.size)
            }
            c.line(first, last, ink, width);
            let dir = (last - first).unit();
            let size = first.dist(last).min(16.);
            c.polygon(
                &[
                    first,
                    first + (dir + dir.perp() * 0.36) * size,
                    first + (dir - dir.perp() * 0.36) * size,
                ],
                ink,
            );
            return;
        }
        Tool::Line => {
            c.poly(&[first, last], ink, 1.35, true);
            return;
        }
        _ => {}
    }
    let mut ps = flatten(
        &m.nodes,
        m.closed() && m.nodes.len() >= 2,
        0.2 / d.cam.scale,
    );
    for pt in &mut ps {
        *pt = coord(*pt);
    }
    if m.closed() && ps.len() > 2 {
        let mut rings = vec![ps.clone()];
        for hole in &m.holes {
            let pts = flatten(hole, true, 0.2 / d.cam.scale)
                .into_iter()
                .map(coord)
                .collect::<Vec<_>>();
            c.poly(&pts, ink, width, preview);
            rings.push(pts)
        }
        c.path(&rings, Some(ink | 0x30000000), None, None);
        at = coord(m.bounds().center());
    }
    c.poly(&ps, ink, width, preview);
    for n in &m.nodes {
        let pt = coord(n.pt);
        if a.inside(pt) {
            c.dot(pt, 3.6, NIGHT);
            c.ring(pt, 3.6, ink, 1.4);
        }
    }
    if m.nodes.len() < 2 {
        return;
    }
    if m.tool == Tool::Angle && m.nodes.len() == 3 {
        let vertex = coord(m.nodes[1].pt);
        let x = first - vertex;
        let y = last - vertex;
        let radius = x.len().min(y.len()).min(95.) * 0.45;
        let sweep = x.cross(y).atan2(x.dot(y));
        c.arc(
            vertex,
            radius,
            x.angle().to_degrees(),
            sweep.to_degrees(),
            ink,
            1.5,
        );
        at = vertex + Pt::polar(x.angle() + sweep / 2., radius + 26.);
    } else if m.tool == Tool::Length {
        at = if m.nodes.len() == 2 && m.nodes[0].bulge != 0. {
            ps[ps.len() / 2] + p(0., -17.)
        } else {
            last + p(0., -20.)
        };
    }
    if preview && m.tool != Tool::Angle {
        at = last + p(0., 34.);
    }
    if !preview && let Some(anchor) = m.result_at {
        let old = at;
        at = coord(anchor);
        if old.dist(at) > 16. {
            c.line(old, at, ink, 1.);
        }
    }
    if !preview && !a.inside(at) {
        return;
    }
    let mut title = m.result(d.scale());
    if preview && m.tool == Tool::Distance {
        let delta = m.delta() * d.scale().factor();
        title.push_str(&format!("    ΔX {}    ΔY {}", num(delta.x), num(delta.y)))
    }
    if !m.text.is_empty() && m.tool != Tool::Note {
        title.push_str("  ");
        title.push_str(&m.text)
    }
    sized_text(c, &title, at, a, ink, m.size)
}
pub fn overlay(c: &Canvas, d: &Page, a: R, paper: bool, mouse: Pt, select_box: Option<R>) {
    let state = c.state();
    c.clip(a);
    let mid = a.mid();
    let cam = d.cam;
    let hot = if paper { 0x078f82 } else { 0x58f1d3 };
    let picked = d.nearest.map(|h| h.item).or(d.sel);
    if let Some(i) = picked
        && let Some(it) = d.s.items.get(i)
        && it.visible(&d.s.layers)
    {
        for t in &it.paths {
            c.poly(&path(t, cam, mid), hot, 2.2, false)
        }
        if it.label.is_some() {
            let lo = it.bounds.lo;
            let hi = it.bounds.hi;
            c.poly(
                &[lo, p(hi.x, lo.y), hi, p(lo.x, hi.y), lo].map(|q| cam.screen(q, mid)),
                hot,
                1.3,
                false,
            );
        }
        for (name, q) in it.anchors.iter().take(100) {
            if matches!(name.as_str(), "端点" | "圆心" | "点" | "插入点") {
                let pt = cam.screen(*q, mid);
                c.dot(pt, 3.2, NIGHT);
                c.ring(pt, 3.2, hot, 1.45);
            }
        }
    }
    review_overlays(c, d, a, paper);
    notes(c, d, a, true);
    if !d.pending.is_empty() && a.inside(mouse) {
        let mut k = d.pending.clone();
        if k.last().unwrap().pt.dist(d.cursor) > 1e-10 && d.snap_hint != "闭合" {
            k.push(d.cursor.into())
        }
        draw_mark(c, d, &Mark::new(d.tool, k, d.color), a, true, true);
    }
    if a.inside(mouse) && !d.snap_hint.is_empty() {
        let q = cam.screen(d.cursor, mid);
        c.frame(r(q.x - 5., q.y - 5., 10., 10.), hot, 1.8);
        bubble(c, &d.snap_hint, q + p(41., -25.), a, 0x72efd5, true);
    }
    if let Some(b) = select_box {
        c.fill(b, 0x3040cfb3);
        c.frame(b, hot, 1.35);
    }
    let u = d.scale();
    let max = 110. / cam.scale * u.factor();
    let base = 10f64.powf(max.log10().floor());
    let tick = base
        * if max / base >= 5. {
            5.
        } else if max / base >= 2. {
            2.
        } else {
            1.
        };
    let w = tick / u.factor() * cam.scale;
    let x = a.x + 22.;
    let y = a.base() - 22.;
    let tone = if paper { 0x394958 } else { 0xc2d0dc };
    let label = if u.mm.is_some() && !u.metres && tick >= 1000. {
        format!("{} m", num(tick / 1000.))
    } else if tick < 0.001 {
        format!("{tick:.1e} {}", u.unit())
    } else {
        format!("{} {}", num(tick), u.unit())
    };
    c.rounded(
        r(
            x - 9.,
            y - 25.,
            w.max(c.string_width(&label, 11., false)) + 18.,
            33.,
        ),
        3.,
        if paper { 0xeafafbf9 } else { 0xda111a24 },
        0,
    );
    c.line(p(x, y), p(x + w, y), tone, 1.2);
    for dx in [0., w / 2., w] {
        c.line(p(x + dx, y), p(x + dx, y - 5.), tone, 1.2);
    }
    c.left(&label, r(x - 2., y - 24., 125., 18.), 11.5, tone);
    c.restore(state);
}

pub fn shape_ink(d: &Page, i: usize, ink: u32, paper: bool) -> Option<u32> {
    if let Some(diff) = &d.studio.compare {
        if diff.added.contains(&i) {
            return (diff.mode != 3).then_some(if paper { 0x008557 } else { 0x3be4a0 });
        }
        if diff.mode != 0 {
            return None;
        }
        return Some(if paper { 0xb5bdc7 } else { 0x506174 });
    }
    if d.studio.gray {
        let lum = (((ink >> 16) & 255) * 30 + ((ink >> 8) & 255) * 59 + (ink & 255) * 11) / 100;
        let grey = if paper { lum.min(155) } else { lum.max(105) };
        return Some(grey * 0x010101);
    }
    Some(ink)
}
pub fn notes(c: &Canvas, d: &Page, a: R, focus: bool) {
    for (i, m) in d.journal.doc.marks.iter().enumerate() {
        if d.shown_mark(m) {
            draw_mark(c, d, m, a, false, focus && d.highlighted == Some(i))
        }
    }
}
fn review_overlays(c: &Canvas, d: &Page, a: R, paper: bool) {
    let cam = d.cam;
    let mid = a.mid();
    let ink = if paper { 0x07685c } else { 0x6cecd3 };
    if let Some(area) = &d.studio.region {
        let mut ps = area
            .points
            .iter()
            .map(|&q| cam.screen(q, mid))
            .collect::<Vec<_>>();
        ps.push(ps[0]);
        c.polygon(&ps, ink | 0x11000000);
        c.poly(&ps, ink, 1.7, true);
    }
    for (i, &q) in d.studio.registration.iter().enumerate() {
        let at = cam.screen(q, mid);
        if a.inside(at) {
            c.ring(at, 8., 0xffb443, 2.);
            bubble(
                c,
                &format!("基准 {}", i + 1),
                at + p(0., -22.),
                a,
                0xffb443,
                true,
            )
        }
    }
    if let Some(origin) = d.studio.origin {
        let at = cam.screen(origin, mid);
        if a.inside(at) {
            c.ring(at, 6., ink, 1.8);
            c.dot(at, 1.8, ink)
        }
    }
    let visible = cam.visible(mid, a.size());
    for &i in d.studio.matches.iter().take(20_000) {
        if let Some(s) = d.s.items.get(i)
            && s.bounds.touches(visible)
            && s.visible(&d.s.layers)
        {
            let lo = s.bounds.lo;
            let hi = s.bounds.hi;
            let ps = [lo, p(hi.x, lo.y), hi, p(lo.x, hi.y), lo].map(|v| cam.screen(v, mid));
            if s.bounds.span() * cam.scale > 5. {
                c.poly(&ps, ink, 1.15, true)
            } else {
                c.ring(cam.screen(s.bounds.center(), mid), 3., ink, 1.3)
            }
        }
    }
    let label = if let Some(diff) = &d.studio.compare {
        Some(diff.legend())
    } else if !d.studio.matches.is_empty() {
        Some(format!(
            "已标出 {} 项    ·    选区菜单可清除",
            d.studio.matches.len().min(20_000)
        ))
    } else if d.studio.region.is_some() {
        Some("已限定选区    ·    Esc 清除".to_string())
    } else if d.studio.editor.dirty() {
        Some("二维工作副本    ·    请另存图纸".to_string())
    } else {
        None
    };
    if let Some(label) = label {
        let w = c.string_width(&label, 11.5, true);
        bubble(c, &label, p(a.x + 22. + w / 2., a.y + 24.), a, ink, true);
    }
}
fn sized_text(c: &Canvas, text: &str, pos: Pt, view: R, ink: u32, factor: f64) {
    if text.is_empty() {
        return;
    }
    let size = 12.5 * factor.clamp(0.5, 4.);
    let lines = text.lines().collect::<Vec<_>>();
    let w = (lines
        .iter()
        .map(|s| c.string_width(s, size, true))
        .fold(0., f64::max)
        + 16.)
        .min((view.w - 12.).max(20.));
    let line_h = size * 1.4;
    let h = (line_h * lines.len() as f64 + 9.).min((view.h - 10.).max(22.));
    let x = (pos.x - w / 2.).clamp(view.x + 5., (view.end() - w - 5.).max(view.x + 5.));
    let y = (pos.y - h / 2.).clamp(view.y + 5., (view.base() - h - 5.).max(view.y + 5.));
    c.rounded(r(x, y, w, h), 4., 0xf51a2a39, ink | 0x90000000);
    for (i, line) in lines.iter().enumerate() {
        let top = y + 4. + i as f64 * line_h;
        if top + line_h > y + h {
            break;
        }
        c.text(
            line,
            r(x + 4., top, w - 8., line_h),
            size,
            ink,
            true,
            if lines.len() == 1 { 1 } else { 0 },
        );
    }
}
type Thumb = (std::sync::Arc<str>, u32, u32, Vec<u8>);
thread_local! {static PHOTOS:std::cell::RefCell<std::collections::VecDeque<Thumb>>=std::cell::RefCell::new(std::collections::VecDeque::new());}
fn draw_photo(c: &Canvas, m: &Mark, at: Pt, view: R) {
    let Some(data) = &m.photo else { return };
    if !view.inset(-350.).inside(at) {
        return;
    }
    PHOTOS.with(|cell| {
        let mut cache = cell.borrow_mut();
        if !cache.iter().any(|t| std::sync::Arc::ptr_eq(data, &t.0)) {
            if let Ok((w, h, bytes)) = crate::delivery::thumbnail(data) {
                if cache.len() >= 24 {
                    cache.pop_front();
                }
                cache.push_back((data.clone(), w, h, bytes))
            } else {
                bubble(c, "照片无法读取", at, view, 0xff9654, true);
                return;
            }
        }
        if let Some((_, w, h, pixels)) = cache.iter().find(|t| std::sync::Arc::ptr_eq(data, &t.0)) {
            let scale = 150. * m.size / (*w).max(*h) as f64;
            let b = r(
                at.x + 10.,
                at.y - *h as f64 * scale - 10.,
                *w as f64 * scale,
                *h as f64 * scale,
            );
            c.line(at, p(b.x, b.base()), m.color, 1.6);
            c.dot(at, 3., m.color);
            c.rounded(b.inset(-3.), 4., 0x172836, m.color);
            c.place_bgra(pixels, *w, *h, b);
        }
    });
}
