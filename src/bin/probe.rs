use acadrust::{DwgReader, EntityType};
use std::collections::BTreeMap;
fn main(){
    let dir=std::env::var_os("TUYUE_PROBE_DIR").map(std::path::PathBuf::from);
    for arg in std::env::args().skip(1){
        let time=std::time::Instant::now();
        let mut reader=DwgReader::from_file(&arg).unwrap();
        let out=match reader.read_with_stats(){Ok(x)=>x,Err(e)=>{println!("{arg}: {e}");continue;}};
        let doc=&out.document;
        let mut kinds=BTreeMap::new();
        for e in doc.entities(){
            let t=e.as_entity().entity_type(); if let Some(raw)=&e.common().graphic_data && let Ok(decoded)=acadrust::entities::proxy_graphics::CheckedProxyGraphics::decode_checked(raw) && raw.len()>12{println!("{} {:#?}",t,decoded);}
            let n=kinds.entry(t.to_string()).or_insert(0);*n+=1;
            if let Some(dir)=&dir && (*n==1 || matches!(e,EntityType::Unknown(_)) && *n<5){
                std::fs::write(dir.join(format!("{}-{}-{}.txt",std::path::Path::new(&arg).file_stem().unwrap().to_string_lossy(),t.replace(['*','/','\\',':', '?'],"_"),n)),format!("{e:#?}")).unwrap();
            }
        }
        println!("{arg}  {:.3}s {} entities, units={}  {kinds:?}",time.elapsed().as_secs_f64(),doc.entities().count(),doc.header.insertion_units);
        println!("{:?}",out.stats);
    }
}
