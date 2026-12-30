//! The skin of a skinned shape for `put_shape` (Note QD): bones by name, their binds, four weights a vertex, body parts
//! and the partitions, as the game's own meshes have them.
use crate::arrays::{transform, Mat4};
use crate::blocks::{all_links, name_of, Refused};
use crate::geom::skin_partition::{block_cursor, read_skin_partition};
use crate::geom::{read_skin, Mesh};
use crate::graph::is_node;
use crate::header::Header;
use crate::put_shape::{count, dot, refuse, sphere, told, Arrays, Weights};
use crate::text::{label, lossy};
use crate::vertices::{half, partition_block, Part, Three};
use std::collections::{BTreeMap, BTreeSet};

/// None of the game's 5,804 skinned shapes has more bones in a partition; those with up to 78 are split.
const PARTITION_BONES: usize = 60;
/// A vertex names a bone of its skin with a byte.
const BONES: usize = 256;

/// From the space of the vertices to that of a bone: rows of rotation times scale, and the translation.
type Bind = [[f32; 4]; 3];

/// Flags and body part of a partition.
#[derive(Clone, Copy)]
struct Body {
    flags: u16,
    id: u16,
}

/// The skin of the shape that is replaced or taken after.
pub(crate) struct Old {
    /// Instance, data and partitions.
    pub blocks: [u32; 3],
    pub dismember: bool,
    root: i32,
    root2skin: Bind,
    /// Node block, name and bind of each bone.
    bones: Vec<(i32, Vec<u8>, Bind)>,
    parts: Vec<Body>,
    /// The middle of each triangle that has a body part, and the part.
    middles: Vec<([f32; 3], u16)>,
}

/// The skin of shape `block`; `mesh` is its geometry.
pub(crate) fn old(h: &Header, b: &[u8], block: u32, mesh: &Mesh) -> Result<Old, Refused> {
    let name = label(&lossy(&name_of(h, b, block as usize))).into_owned();
    let bad = |e: crate::NifError| Refused::Shape(format!("{name}: its skin can't be read: {e}"));
    let skin = read_skin(h, b, block as usize).map_err(bad)?;
    let Some(skin) = skin else {
        return refuse(format!("{name}: it has no skin"));
    };
    // The instance's number stands behind name, flags, transform, collision and sphere.
    let mut c = block_cursor(h, b, block as usize).map_err(bad)?;
    crate::geom::read_av_head(&mut c).map_err(bad)?;
    c.skip(16).map_err(bad)?;
    let instance = c.i32().map_err(bad)? as usize;
    let dismember = h.kind(instance) == b"BSDismemberSkinInstance";
    let mut c = block_cursor(h, b, instance).map_err(bad)?;
    let data = c.i32().map_err(bad)?;
    let partition = c.i32().map_err(bad)?;
    let root = c.i32().map_err(bad)?;
    c.i32().map_err(bad)?; // the count of the bones, which `read_skin` has read
    c.skip(4 * skin.bones.len()).map_err(bad)?;
    let Some(partition) = usize::try_from(partition)
        .ok()
        .filter(|p| *p < h.sizes.len())
    else {
        return refuse(format!("{name}: its skin has no partition"));
    };
    let from = read_skin_partition(h, b, partition).map_err(bad)?;
    // A tree has a partition for each level of detail, and each has its bones in the list again, with other binds.
    let mut nodes = BTreeSet::new();
    if from.partitions.iter().any(|p| p.lod != 0) || !skin.bones.iter().all(|n| nodes.insert(n)) {
        return refuse(format!(
            "{name} has levels of detail or a bone twice in its skin, as trees have, which can't be made"
        ));
    }
    let mut ids = vec![];
    if dismember {
        for _ in 0..c.u32().map_err(bad)? {
            ids.push((c.u16().map_err(bad)?, c.u16().map_err(bad)?));
        }
    }
    let n = mesh.positions.len();
    let mut parts = vec![];
    let mut middles = vec![];
    for (p, (flags, id)) in from.partitions.iter().zip(ids) {
        parts.push(Body { flags, id });
        let inside = |t: &&[u16; 3]| t.iter().all(|v| usize::from(*v) < n);
        let of = p.triangles_copy.iter().filter(inside);
        middles.extend(of.map(|t| (middle(&mesh.positions, *t), id)));
    }
    let data_at = h.offsets[data as usize];
    let root2skin = transform(&b[data_at..]).or_else(refuse)?;
    let [x, y, z, _] = root2skin;
    let bones = skin.bones.iter().zip(&skin.to_bone).map(|(&node, &bind)| {
        let name = usize::try_from(node).map(|i| name_of(h, b, i));
        (node, name.unwrap_or_default(), bind)
    });
    Ok(Old {
        blocks: [instance as u32, data as u32, partition as u32],
        dismember,
        root,
        root2skin: [x, y, z],
        bones: bones.collect(),
        parts,
        middles,
    })
}

/// Refused when another block uses the skin of `shape`, as changing it would change that one too.
pub(crate) fn alone(h: &Header, b: &[u8], shape: &str, old: &Old) -> Result<(), Refused> {
    let all = all_links(h, b, false)?;
    let used = |block: u32| {
        let refs = all.iter().flat_map(|l| &l.refs);
        refs.filter(|r| r.to == block as i32).count()
    };
    if old.blocks.iter().any(|&block| used(block) > 1) {
        return refuse(format!(
            "another shape uses the skin of {shape} too, so it can't be changed alone"
        ));
    }
    Ok(())
}

fn middle(positions: &[Three], t: [u16; 3]) -> Three {
    let p = t.map(|v| positions[usize::from(v)]);
    [0, 1, 2].map(|i| (p[0][i] + p[1][i] + p[2][i]) / 3.0)
}

/// A matrix of the arrays as a file stores one: a rotation, one scale above 0 and a translation.
fn bind(m: &Mat4) -> Option<Bind> {
    let fine = m.as_flattened().iter().all(|v| crate::geom::usable(*v));
    let last = [0.0, 0.0, 0.0, 1.0];
    if !fine || (0..4).any(|i| (m[3][i] - last[i]).abs() > 1e-3) {
        return None;
    }
    let rows = [0, 1, 2].map(|i| [m[i][0], m[i][1], m[i][2]]);
    let scale = dot(rows[0], rows[0]).sqrt();
    if !(scale > 1e-6 && scale.is_finite()) {
        return None;
    }
    let r = rows.map(|row| row.map(|v| v / scale));
    let square = (0..3)
        .all(|i| (0..3).all(|j| (dot(r[i], r[j]) - f32::from(u8::from(i == j))).abs() <= 0.01));
    let cross = [
        r[0][1] * r[1][2] - r[0][2] * r[1][1],
        r[0][2] * r[1][0] - r[0][0] * r[1][2],
        r[0][0] * r[1][1] - r[0][1] * r[1][0],
    ];
    // Not mirrored.
    (square && dot(cross, r[2]) > 0.0).then_some([m[0], m[1], m[2]])
}

/// Whether a bind of a file can be written again: finite numbers and a scale above 0.
fn sound(m: &Bind) -> bool {
    let row = [m[0][0], m[0][1], m[0][2]];
    m.as_flattened().iter().all(|v| crate::geom::usable(*v)) && dot(row, row).sqrt() > 1e-6
}

/// Rotation, translation, scale.
fn stored(m: &Bind) -> Vec<u8> {
    let row = [m[0][0], m[0][1], m[0][2]];
    let mut scale = dot(row, row).sqrt();
    if (scale - 1.0).abs() < 1e-6 {
        scale = 1.0;
    }
    let turn = m.iter().flat_map(|r| [r[0], r[1], r[2]].map(|v| v / scale));
    let all = turn.chain([m[0][3], m[1][3], m[2][3], scale]);
    all.flat_map(f32::to_le_bytes).collect()
}

/// What a skin is made of.
pub(crate) struct Plan {
    root: i32,
    root2skin: Bind,
    bones: Vec<(i32, Bind)>,
    /// The weights and bones of each vertex, as the records have them.
    pub hung: Vec<[u8; 12]>,
    /// The body part of each triangle; empty without body parts.
    part: Vec<u16>,
    old_parts: Vec<Body>,
    dismember: bool,
}

/// Node block and bind of each bone, and the number of each column among them.
type Bones = (Vec<(i32, Bind)>, Vec<Option<usize>>);

/// The bones of the arrays.
fn bones(
    h: &Header,
    b: &[u8],
    key: &str,
    w: &Weights,
    old: &Old,
    replaced: bool,
    notes: &mut Vec<crate::blocks::Note>,
) -> Result<Bones, Refused> {
    let wide = w.bones.len();
    if !w.skin2bone.is_empty() && w.skin2bone.len() != wide {
        return refuse(format!(
            "{key}_skin2bone: {} matrices for {wide} bones",
            w.skin2bone.len()
        ));
    }
    let given = w.skin2bone.iter().enumerate().map(|(k, m)| {
        bind(m).ok_or_else(|| {
            Refused::Shape(format!(
                "{key}_skin2bone: matrix {k} isn't a place, a rotation and one scale above 0"
            ))
        })
    });
    let given: Vec<Bind> = given.collect::<Result<_, _>>()?;
    let mut nodes: BTreeMap<Vec<u8>, Vec<i32>> = BTreeMap::new();
    for i in (0..h.sizes.len()).filter(|&i| is_node(h.kind(i))) {
        nodes.entry(name_of(h, b, i)).or_default().push(i as i32);
    }
    let mut out: Vec<(i32, Bind)> = vec![];
    let mut column = vec![None; wide];
    let (mut left_out, mut also) = (vec![], vec![]);
    for (k, name) in w.bones.iter().enumerate() {
        let shown = label(&lossy(name)).into_owned();
        let before = w.bones[..k].iter().filter(|n| *n == name).count();
        let was = old.bones.iter().filter(|x| &x.1 == name).nth(before);
        let used = w.weights.iter().skip(k).step_by(wide).any(|v| *v > 0.0);
        let node = match (was, nodes.get(name).map(Vec::as_slice)) {
            (Some(was), _) => Some(was.0),
            (None, Some(&[one])) => Some(one),
            (None, Some(_)) if used => {
                return refuse(format!("the mesh has several nodes named {shown}"));
            }
            (None, _) => None,
        };
        let place = given.get(k).copied().or(was.map(|x| x.2));
        let (Some(node), Some(place)) = (node, place) else {
            if !used {
                left_out.push(shown);
                continue;
            }
            return match node {
                None => refuse(format!("{key}_bones: the mesh has no bone {shown}")),
                Some(_) => refuse(format!(
                    "no bind place for the bone {shown}: the shape doesn't hang on it, and the npz has no {key}_skin2bone"
                )),
            };
        };
        if given.is_empty() && !sound(&place) {
            return refuse(format!(
                "the shape's bind of the bone {shown} is no finite number or has no scale; give it in {key}_skin2bone"
            ));
        }
        if out.iter().any(|x| x.0 == node) {
            return refuse(format!("{key}_bones: {shown} is named twice"));
        }
        if old.bones.iter().all(|x| x.0 != node) {
            also.push(shown);
        }
        column[k] = Some(out.len());
        out.push((node, place));
    }
    if out.len() > BONES {
        return refuse(format!(
            "{key}_bones: {} bones, and a shape holds at most {BONES}",
            out.len()
        ));
    }
    if !left_out.is_empty() {
        notes.push(told(format!(
            "{key}_bones: {} left out: no vertex hangs on them, and the mesh or the shape has no place for them",
            left_out.join(", ")
        )));
    }
    if replaced {
        let gone = old.bones.iter().filter(|x| out.iter().all(|n| n.0 != x.0));
        let gone: Vec<String> = gone.map(|x| label(&lossy(&x.1)).into_owned()).collect();
        if !gone.is_empty() {
            notes.push(told(format!(
                "the shape no longer hangs on {}",
                gone.join(", ")
            )));
        }
        if !also.is_empty() {
            notes.push(told(format!(
                "the shape now also hangs on {}",
                also.join(", ")
            )));
        }
    }
    Ok((out, column))
}

/// The record of each vertex: its four largest weights, the largest first, adding up to 1; all 0 for a vertex without
/// weight that no triangle uses, as the game stores those.
fn weigh(
    key: &str,
    w: &Weights,
    column: &[Option<usize>],
    n: usize,
    triangles: &[[u16; 3]],
    notes: &mut Vec<crate::blocks::Note>,
) -> Result<Vec<[u8; 12]>, Refused> {
    let wide = column.len();
    let mut out = Vec::with_capacity(n);
    let (mut dropped, mut off, mut loose) = (0, 0, 0);
    let mut used = vec![false; n];
    for &v in triangles.iter().flatten() {
        used[usize::from(v)] = true;
    }
    for (v, used) in used.into_iter().enumerate() {
        let row = &w.weights[v * wide..][..wide];
        let each = row.iter().zip(column).filter(|x| *x.0 > 0.0);
        let mut each: Vec<(f32, usize)> = each.filter_map(|(w, k)| Some((*w, (*k)?))).collect();
        let all: f32 = each.iter().map(|x| x.0).sum();
        // Stable: of two equal ones the first column stays.
        each.sort_by(|a, b| b.0.total_cmp(&a.0));
        dropped += usize::from(each.len() > 4);
        each.truncate(4);
        let sum: f32 = each.iter().map(|x| x.0).sum();
        if !(sum > 0.0 && sum.is_finite()) {
            if used {
                return refuse(format!("{key}_W: row {v} has no weight"));
            }
            loose += 1;
            out.push([0; 12]);
            continue;
        }
        off += usize::from((all - 1.0).abs() > 0.01);
        // Half floats of weights that add up to 1 miss it by less than this, and stay as they are.
        let by = if (sum - 1.0).abs() > 0.002 { sum } else { 1.0 };
        let mut record = [0; 12];
        let kept = each.iter().map(|x| (half(x.0 / by), x.1));
        for (slot, (weight, bone)) in kept.filter(|x| x.0 != [0, 0]).enumerate() {
            record[2 * slot..2 * slot + 2].copy_from_slice(&weight);
            record[8 + slot] = bone as u8;
        }
        out.push(record);
    }
    if loose > 0 {
        let what = count(
            loose,
            "vertex in no triangle has",
            "vertices in no triangle have",
        );
        notes.push(told(format!("{what} no weight, and none is given")));
    }
    if dropped > 0 {
        let what = count(dropped, "vertex hangs", "vertices hang");
        notes.push(told(format!(
            "{what} on more than 4 bones; the smaller weights are dropped"
        )));
    }
    if off > 0 {
        let what = count(off, "vertex", "vertices");
        notes.push(told(format!(
            "{what} had weights that didn't add up to 1, which are made to"
        )));
    }
    Ok(out)
}

/// The body part of the old triangle whose middle is nearest to `at`; `old` is in the order of x.
fn nearest(old: &[(Three, u16)], at: Three) -> Option<u16> {
    let start = old.partition_point(|m| m.0[0] < at[0]);
    let mut best: Option<(f32, u16)> = None;
    let (before, after) = old.split_at(start);
    let far = |m: &Three| {
        let d = [0, 1, 2].map(|i| m[i] - at[i]);
        dot(d, d)
    };
    let mut take = |m: &(Three, u16)| {
        let dx = m.0[0] - at[0];
        if best.is_some_and(|b| dx * dx > b.0) {
            return false;
        }
        let d = far(&m.0);
        if best.is_none_or(|b| d < b.0) {
            best = Some((d, m.1));
        }
        true
    };
    for m in after {
        if !take(m) {
            break;
        }
    }
    for m in before.iter().rev() {
        if !take(m) {
            break;
        }
    }
    best.map(|b| b.1)
}

/// The body part of each triangle: as the arrays say, else that of the nearest old triangle.
fn body_parts(
    a: &Arrays,
    old: &Old,
    triangles: &[[u16; 3]],
    notes: &mut Vec<crate::blocks::Note>,
) -> Result<Vec<u16>, Refused> {
    let key = &a.key;
    if !old.dismember {
        if !a.part.is_empty() {
            notes.push(told(format!(
                "{key}_part: not used; the shape's skin has no body parts"
            )));
        }
        return Ok(vec![]);
    }
    if !a.part.is_empty() && a.part.len() != triangles.len() {
        return refuse(format!(
            "{key}_part: {} rows for {} triangles",
            a.part.len(),
            triangles.len()
        ));
    }
    let wrong = |p: &i32| *p != -1 && u16::try_from(*p).is_err();
    if let Some(i) = a.part.iter().position(wrong) {
        return refuse(format!("{key}_part: row {i} is no body part"));
    }
    let mut middles = old.middles.clone();
    middles.sort_by(|a, b| a.0[0].total_cmp(&b.0[0]));
    let mut taken = false;
    let mut out = Vec::with_capacity(triangles.len());
    for (i, t) in triangles.iter().enumerate() {
        let given = a.part.get(i).and_then(|p| u16::try_from(*p).ok());
        let part = given.or_else(|| {
            taken = true;
            let near = nearest(&middles, middle(&a.positions, *t));
            near.or(old.parts.first().map(|p| p.id))
        });
        let Some(part) = part else {
            return refuse(format!(
                "the shape's body parts can't be read; give them as {key}_part"
            ));
        };
        out.push(part);
    }
    let several = old.parts.iter().any(|p| p.id != old.parts[0].id);
    if taken && several {
        let mut each: Vec<(u16, usize)> = vec![];
        for p in &out {
            match each.iter_mut().find(|x| x.0 == *p) {
                Some(x) => x.1 += 1,
                None => each.push((*p, 1)),
            }
        }
        let each: Vec<String> = each.iter().map(|x| format!("{} ({})", x.0, x.1)).collect();
        notes.push(told(format!(
            "each triangle without {key}_part has the body part of the nearest old triangle: {}",
            each.join(", ")
        )));
    }
    Ok(out)
}

/// The skin that the arrays ask for, after `old`. `replaced`: it takes the place of `old`.
pub(crate) fn plan(
    h: &Header,
    b: &[u8],
    a: &Arrays,
    w: &Weights,
    (old, replaced): (&Old, bool),
    triangles: &[[u16; 3]],
    notes: &mut Vec<crate::blocks::Note>,
) -> Result<Plan, Refused> {
    let key = &a.key[..];
    let n = a.positions.len();
    let wide = w.bones.len();
    if wide == 0 || w.weights.len() != n * wide {
        return refuse(format!(
            "{key}_W: {} values for {n} vertices and {wide} bones",
            w.weights.len()
        ));
    }
    let wrong = |v: &f32| !(crate::geom::usable(*v) && *v >= 0.0);
    if let Some(i) = w.weights.iter().position(wrong) {
        return refuse(format!(
            "{key}_W: row {} has a weight that is negative or no finite number",
            i / wide
        ));
    }
    let root2skin = match &w.root2skin {
        None if sound(&old.root2skin) => old.root2skin,
        None => {
            return refuse(format!(
                "the transform of the shape's skin is no finite number or has no scale; give it in {key}_root2skin"
            ))
        }
        Some(m) => bind(m).ok_or_else(|| {
            Refused::Shape(format!(
                "{key}_root2skin: it isn't a place, a rotation and one scale above 0"
            ))
        })?,
    };
    let (bones, column) = bones(h, b, key, w, old, replaced, notes)?;
    let hung = weigh(key, w, &column, n, triangles, notes)?;
    Ok(Plan {
        root: old.root,
        root2skin,
        bones,
        hung,
        part: body_parts(a, old, triangles, notes)?,
        old_parts: old.parts.clone(),
        dismember: old.dismember,
    })
}

/// The weight and the bone in `slot` of a record.
fn slot(record: &[u8; 12], slot: usize) -> (f32, u8) {
    let weight = [record[2 * slot], record[2 * slot + 1]];
    (half::f16::from_le_bytes(weight).to_f32(), record[8 + slot])
}

fn pulls(record: &[u8; 12]) -> impl Iterator<Item = (f32, u8)> + '_ {
    (0..4).map(|k| slot(record, k)).filter(|x| x.0 > 0.0)
}

/// The triangles of one partition and the bones they hang on.
struct Group {
    id: Option<u16>,
    bones: BTreeSet<u8>,
    triangles: Vec<[u16; 3]>,
}

/// One partition a body part, and more where it needs more bones than one holds; each triangle goes into the first
/// that has room for it.
fn groups(plan: &Plan, triangles: &[[u16; 3]]) -> Vec<Group> {
    let mut ids: Vec<Option<u16>> = vec![];
    let mut of: Vec<Vec<Group>> = vec![];
    for (i, t) in triangles.iter().enumerate() {
        let id = plan.part.get(i).copied();
        let at = ids.iter().position(|x| *x == id).unwrap_or_else(|| {
            ids.push(id);
            of.push(vec![]);
            ids.len() - 1
        });
        let needs: BTreeSet<u8> = t
            .iter()
            .flat_map(|v| pulls(&plan.hung[usize::from(*v)]).map(|x| x.1))
            .collect();
        let fits =
            |g: &Group| g.bones.len() + needs.difference(&g.bones).count() <= PARTITION_BONES;
        let into = of[at].iter().position(fits).unwrap_or_else(|| {
            of[at].push(Group {
                id,
                bones: BTreeSet::new(),
                triangles: vec![],
            });
            of[at].len() - 1
        });
        of[at][into].bones.extend(needs);
        of[at][into].triangles.push(*t);
    }
    of.into_iter().flatten().collect()
}

fn part(plan: &Plan, g: &Group) -> Part {
    let bones: Vec<u16> = g.bones.iter().map(|b| u16::from(*b)).collect();
    let mut local = [0u8; BONES];
    for (i, b) in g.bones.iter().enumerate() {
        local[usize::from(*b)] = i as u8;
    }
    // The vertices in the order the triangles first use them.
    let mut used = vec![false; plan.hung.len()];
    let mut map = vec![];
    for &v in g.triangles.iter().flatten() {
        if !std::mem::replace(&mut used[usize::from(v)], true) {
            map.push(v);
        }
    }
    let (mut weights, mut indices) = (vec![], vec![]);
    for &v in &map {
        for k in 0..4 {
            let (weight, bone) = slot(&plan.hung[usize::from(v)], k);
            weights.extend(weight.to_le_bytes());
            indices.push(if weight > 0.0 {
                local[usize::from(bone)]
            } else {
                0
            });
        }
    }
    let counts = [map.len(), g.triangles.len(), bones.len(), 0, 4];
    let head = counts.map(|c| c as u16).into_iter().chain(bones.clone());
    Part {
        head: head.flat_map(u16::to_le_bytes).collect(),
        bones,
        map,
        wide: 4,
        weights,
        indices,
        triangles: g.triangles.clone(),
        tail: vec![0, 0], // level of detail, global buffer
    }
}

fn data(plan: &Plan, positions: &[Three]) -> Vec<u8> {
    let mut out = stored(&plan.root2skin);
    out.extend((plan.bones.len() as u32).to_le_bytes());
    out.push(1);
    let mut of: Vec<Vec<(u16, f32)>> = vec![vec![]; plan.bones.len()];
    for (v, record) in plan.hung.iter().enumerate() {
        for (weight, bone) in pulls(record) {
            of[usize::from(bone)].push((v as u16, weight));
        }
    }
    for ((_, bind), weights) in plan.bones.iter().zip(of) {
        out.extend(stored(bind));
        // Around the vertices of the bone, where the bone has them.
        let there = weights.iter().map(|(v, _)| {
            let p = positions[usize::from(*v)];
            bind.map(|r| r[0] * p[0] + r[1] * p[1] + r[2] * p[2] + r[3])
        });
        let there: Vec<Three> = there.collect();
        let around = if there.is_empty() {
            [0.0; 4]
        } else {
            sphere(&there)
        };
        out.extend(around.iter().flat_map(|v| v.to_le_bytes()));
        out.extend((weights.len() as u16).to_le_bytes());
        for (v, weight) in weights {
            out.extend(v.to_le_bytes());
            out.extend(weight.to_le_bytes());
        }
    }
    out
}

/// The bytes of the skin instance, its data and its partitions. `refs` are the numbers of the last two.
pub(crate) fn blocks(
    plan: &Plan,
    positions: &[Three],
    triangles: &[[u16; 3]],
    records: &[u8],
    desc: u64,
    refs: [u32; 2],
) -> [Vec<u8>; 3] {
    let groups = groups(plan, triangles);
    let parts: Vec<Part> = groups.iter().map(|g| part(plan, g)).collect();
    let mut instance: Vec<u8> = refs.iter().flat_map(|r| r.to_le_bytes()).collect();
    instance.extend(plan.root.to_le_bytes());
    instance.extend((plan.bones.len() as u32).to_le_bytes());
    instance.extend(plan.bones.iter().flat_map(|b| b.0.to_le_bytes()));
    if plan.dismember {
        instance.extend((parts.len() as u32).to_le_bytes());
        let mut before: Option<&[u16]> = None;
        for (g, p) in groups.iter().zip(&parts) {
            let was = plan.old_parts.iter().find(|x| Some(x.id) == g.id);
            let shown = was.map_or(1, |x| x.flags & 1);
            // Set where the bones are others than the partition before has.
            let begins = before != Some(&p.bones[..]);
            before = Some(&p.bones);
            instance.extend((shown | u16::from(begins) << 8).to_le_bytes());
            instance.extend(g.id.unwrap_or(0).to_le_bytes());
        }
    }
    let n = positions.len() as u16;
    [
        instance,
        data(plan, positions),
        partition_block(&parts, records, n, desc),
    ]
}
