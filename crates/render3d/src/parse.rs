//! NIF bytes → owned per-shape data (03 §1.1): pure, `Send`, no GPU, so a worker can parse while the render
//! thread keeps drawing. A shape's `world` is the root..parent NiNode chain x its own transform (`Mesh.transform`, local); a block
//! with no parent entry keeps its own transform.
use crate::particles::{Facing, Sim, System};
use nif::material::MaterialState;
use nif::scan::Shader;
use std::sync::Arc;

/// Stable for the life of a load: the NIF block index of the shape (`nif::scan::ShapeRow.block`). Built-in
/// shapes use `ShapeId(0)` (block 0 is the root node, never a shape). Storage order is not draw order.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ShapeId(pub u32);

/// One drawable shape: a BSLightingShaderProperty shape whose geometry decoded and passed `mesh::validate`.
#[derive(Debug, Clone)]
pub struct ParsedShape {
    pub id: ShapeId,
    /// The NIF name, or `"block N"` when it has none (P0's label). Shared with the NIF string table (Note GA1).
    pub name: Arc<str>,
    pub mesh: Arc<nif::geom::Mesh>,
    /// Root … parent chain × `mesh.transform` (3×4 row-major, the `Mesh.transform` convention). The draw's model
    /// matrix and the bounds use it. Skinned shapes carry it too, but their VS ignores World.
    pub world: [[f32; 4]; 3],
    pub material: MaterialState,
}

/// A shape or a particle system with a `BSEffectShaderProperty` (smoke, haze, glow, flame).
#[derive(Debug, Clone)]
pub struct ParsedEffect {
    pub id: ShapeId,
    pub name: Arc<str>,
    /// Of a particle system: its still picture, seen from the front.
    pub mesh: Arc<nif::geom::Mesh>,
    pub particles: Option<Arc<System>>,
    /// As [`ParsedShape::world`].
    pub world: [[f32; 4]; 3],
    pub effect: Arc<nif::props::Effect>,
    /// Flags, alpha property, skinning and vertex colours, which draw as a lighting shape's do. The rest is unused.
    pub state: MaterialState,
}

/// A whole NIF, parsed. `skipped` lists every scanned shape that is not in `shapes`, with its reason; the same
/// text is also a `warnings` line (not a Lighting shape) or an `errors` line (geometry), exactly as P0's
/// `LoadReport` printed them, so a load can copy `warnings` / `errors` unchanged.
#[derive(Debug, Clone, Default)]
pub struct ParsedNif {
    /// BSVER 83: nothing is parsed further (LE meshes are not rendered, 00 §6.5).
    pub le_mesh: bool,
    pub shapes: Vec<ParsedShape>,
    /// The shapes with an effect shader: drawn, but no material to edit (Note KM).
    pub effects: Vec<ParsedEffect>,
    pub skipped: Vec<(ShapeId, String)>,
    pub warnings: Vec<String>,
    pub errors: Vec<String>,
    /// The NIF is a head part (Note BA: a facegendata NIF or an HDPT model): every shape is CS "head". `parse`
    /// cannot know it (it needs the NIF path and the plugins); the caller sets it before loading.
    pub head_part: bool,
}

/// Scans the NIF and decodes the geometry of every shape with a lighting or an effect shader, in block order.
pub fn parse(nif_bytes: &[u8]) -> ParsedNif {
    let mut out = ParsedNif::default();
    let scan = match nif::scan::scan(nif_bytes) {
        Ok(s) => s,
        Err(e) => {
            out.errors.push(format!("NIF: {e}"));
            return out;
        }
    };
    out.warnings
        .extend(scan.problems.iter().map(|p| format!("NIF: {p}")));
    if scan.le_mesh {
        out.le_mesh = true;
        return out;
    }
    let header = match nif::header::Header::parse(nif_bytes) {
        Ok(h) => h,
        Err(e) => {
            out.errors.push(format!("NIF header: {e}"));
            return out;
        }
    };
    let graph = nif::graph::read_graph(&header, nif_bytes);
    out.warnings
        .extend(graph.problems.iter().map(|p| format!("NIF: {p}")));
    use nif::shape_head::ShapeKind::{BSStripParticleSystem, NiParticleSystem};
    let is_particles =
        |r: &nif::scan::ShapeRow| matches!(r.head.kind, NiParticleSystem | BSStripParticleSystem);
    let systems: Vec<u32> = scan
        .shapes
        .iter()
        .filter(|r| is_particles(r))
        .map(|r| r.block)
        .collect();
    let mut systems = crate::particles::read_all(&header, nif_bytes, &graph, &systems).into_iter();
    for row in &scan.shapes {
        let id = ShapeId(row.block);
        let label: Arc<str> = row
            .head
            .name
            .clone()
            .unwrap_or_else(|| format!("block {}", row.block).into());
        // messages are kept per shape: a short label, not the whole name (Note GA7)
        let short = nif::text::label(&label);
        let system = match is_particles(row) {
            true => systems.next(),
            false => None,
        };
        let why = match (&row.shader, &system) {
            (Shader::Lighting(..), None) => None,
            (Shader::Effect(_), None) => None,
            (Shader::Effect(_), Some(s)) => s.system.as_ref().err().cloned(),
            _ => Some("it has no shader the preview knows".into()),
        };
        if let Some(why) = why {
            let why = format!("{short}: not drawn, {why}");
            out.warnings.push(why.clone());
            out.skipped.push((id, why));
            continue;
        }
        if let (Shader::Effect(e), Some((system, world, left_out))) = (
            &row.shader,
            system.and_then(|s| Some((s.system.ok()?, s.world, s.left_out))),
        ) {
            if !left_out.is_empty() {
                let what = left_out.join(", ");
                out.warnings.push(format!("{short}: drawn without {what}"));
            }
            let front = Facing::new(&world, [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, -1.0, 0.0]);
            let mut mesh = system.quads(&mut Sim::new(&system), system.still, &front);
            if mesh.triangles.is_empty() {
                // Its moment is another than the mesh's: nothing yet, where it will come from.
                mesh = nif::geom::Mesh {
                    positions: vec![[0.0; 3]; 3],
                    triangles: vec![[0, 1, 2]],
                    ..Default::default()
                };
            }
            if let Err(e) = crate::mesh::validate(&mesh) {
                let why = format!("{short}: {e}");
                out.errors.push(why.clone());
                out.skipped.push((id, why));
                continue;
            }
            let mut state = MaterialState::builtin_default();
            (state.slsf1, state.slsf2, state.alpha) = (e.slsf1, e.slsf2, row.alpha);
            state.has_vertex_colors = true;
            out.effects.push(ParsedEffect {
                id,
                name: label,
                mesh: Arc::new(mesh),
                particles: Some(Arc::new(system)),
                world,
                effect: e.clone(),
                state,
            });
            continue;
        }
        let mesh = match nif::geom::read_shape(&header, nif_bytes, row.block as usize) {
            Ok(m) => m,
            Err(e) => {
                let why = format!("{short}: {e}");
                out.errors.push(why.clone());
                out.skipped.push((id, why));
                continue;
            }
        };
        if let Err(e) = crate::mesh::validate(&mesh) {
            let why = format!("{short}: {e}");
            out.errors.push(why.clone());
            out.skipped.push((id, why));
            continue;
        }
        if row.block != 0 && !graph.parent.contains_key(&row.block) {
            out.warnings.push(format!(
                "{short}: not under any known node; placed by its own transform"
            ));
        }
        let world = nif::graph::world(&graph, row.block, &mesh.transform);
        let mesh = Arc::new(mesh);
        match &row.shader {
            Shader::Lighting(lighting, slots) => out.shapes.push(ParsedShape {
                id,
                name: label,
                world,
                mesh,
                material: MaterialState::from_lighting(&row.head, lighting, slots, row.alpha),
            }),
            Shader::Effect(e) => {
                let mut state = MaterialState::builtin_default();
                (state.slsf1, state.slsf2, state.alpha) = (e.slsf1, e.slsf2, row.alpha);
                (state.skinned, state.has_vertex_colors) =
                    (row.head.skinned, !mesh.colors.is_empty());
                out.effects.push(ParsedEffect {
                    id,
                    name: label,
                    mesh,
                    particles: None,
                    world,
                    effect: e.clone(),
                    state,
                });
            }
            _ => {}
        }
    }
    out
}
