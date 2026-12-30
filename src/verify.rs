use crate::reader::Res;
use crate::scene::Scene;
use serde_json::json;
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{BufWriter, Write},
    path::Path,
};
pub fn inspect(s: &Scene, out: &Path, details: bool) -> Res<()> {
    fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let mut kinds = BTreeMap::new();
    let mut anchors = 0usize;
    for v in &s.items {
        *kinds.entry(&v.kind).or_insert(0usize) += 1;
        anchors += v.anchors.len();
    }
    let value = json!({"file":s.name,"source":s.hash,"version":s.version,"reader":"acadrust 0.6.9 / Rust",
 "raw":s.raw,"expanded":s.items.len(),"visible":s.items.iter().filter(|i|i.visible(&s.layers)).count(),
 "insertInstances":s.inserts,"units":s.unit().0,"layers":s.layers.len(),"layersOn":s.layers.iter().filter(|l|l.active()).count(),
 "customObjects":s.proxy,"proxyDisplays":s.shown,"incompleteDisplays":s.missing,"types":kinds,
 "issues":s.issues,"details":s.details,"anchors":anchors,"elapsedMs":s.ms,"readMs":s.read_ms});
    fs::write(
        out.join("inspect.json"),
        serde_json::to_vec_pretty(&value).unwrap(),
    )
    .map_err(|e| e.to_string())?;
    if details {
        let mut w =
            BufWriter::new(File::create(out.join("geometry.jsonl")).map_err(|e| e.to_string())?);
        for it in &s.items {
            let a = it
                .anchors
                .iter()
                .map(|(k, pt)| json!({"k":k,"xy":[pt.x,pt.y]}))
                .collect::<Vec<_>>();
            writeln!(w,"{}",json!({"id":it.meta.id,"layer":s.layers[it.meta.layer].name,"kind":it.kind,"anchors":a,"text":it.label.as_ref().map(|v|v.value.as_str()).unwrap_or(""),
 "proxy":it.meta.proxy,"radius":it.radius,"closed":it.paths.iter().map(|v|v.closed).collect::<Vec<_>>()})).map_err(|e|e.to_string())?;
        }
        w.flush().map_err(|e| e.to_string())?;
    }
    Ok(())
}
pub fn images(s: Scene, out: &Path) -> Res<()> {
    use crate::{app::App, draw::*, geo::*, measure::Tool, page::Prompt, ui};
    let _guard = GdiPlus::init()?;
    let c = Canvas::create(1440, 900, 1.)?;
    let base = Canvas::create(1440, 900, 1.)?;
    let mut app = App::new(c.size());
    let mut key = None;
    let shot = |a: &mut App, k: &mut Option<crate::app::CacheKey>, name: &str| -> Res<()> {
        ui::draw(a, &c, &base, k)?;
        c.png(&out.join(format!("{name}.png")))
    };
    let sample = s.hash == "b1b8240c3f08094fe2ff7490531d77cf80c20f72fdfd175cb19ee8afce01864a";
    if sample {
        shot(&mut app, &mut key, "empty")?
    }
    app.add_page(s);
    app.notice = None;
    shot(&mut app, &mut key, "full")?;
    if sample {
        let view = app.layout().view;
        let d = app.active().unwrap();
        let i = d.s.search("E7D")[0];
        d.locate(i, view.size(), false);
        shot(&mut app, &mut key, "inspect")?;
        let d = app.active().unwrap();
        d.set_tool(Tool::Distance);
        for handle in ["E7E", "E7D"] {
            let idx = d.s.search(handle)[0];
            let target = d.s.items[idx]
                .anchors
                .iter()
                .filter(|(tag, _)| tag == "端点")
                .last()
                .unwrap()
                .1;
            d.point(
                target + p(0.7 / d.cam.scale, 0.3 / d.cam.scale),
                false,
                false,
                false,
            );
            d.click(false)?;
        }
        let v = d.journal.doc.marks[0].values().0;
        if (v - 200.).abs() > 0.0001 {
            return Err(format!("弧墙测距失败 {v}"));
        }
        d.journal.csv(&d.s, &out.join("wall.csv"))?;
        d.journal.save(&d.s, &out.join("wall.tycad"))?;
        shot(&mut app, &mut key, "measurement")?;
        let d = app.active().unwrap();
        d.set_tool(Tool::Select);
        d.accept(&Prompt::Search, "排风", view.size())?;
        shot(&mut app, &mut key, "search")?;
        let d = app.active().unwrap();
        d.journal.clear();
        d.pane(crate::page::Pane::Layers);
        app.resize(p(980., 630.));
        let c = Canvas::create(980, 630, 1.)?;
        let b = Canvas::create(980, 630, 1.)?;
        let size = app.layout().view.size();
        app.active().unwrap().fit(size, true);
        app.paper = true;
        ui::draw(&mut app, &c, &b, &mut None)?;
        c.png(&out.join("compact.png"))?;
    }
    Ok(())
}
