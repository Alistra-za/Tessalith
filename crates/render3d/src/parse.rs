//! NIF bytes → owned per-shape data (03 §1.1): pure, `Send`, no GPU, so a worker can parse while the render
//! thread keeps drawing. A shape's `world` is the root..parent NiNode chain x its own transform (`Mesh.transform`, local); a block
//! with no parent entry keeps its own transform. A skin's is that of its skin data ([`skin_place`]).
use crate::particles::{Facing, Settled, Sim, System};
use nif::collision::Body;
use nif::graph::{Mat3x4, IDENTITY};
use nif::header::Header;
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
    /// Root … parent chain × `mesh.transform` (3×4 row-major, the `Mesh.transform` convention), or the place of a
    /// skin. The draw's model matrix, its bones and the bounds use it.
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
    /// What Havok has, drawn when it is asked for.
    pub collision: Vec<ParsedBody>,
    /// [`nif::collision::stamp`] of what `collision` was read from.
    pub havok: u64,
    /// The particle systems as they were simulated, for [`parse_again`].
    pub systems: Settled,
    pub skipped: Vec<(ShapeId, String)>,
    pub warnings: Vec<String>,
    pub errors: Vec<String>,
    /// The NIF is a head part (Note BA: a facegendata NIF or an HDPT model): every shape is CS "head". `parse`
    /// cannot know it (it needs the NIF path and the plugins); the caller sets it before loading.
    pub head_part: bool,
}

/// The collision of one node, or of a shape.
#[derive(Debug, Clone)]
pub struct ParsedBody {
    /// The collision object: no shape has its number.
    pub id: ShapeId,
    /// Of its node.
    pub world: Mat3x4,
    pub body: Arc<Body>,
}

/// Where the bones hold a skin at rest: the skin data's own transform, undone. The parts of one file were often stored
/// in places of their own, a hood above its mask (Note KU).
fn skin_place(h: &Header, b: &[u8], block: u32) -> Result<Mat3x4, String> {
    match nif::geom::skin_to_root(h, b, block as usize) {
        Ok(Some(m)) if m.as_flattened().iter().all(|v| v.is_finite()) => Ok(m),
        Ok(_) => Err("its transform is no number".into()),
        Err(e) => Err(e.to_string()),
    }
}

/// Scans the NIF and decodes the geometry of every shape with a lighting or an effect shader, in block order.
pub fn parse(nif_bytes: &[u8]) -> ParsedNif {
    parse_again(nif_bytes, &ParsedNif::default())
}

/// [`parse`] for a file that was parsed before, as `old`: particle systems that are the same are not simulated again.
pub fn parse_again(nif_bytes: &[u8], old: &ParsedNif) -> ParsedNif {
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
    let header = match Header::parse(nif_bytes) {
        Ok(h) => h,
        Err(e) => {
            out.errors.push(format!("NIF header: {e}"));
            return out;
        }
    };
    let graph = nif::graph::read_graph(&header, nif_bytes);
    out.warnings
        .extend(graph.problems.iter().map(|p| format!("NIF: {p}")));
    let place = |body: Arc<Body>| ParsedBody {
        id: ShapeId(body.object),
        world: nif::graph::place(&graph, &header, nif_bytes, body.node).unwrap_or(IDENTITY),
        body,
    };
    // An editor parses at each step of a drag, and some collision takes long to read.
    out.havok = nif::collision::stamp(&header, nif_bytes);
    out.collision = match out.havok == old.havok {
        true => old
            .collision
            .iter()
            .map(|c| c.body.clone())
            .map(place)
            .collect(),
        false => {
            let bodies = nif::collision::read(&header, nif_bytes);
            bodies.into_iter().map(Arc::new).map(place).collect()
        }
    };
    use nif::shape_head::ShapeKind::{BSStripParticleSystem, NiParticleSystem};
    let drawn = |r: &nif::scan::ShapeRow| {
        r.head.kind == NiParticleSystem
            && matches!(r.shader, Shader::Effect(_))
            && !nif::graph::hidden(&graph, &header, nif_bytes, r.block)
    };
    let rows = scan.shapes.iter().filter(|r| drawn(r));
    let rows: Vec<u32> = rows.map(|r| r.block).collect();
    let (systems, settled) =
        crate::particles::read_all(&header, nif_bytes, &graph, &rows, &old.systems);
    out.systems = settled;
    let mut systems = systems.into_iter();
    for row in &scan.shapes {
        let id = ShapeId(row.block);
        let label: Arc<str> = row
            .head
            .name
            .clone()
            .unwrap_or_else(|| format!("block {}", row.block).into());
        // messages are kept per shape: a short label, not the whole name (Note GA7)
        let short = nif::text::label(&label);
        let system = match drawn(row) {
            true => systems.next(),
            false => None,
        };
        let why = match (&row.shader, row.head.kind, &system) {
            (_, _, Some(s)) => s.system.as_ref().err().cloned(),
            (Shader::Effect(_), BSStripParticleSystem, _) => {
                Some("strips of particles are not drawn".into())
            }
            (Shader::Effect(_), ..) => None,
            (Shader::Lighting(..), kind, _)
                if !matches!(kind, NiParticleSystem | BSStripParticleSystem) =>
            {
                None
            }
            _ => Some("it has no shader the preview knows".into()),
        };
        if let Some(why) = why {
            let why = format!("{short}: not drawn, {why}");
            out.warnings.push(why.clone());
            out.skipped.push((id, why));
            continue;
        }
        let hidden = nif::graph::hidden(&graph, &header, nif_bytes, row.block);
        if hidden {
            let why = format!("{short}: not drawn, the file hides it (the Hidden flag)");
            out.warnings.push(why.clone());
            if !matches!(row.shader, Shader::Lighting(..)) {
                out.skipped.push((id, why));
                continue;
            }
        }
        if let (Shader::Effect(e), Some((system, world, left_out))) = (
            &row.shader,
            system.and_then(|s| Some((s.system.ok()?, s.world, s.left_out))),
        ) {
            if !left_out.is_empty() {
                let what = left_out.join(", ");
                out.warnings.push(format!("{short}: drawn without {what}"));
            }
            let same = old.effects.iter().find(|o| {
                let system_too = o.particles.as_ref().is_some_and(|p| **p == system);
                o.id == id && o.world == world && system_too
            });
            let (mesh, system) = match same {
                Some(o) => (o.mesh.clone(), o.particles.clone()),
                None => {
                    let front =
                        Facing::new(&world, [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, -1.0, 0.0]);
                    let mut mesh = system.quads(&mut Sim::new(&system), system.still, &front);
                    if mesh.triangles.is_empty() {
                        // Its moment is another than the mesh's: nothing yet, where it will come from.
                        mesh = nif::geom::Mesh {
                            positions: vec![[0.0; 3]; 3],
                            triangles: vec![[0, 1, 2]],
                            ..Default::default()
                        };
                    }
                    (Arc::new(mesh), Some(Arc::new(system)))
                }
            };
            let mut state = MaterialState::builtin_default();
            (state.slsf1, state.slsf2, state.alpha) = (e.slsf1, e.slsf2, row.alpha);
            state.has_vertex_colors = true;
            out.effects.push(ParsedEffect {
                id,
                name: label,
                mesh,
                particles: system,
                world,
                effect: e.clone(),
                state,
            });
            continue;
        }
        let read = nif::geom::read_shape(&header, nif_bytes, row.block as usize);
        let read = read.map_err(|e| e.to_string());
        let read = read.and_then(|m| crate::mesh::validate(&m).map(|()| m));
        let mesh = match read {
            Ok(m) => m,
            Err(e) => {
                let why = format!("{short}: {e}");
                // What a switch doesn't show is not missing from the picture.
                if nif::graph::switched_off(&graph, &header, nif_bytes, row.block) {
                    out.warnings
                        .push(format!("{why} (a switch node above it shows another part)"));
                } else {
                    out.errors.push(why.clone());
                }
                out.skipped.push((id, why));
                continue;
            }
        };
        let world = if row.head.skinned {
            skin_place(&header, nif_bytes, row.block).unwrap_or_else(|e| {
                out.warnings.push(format!(
                    "{short}: its skin data can't be read ({e}), so it may stand apart from the other parts"
                ));
                IDENTITY
            })
        } else {
            if row.block != 0 && !graph.parent.contains_key(&row.block) {
                out.warnings.push(format!(
                    "{short}: not under any known node; placed by its own transform"
                ));
            }
            nif::graph::world(&graph, row.block, &mesh.transform)
        };
        let mesh = Arc::new(mesh);
        match &row.shader {
            Shader::Lighting(lighting, slots) => {
                let mut material =
                    MaterialState::from_lighting(&row.head, lighting, slots, row.alpha);
                material.hidden = hidden;
                if material.heat_haze() && !hidden {
                    out.warnings.push(format!(
                        "{short}: not drawn, it only bends what is behind it (heat haze, the Refraction flag)"
                    ));
                }
                out.shapes.push(ParsedShape {
                    id,
                    name: label,
                    world,
                    mesh,
                    material,
                });
            }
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
