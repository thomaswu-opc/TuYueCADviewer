//! Preserve original block paths across the 2D reader, 3D compiler and MCP.
//! Only the throw-away in-memory document is expanded. Never expose its
//! temporary handles or flatten a clipped reference into uncut geometry.
use crate::{
    geo::Frame,
    reader::handle,
    scene::Meta,
    spatial::{Model, dot},
};
use acadrust::{CadDocument, EntityType as E, Handle};
use std::collections::{HashMap, HashSet};

pub const MAX_PLACEMENTS: usize = 300_000;
#[derive(Clone)]
pub struct Placement {
    pub block: String,
    pub frame: Frame,
    pub layer: usize,
    pub row: usize,
    pub column: usize,
    pub rows: usize,
    pub columns: usize,
    pub clipped: bool,
}
impl Placement {
    pub fn array(&self) -> bool {
        self.rows > 1 || self.columns > 1
    }
}
pub fn parent(id: &str) -> Option<&str> {
    id.rsplit_once('/').map(|(p, _)| p)
}
pub fn leaf(id: &str) -> &str {
    id.rsplit('/').next().unwrap_or(id)
}
pub fn cell_id(id: &str, row: usize, col: usize) -> String {
    if row == 0 && col == 0 {
        id.into()
    } else {
        format!("{id}[{row},{col}]")
    }
}
pub fn clipped(doc: &CadDocument, root: Option<Handle>) -> bool {
    use acadrust::objects::ObjectType as O;
    let mut key = root;
    for field in ["ACAD_FILTER", "SPATIAL"] {
        let Some(O::Dictionary(d)) = key.and_then(|h| doc.objects.get(&h)) else {
            return false;
        };
        key = d
            .entries
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(field))
            .map(|(_, h)| *h);
    }
    matches!(key.and_then(|h|doc.objects.get(&h)),Some(O::SpatialFilter(f)) if f.display_enabled&&f.boundary_points.len()>=2)
}
impl Model {
    pub fn place(
        &mut self,
        m: &Meta,
        frame: Frame,
        cell: [usize; 2],
        size: [usize; 2],
        own_clip: bool,
    ) {
        if self.placements.len() >= MAX_PLACEMENTS {
            self.placement_limit = true;
            return;
        }
        let clipped = own_clip || self.container(&m.id).is_some_and(|p| p.clipped);
        self.placements.insert(
            m.id.clone(),
            Placement {
                block: m.block.clone(),
                frame,
                layer: m.layer,
                row: cell[0],
                column: cell[1],
                rows: size[0],
                columns: size[1],
                clipped,
            },
        );
    }
    pub fn container(&self, id: &str) -> Option<&Placement> {
        self.placements.get(parent(id)?)
    }
    // A missing transform (e.g. after reaching a budget) must never be
    // silently treated as the identity transform for a nested object.
    pub fn uncut_frame(&self, id: &str) -> Option<Frame> {
        match parent(id) {
            None => Some(Frame::id()),
            Some(p) => self
                .placements
                .get(p)
                .filter(|p| !p.clipped)
                .map(|p| p.frame),
        }
    }
}
// ||A||_2 <= sqrt(||A^T A||_infinity). Includes shears from nested,
// rotated non-uniform scaling and reflections, without penalizing rotations.
pub fn max_scale(f: Frame) -> f64 {
    let axes = [f.x, f.y, f.z];
    axes.iter()
        .map(|&a| axes.iter().map(|&b| dot(a, b).abs()).sum::<f64>())
        .fold(0., f64::max)
        .sqrt()
}

pub type Aliases = HashMap<Handle, String>;
// acadrust gives each MINSERT cell the same EntityRef.insert_path. Split
// reachable arrays into single INSERTs before it emits strokes and faces.
// Keep the first handle unchanged to match the 2D id of the [0,0] cell.
pub fn split_arrays(doc: &mut CadDocument, model: &mut Model) -> Aliases {
    let wanted = std::mem::take(&mut model.arrays);
    let mut names = HashMap::new();
    if wanted.is_empty() {
        return names;
    }
    // Solid and thickness geometry was emitted separately. Mark only
    // references that still lead to something for the general compiler.
    // Reverse reachability handles nested arrays without recursive cloning.
    let mut parents = HashMap::<Handle, Vec<Handle>>::new();
    let mut children = HashMap::<Handle, Handle>::new();
    let mut live = HashSet::new();
    let mut queue = Vec::new();
    for block in doc.block_records.iter() {
        for &h in &block.entity_handles {
            match doc.get_entity(h) {
                Some(E::Insert(t)) => {
                    if let Some(b) = doc.block_records.get(&t.block_name) {
                        children.insert(h, b.handle);
                        parents.entry(b.handle).or_default().push(block.handle);
                    }
                }
                None
                | Some(
                    E::Block(_)
                    | E::BlockEnd(_)
                    | E::Seqend(_)
                    | E::AttributeDefinition(_)
                    | E::AttributeEntity(_),
                ) => (),
                Some(_) => {
                    if live.insert(block.handle) {
                        queue.push(block.handle)
                    }
                }
            }
        }
    }
    while let Some(h) = queue.pop() {
        if let Some(p) = parents.get(&h) {
            for &h in p {
                if live.insert(h) {
                    queue.push(h)
                }
            }
        }
    }
    for b in doc.block_records.iter_mut() {
        b.entity_handles
            .retain(|h| children.get(h).is_none_or(|k| live.contains(k)))
    }
    let mut seen = HashSet::new();
    let owners = doc
        .block_records
        .iter()
        .flat_map(|b| b.entity_handles.iter().map(move |&h| (b.handle, h)))
        .filter(|&(_, h)| wanted.contains(&h) && seen.insert(h))
        .collect::<Vec<_>>();
    let mut added: HashMap<Handle, Vec<Handle>> = HashMap::new();
    for (owner, h) in owners {
        let Some(E::Insert(src)) = doc.get_entity_mut(h) else {
            continue;
        };
        let columns = src.column_count.max(1) as usize;
        let rows = src.row_count.max(1) as usize;
        let count = rows * columns;
        let origin = src.insert_point;
        let (sn, cs) = src.rotation.sin_cos();
        let (dx, dy) = (src.column_spacing, src.row_spacing);
        src.column_count = 1;
        src.row_count = 1;
        if count <= 1 {
            continue;
        }
        if count > 100_000 || names.len().saturating_add(count - 1) > MAX_PLACEMENTS {
            model.array_limit = true;
            continue;
        }
        let mut template = src.clone();
        template.attributes = Vec::new();
        template.seqend_handle = None;
        template.common.raw_record = None;
        template.common.handle = Handle::NULL;
        template.common.owner_handle = owner;
        template.common.graphic_data = None;
        template.common.reactors = Vec::new();
        template.common.extended_data = Default::default();
        template.column_spacing = 0.;
        template.row_spacing = 0.;
        let id = handle(h);
        doc.reserve_entities(count - 1);
        let extra = added.entry(h).or_default();
        for i in 1..count {
            let (row, col) = (i / columns, i % columns);
            let (x, y) = (col as f64 * dx, row as f64 * dy);
            let mut copy = template.clone();
            copy.insert_point = origin + crate::geo::vec3(x * cs - y * sn, x * sn + y * cs, 0.);
            // Avoid a damaged handle seed replacing an existing document entity.
            let next = doc.next_handle().max(doc.header.handle_seed);
            if next == 0 || next == u64::MAX || doc.get_entity(Handle::new(next)).is_some() {
                model.array_limit = true;
                break;
            }
            let Ok(new) = doc.add_entity(E::Insert(copy)) else {
                model.array_limit = true;
                break;
            };
            names.insert(new, cell_id(&id, row, col));
            extra.push(new);
        }
    }
    // add_entity appends to each owner. Put cells beside their source,
    // maintaining deterministic row-major ordering before draw-order tables.
    for b in doc.block_records.iter_mut() {
        if !b
            .entity_handles
            .iter()
            .any(|h| names.contains_key(h) || added.contains_key(h))
        {
            continue;
        }
        let old = std::mem::take(&mut b.entity_handles);
        b.entity_handles.reserve(old.len());
        for h in old {
            if names.contains_key(&h) {
                continue;
            }
            b.entity_handles.push(h);
            if let Some(siblings) = added.get(&h) {
                b.entity_handles.extend_from_slice(siblings)
            }
        }
    }
    names
}
