use crate::{geo::*, measure::*, page::*, scene::*};
use std::f64::consts::{PI, TAU};
fn close(x: f64, y: f64) {
    assert!((x - y).abs() < 1e-7, "{x} != {y}")
}
fn demo() -> Page {
    let mut s = Scene {
        hash: "a".repeat(64),
        unit_code: 4,
        ..Scene::default()
    };
    s.layer("主体", 0xffffff, true);
    s.layer("轴线", 0xdddddd, true);
    s.push(Shape::path(
        &Meta {
            id: "a".to_string(),
            ..Meta::default()
        },
        "LINE",
        Track::line(p(0., 0.), p(1000., 0.)),
    ))
    .unwrap();
    s.push(Shape::path(
        &Meta {
            id: "b".to_string(),
            layer: 1,
            ..Meta::default()
        },
        "LINE",
        Track::line(p(250., -500.), p(250., 800.)),
    ))
    .unwrap();
    s.push(Shape::ellipse(
        &Meta {
            id: "c".to_string(),
            ..Meta::default()
        },
        "ARC",
        p(500., 0.),
        p(500., 0.),
        p(0., 500.),
        0.,
        PI,
    ))
    .unwrap();
    s.finish();
    Page::new(s, p(1000., 800.))
}
#[test]
fn anchor_zoom_pan() {
    let mid = p(400., 250.);
    let mut cam = Cam {
        center: p(1e7, -1e8),
        scale: 3.5,
        angle: PI / 3.,
    };
    let q = p(123., 456.);
    let x = cam.world(q, mid);
    cam.zoom(q, mid, 11.);
    assert!(x.dist(cam.world(q, mid)) < 1e-6);
    cam.pan(p(56., 89.));
    assert!(cam.screen(x, mid).dist(q + p(56., 89.)) < 1e-5)
}
#[test]
fn distances() {
    let mut d = demo();
    for tool in [Tool::Distance, Tool::Length, Tool::Angle, Tool::Area] {
        d.set_tool(tool);
        for pt in [
            p(10000000., 2e7),
            p(10003000., 2e7),
            p(10003000., 2e7 + 4000.),
            p(1e7, 2e7 + 4000.),
        ]
        .into_iter()
        .take(match tool {
            Tool::Distance => 2,
            Tool::Area => 4,
            _ => 3,
        }) {
            d.cursor = pt;
            d.click(false).unwrap();
        }
        d.finish().unwrap();
    }
    let m = &d.journal.doc.marks;
    assert_eq!(m.len(), 4);
    close(m[0].values().0, 3000.);
    close(m[1].values().0, 7000.);
    close(m[2].angle(), 90.);
    close(m[3].values().1, 12e6);
    assert_eq!(m[3].result(d.scale()), "12 m²");
}
#[test]
fn arcs() {
    let arc = Arc2 {
        c: p(3e7, 7e6),
        r: 2500.,
        sweep: TAU,
        start: 0.,
    };
    let t = Track::from_arc(arc);
    let m = Mark::new(Tool::Area, t.knots, GOLD);
    m.check().unwrap();
    close(m.values().0, TAU * 2500.);
    close(m.values().1, PI * 6250000.);
}
#[test]
fn combo() {
    let mut d = demo();
    d.set_tool(Tool::Area);
    d.point(p(500., 500.), false, false, true);
    d.click(true).unwrap();
    d.finish().unwrap();
    let (l, a) = d.journal.doc.marks[0].values();
    close(l, PI * 500. + 1000.);
    close(a, PI * 125000.);
}
#[test]
fn perpendicular() {
    let mut d = demo();
    d.set_tool(Tool::Perpendicular);
    d.point(p(1300., 400.), true, false, false);
    d.click(false).unwrap();
    d.point(p(600., 0.), false, false, false);
    d.click(false).unwrap();
    close(d.journal.doc.marks[0].values().0, 400.);
}
#[test]
fn snap_and_isolate() {
    let mut d = demo();
    let (name, pt) = d.s.snap(p(251., 1.), 5.).unwrap();
    assert_eq!(name, "交点");
    close(pt.x, 250.);
    d.isolate(0);
    assert!(d.s.snap(p(251., 1.), 5.).is_none());
    d.isolate(0);
    assert_eq!(d.visible, 3);
}
#[test]
fn calibration_history() {
    let mut d = demo();
    d.journal
        .add(Mark::new(
            Tool::Distance,
            vec![p(0., 0.).into(), p(3., 4.).into()],
            GOLD,
        ))
        .unwrap();
    d.journal.calibrate(Some(200.)).unwrap();
    assert_eq!(d.journal.doc.marks[0].result(d.scale()), "1000 mm");
    d.undo();
    close(d.scale().mm.unwrap(), 1.);
    d.redo();
    close(d.scale().mm.unwrap(), 200.);
    d.journal.clear();
    d.undo();
    assert_eq!(d.journal.doc.marks.len(), 1);
}
#[test]
fn reject_cross() {
    let k: Vec<Knot> = [p(0., 0.), p(3., 4.), p(0., 3.), p(5., 0.)]
        .into_iter()
        .map(Knot::from)
        .collect();
    assert!(!simple(&k));
}
#[test]
fn unknown_units() {
    assert_eq!(Scale::default().length(5.), "5 图纸单位");
    assert_eq!(Scale::default().area(5.), "5 图纸单位²");
}
#[test]
fn sidecar() {
    let mut d = demo();
    d.accept(&Prompt::Note(p(2., 2.)), "中文标注", p(400., 400.))
        .unwrap();
    let f = std::env::temp_dir().join(format!("TuYue-{}-test.tycad", std::process::id()));
    d.journal.save(&d.s, &f).unwrap();
    d.journal.clear();
    d.journal.load(&d.s, &f).unwrap();
    assert_eq!(d.journal.doc.marks[0].text, "中文标注");
    d.s.hash = "b".repeat(64);
    assert!(d.journal.load(&d.s, &f).is_err());
    std::fs::remove_file(f).unwrap();
}
fn hatch_shape(hatch: acadrust::entities::hatch::Hatch) -> Shape {
    let meta = Meta {
        id: "h".into(),
        ..Meta::default()
    };
    crate::reader::entity(
        &acadrust::EntityType::Hatch(Box::new(hatch)),
        &meta,
        Frame::id(),
    )
    .unwrap()
}
fn hatch_ring(shape: &Shape) -> &Track {
    assert_eq!(shape.paths.len(), 1, "boundary must stay a single ring");
    let track = &shape.paths[0];
    assert!(track.closed, "boundary must close");
    track
}
// acadrust stores clockwise hatch edges with mirrored angles: the stored
// 30° → 150° clockwise edge is really the -30° → -150° arc, so it must meet
// the chord at both ends instead of jumping to the mirrored (upper) side.
#[test]
fn hatch_clockwise_arc_edge_closes_boundary() {
    use acadrust::{
        Vector2,
        entities::hatch::{BoundaryEdge, BoundaryPath, CircularArcEdge, Hatch, LineEdge},
    };
    let r = 100.;
    let (a0, a1) = ((-30f64).to_radians(), (-150f64).to_radians());
    let start = Vector2::new(r * a0.cos(), r * a0.sin());
    let end = Vector2::new(r * a1.cos(), r * a1.sin());
    let mut path = BoundaryPath::new();
    path.add_edge(BoundaryEdge::Line(LineEdge {
        start: end,
        end: start,
    }));
    path.add_edge(BoundaryEdge::CircularArc(CircularArcEdge {
        center: Vector2::new(0., 0.),
        radius: r,
        start_angle: -a0,
        end_angle: -a1,
        counter_clockwise: false,
    }));
    let mut hatch = Hatch::solid();
    hatch.paths.push(path);
    let shape = hatch_shape(hatch);
    assert!(!shape.hatch_uncertain);
    let b = hatch_ring(&shape).bounds();
    assert!(
        (b.lo.y + r).abs() < 1e-6,
        "arc must dip to -{r}: {:?}",
        b.lo
    );
    assert!(b.hi.y <= 1e-6, "arc must stay below the chord: {:?}", b.hi);
}
#[test]
fn hatch_counter_clockwise_arc_edge_closes_boundary() {
    use acadrust::{
        Vector2,
        entities::hatch::{BoundaryEdge, BoundaryPath, CircularArcEdge, Hatch, LineEdge},
    };
    let r = 100.;
    let (a0, a1) = (30f64.to_radians(), 150f64.to_radians());
    let start = Vector2::new(r * a0.cos(), r * a0.sin());
    let end = Vector2::new(r * a1.cos(), r * a1.sin());
    let mut path = BoundaryPath::new();
    path.add_edge(BoundaryEdge::Line(LineEdge {
        start: end,
        end: start,
    }));
    path.add_edge(BoundaryEdge::CircularArc(CircularArcEdge {
        center: Vector2::new(0., 0.),
        radius: r,
        start_angle: a0,
        end_angle: a1,
        counter_clockwise: true,
    }));
    let mut hatch = Hatch::solid();
    hatch.paths.push(path);
    let shape = hatch_shape(hatch);
    assert!(!shape.hatch_uncertain);
    let b = hatch_ring(&shape).bounds();
    assert!(
        (b.hi.y - r).abs() < 1e-6,
        "arc must rise to {r}: {:?}",
        b.hi
    );
    assert!(
        (b.lo.y - 50.).abs() < 1e-6,
        "chord sits at y=50: {:?}",
        b.lo
    );
}
#[test]
fn hatch_clockwise_elliptic_arc_edge_closes_boundary() {
    use acadrust::{
        Vector2,
        entities::hatch::{BoundaryEdge, BoundaryPath, EllipticArcEdge, Hatch, LineEdge},
    };
    let (a, b) = (200., 100.);
    let (t0, t1) = ((-45f64).to_radians(), (-135f64).to_radians());
    let at = |t: f64| Vector2::new(a * t.cos(), b * t.sin());
    let mut path = BoundaryPath::new();
    path.add_edge(BoundaryEdge::Line(LineEdge {
        start: at(t1),
        end: at(t0),
    }));
    path.add_edge(BoundaryEdge::EllipticArc(EllipticArcEdge {
        center: Vector2::new(0., 0.),
        major_axis_endpoint: Vector2::new(a, 0.),
        minor_axis_ratio: b / a,
        start_angle: -t0,
        end_angle: -t1,
        counter_clockwise: false,
    }));
    let mut hatch = Hatch::solid();
    hatch.paths.push(path);
    let shape = hatch_shape(hatch);
    let bounds = hatch_ring(&shape).bounds();
    assert!(
        bounds.lo.y < -95.,
        "arc must bend below the chord: {:?}",
        bounds.lo
    );
    assert!(
        bounds.hi.y < -70.,
        "arc must stay below the chord: {:?}",
        bounds.hi
    );
}
