//! What `sdc nif check` and the commands that write find in the geometry and the tree (Note OY). The editor's own
//! warnings are `edit::validate`'s; the editor window doesn't call this.
use crate::cursor::Cursor;
use crate::edit::validate::{Level, Target, Warning};
use crate::extra::ExtraValue;
use crate::geom::skin_partition::block_cursor;
use crate::geom::{read_av_head, read_shape, usable, validate};
use crate::graph::{is_node, place, read_graph, NodeGraph};
use crate::header::Header;
use crate::model::{read_model, NifModel};
use crate::net::read_net;
use crate::scan::{scan, Shader, ShapeRow};
use crate::stored::{failed_cost, stored, Stored};
use crate::text::{label, lossy};
use std::collections::{BTreeMap, HashMap};

/// A finding and, where `set` can't name it as an operation, what would mend it.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub warning: Warning,
    pub fix: Option<String>,
}

/// Vertices and corners looked at in one file. Many shapes can name one block, and each would be read again.
const MOST: usize = 20_000_000;
const SLSF2_DOUBLE_SIDED: u32 = 1 << 4;
const BSX_HAVOK: u32 = 1 << 1;

/// A finding's kind, its text without numbers, and the count its text starts with. Which vertex or block it names may
/// differ between a file and its changed copy.
pub fn kind_and_count(text: &str) -> (String, Option<u64>) {
    let count = text.split(|c: char| !c.is_ascii_digit()).next();
    let count = count.and_then(|d| d.parse().ok());
    let mut kind = text.to_string();
    // A block is named `"X" (block N)`, or `block N` without a name: a rename is no new finding.
    if let Some(end) = kind.find("\" (block ") {
        if let Some(start) = kind[..end].find('"') {
            kind.replace_range(start..end + 3, "");
            if let Some(close) = kind[start..].find(')') {
                kind.remove(start + close);
            }
        }
    }
    kind.retain(|c| !c.is_ascii_digit());
    (kind, count)
}

/// Whether `old` already had a finding: of its level, kind and place, with a count as high.
pub fn had(old: &[Warning]) -> impl Fn(&Warning) -> bool {
    let key = |w: &Warning| {
        let (kind, count) = kind_and_count(&w.text);
        let place = format!("{:?}", w.target);
        ((w.level == Level::Error, place, kind), count.unwrap_or(0))
    };
    let mut most = HashMap::new();
    for (k, count) in old.iter().map(key) {
        let at = most.entry(k).or_insert(count);
        *at = count.max(*at);
    }
    move |new| {
        let (k, count) = key(new);
        most.get(&k).is_some_and(|&m| m >= count)
    }
}

/// Never fails: a file that can't be read has nothing to say here, and `read_model` tells why.
pub fn check(b: &[u8]) -> Vec<Found> {
    let (Ok(h), Ok(m), Ok(s)) = (Header::parse(b), read_model(b), scan(b)) else {
        return vec![];
    };
    if h.check_file_length(b).is_err() {
        return vec![];
    }
    let mut out = vec![];
    tree(&h, b, &m, &mut out);
    let mut room = MOST;
    let graph = read_graph(&h, b);
    let mut boxes = vec![];
    let failed = failed_cost(&h);
    for row in &s.shapes {
        if room == 0 {
            push(
                &mut out,
                Level::Warn,
                row.block,
                "The file has too much geometry to check all of it; this shape and those after it are not".into(),
                None,
            );
            break;
        }
        let numbers = shape(&h, b, &m, row, (&mut room, failed), &mut out);
        if let Some(s) = numbers.filter(|s| s.skin.is_none()) {
            boxes.extend(world_box(&h, b, &graph, row.block, &s).map(|x| (row.block, x)));
        }
    }
    far_off(&h, b, &boxes, &mut out);
    out
}

fn push(out: &mut Vec<Found>, level: Level, block: u32, text: String, fix: Option<String>) {
    let warning = Warning {
        level,
        target: Target::Block { block },
        text,
        fix: None,
    };
    out.push(Found { warning, fix });
}

fn name(h: &Header, b: &[u8], block: u32) -> String {
    let net = read_net(h, b, block as usize).ok();
    match net.and_then(|n| h.string(n.name)).map(lossy) {
        Some(n) if !n.is_empty() => format!("\"{}\" (block {block})", label(&n)),
        _ => format!("block {block}"),
    }
}

/// The nodes and shapes: places, scales, children and collision.
fn tree(h: &Header, b: &[u8], m: &NifModel, out: &mut Vec<Found>) {
    let graph = read_graph(h, b);
    // One finding for a node and kind: a list can name one child as often as it likes.
    let mut listed: BTreeMap<(u32, bool), (usize, &str)> = BTreeMap::new();
    for p in &graph.problems {
        // "block N: child C ...", of `read_graph`, which the 3D view reads by too.
        if p.contains("already has parent") || p.contains("would make a cycle") {
            let at = p.strip_prefix("block ").and_then(|p| p.split_once(": "));
            let Some((node, what)) = at.and_then(|(n, w)| Some((n.parse().ok()?, w))) else {
                continue;
            };
            let at = listed
                .entry((node, what.contains("cycle")))
                .or_insert((0, what));
            at.0 += 1;
        }
    }
    for ((node, cycle), (count, first)) in listed {
        let what = match cycle {
            true => "make a node its own ancestor",
            false => "name a block that is a child twice",
        };
        let t = format!("{count} child entries {what}, the first: {first}");
        push(out, Level::Error, node, t, None);
    }
    let mut collides = None;
    for i in 0..h.sizes.len() {
        let block = i as u32;
        let kind = h.kind(i);
        if !is_node(kind) && crate::shape_head::ShapeKind::from_name(kind).is_none() {
            continue;
        }
        let Ok(av) = block_cursor(h, b, i).and_then(|mut c: Cursor| read_av_head(&mut c)) else {
            continue;
        };
        if !av.transform.as_flattened().iter().all(|&v| usable(v)) {
            let t = format!(
                "The place, rotation or scale of {} is no number or not finite",
                name(h, b, block)
            );
            push(out, Level::Error, block, t, None);
        } else if av.scale == 0.0 {
            let t = format!("Scale 0: {} is not seen", name(h, b, block));
            push(out, Level::Warn, block, t, None);
        }
        if collides.is_none() && (Some(block) == m.root || graph.parent.contains_key(&block)) {
            let links = crate::schema::links(h, b, i).ok();
            let has = links.is_some_and(|l| {
                l.refs.iter().any(|r| {
                    r.field == "Collision Object"
                        && usize::try_from(r.to)
                            .is_ok_and(|t| t < h.sizes.len() && h.kind(t).starts_with(b"bhk"))
                })
            });
            collides = has.then_some(block);
        }
    }
    let bsx = m.root_net.as_ref().and_then(|n| {
        m.extras_of(n).into_iter().find_map(|e| match e.value {
            Some(ExtraValue::Bsx(v)) if &*e.kind == "BSXFlags" => Some(v),
            _ => None,
        })
    });
    if let (Some(at), Some(v)) = (collides, bsx) {
        if v & BSX_HAVOK == 0 {
            let t = format!(
                "{} has collision, but the BSXFlags lack the Havok bit",
                name(h, b, at)
            );
            let fix = format!("set BSXFlags to {}", v | BSX_HAVOK);
            push(out, Level::Warn, at, t, Some(fix));
        }
    }
}

fn shape(
    h: &Header,
    b: &[u8],
    m: &NifModel,
    row: &ShapeRow,
    (room, failed): (&mut usize, usize),
    out: &mut Vec<Found>,
) -> Option<Stored> {
    let block = row.block;
    let s = match stored(h, b, block, row.head.kind) {
        Ok(Some(s)) => s,
        Ok(None) => return None,
        Err(e) => {
            let t = format!("Its geometry can't be read: {e}");
            push(out, Level::Error, block, t, None);
            *room = room.saturating_sub(failed);
            return None;
        }
    };
    *room = room.saturating_sub(s.cost());
    let n = s.positions.len();
    let errors = out.len();

    let past = |t: &[u16; 3]| t.iter().filter(|&&v| usize::from(v) >= n).count();
    if let Some(first) = s.triangles.iter().position(|t| past(t) > 0) {
        let count: usize = s.triangles.iter().map(past).sum();
        let t = format!(
            "{count} triangle corners are past the {n} vertices, the first in triangle {first}"
        );
        push(out, Level::Error, block, t, None);
    }
    if let Some((count, first)) = s.astray {
        let t = format!("{count} corners in the skin partitions are past the {n} vertices, the first in partition {first}");
        push(out, Level::Error, block, t, None);
    }
    let odd = |p: &[f32; 3]| !p.iter().all(|&v| usable(v));
    if let Some((first, count)) = first_and_count(&s.positions, odd) {
        let t = format!(
            "{count} vertex positions are no number or not finite, the first vertex {first}"
        );
        push(out, Level::Error, block, t, None);
    }
    // What `render` refuses of a shape it would draw. Empty is told whatever else is wrong, and for an LE shape too, so
    // that a changed or converted file doesn't seem to have gained it; the rest only where nothing above says why.
    let drawn = matches!(row.shader, Shader::Lighting(..) | Shader::Effect(_));
    let nothing = match () {
        _ if n == 0 => Some("no vertex positions".to_string()),
        _ if s.triangles.is_empty() || s.parted == Some(0) => Some("no triangles".to_string()),
        _ if out.len() == errors && h.bsver == 100 && row.head.vertex_desc.is_some() => {
            let read = read_shape(h, b, block as usize);
            read.ok().and_then(|m| validate(&m).err())
        }
        _ => None,
    };
    if let Some(e) = nothing.filter(|_| drawn) {
        // A shape without a skin that says of itself that it is empty breaks nothing: 13 of the game's meshes have
        // one. A NiTriShape counts nothing of its own, so its data says it.
        let empty = s.skin.is_none()
            && !row.head.skinned
            && match (row.head.num_vertices, row.head.num_triangles) {
                (None, None) => n == 0 || s.triangles.is_empty(),
                (vertices, triangles) => vertices == Some(0) || triangles == Some(0),
            };
        let level = if empty { Level::Warn } else { Level::Error };
        push(
            out,
            level,
            block,
            format!("Nothing of it is drawn: {e}"),
            None,
        );
    }

    if s.skin.is_none() && out.len() == errors && n > 0 {
        sphere(h, block, &s, out);
    }
    // A vertex no triangle uses is not seen. A sum of 0 is left alone: 118 of the game's 22,091 meshes have such
    // vertices, 1st person bodies among them.
    let mut used = vec![false; s.weights.len()];
    for &v in s.triangles.iter().flatten() {
        if let Some(u) = used.get_mut(usize::from(v)) {
            *u = true;
        }
    }
    let of = s.weights.iter().map(|w| w.iter().map(|w| w.1).sum::<f32>());
    let of = of.enumerate();
    let of: Vec<(usize, f32)> = of.filter(|w| used[w.0]).collect();
    let off = |w: &(usize, f32)| w.1 != 0.0 && ((w.1 - 1.0).abs() > 0.02 || w.1.is_nan());
    if let Some((first, count)) = first_and_count(&of, off) {
        let (first, sum) = of[first];
        let t = format!("{count} vertices have bone weights that don't add up to 1, the first vertex {first} with {sum}");
        push(out, Level::Warn, block, t, None);
    }
    // A controller of the threshold moves it, as on a spriggan.
    let moved = u32::try_from(row.head.alpha)
        .ok()
        .and_then(|a| m.alphas.get(&a));
    let moved = moved.is_some_and(|a| !a.prop.ctrls.is_empty());
    if let Some(a) = row
        .alpha
        .filter(|a| a.test() && a.threshold == 255 && !moved)
    {
        let t = format!(
            "Alpha test with threshold {}: only fully opaque pixels are seen",
            a.threshold
        );
        push(out, Level::Warn, block, t, None);
    }
    let textured = match &row.shader {
        Shader::Lighting(_, slots) => slots.iter().any(|t| !t.raw.is_empty()),
        Shader::Effect(e) => !e.source.raw.is_empty(),
        _ => false,
    };
    if textured {
        let flat = |v: &[f32; 3]| v.iter().map(|x| x * x).sum::<f32>() < 0.01;
        if let Some((first, count)) = first_and_count(&s.normals, flat) {
            let t = format!("{count} normals have no length, the first at vertex {first}");
            push(out, Level::Warn, block, t, None);
        }
        let odd = |uv: &[f32; 2]| !uv.iter().all(|v| v.is_finite());
        if let Some((first, count)) = first_and_count(&s.uvs, odd) {
            let t = format!("{count} UVs are no number, the first at vertex {first}");
            push(out, Level::Warn, block, t, None);
        }
        if s.uvs.len() > 2 && s.uvs.iter().all(|uv| *uv == s.uvs[0]) {
            let t = format!("{} UVs are all in one point", s.uvs.len());
            push(out, Level::Warn, block, t, None);
        }
    }
    if let Shader::Lighting(l, slots) = &row.shader {
        if l.shader_type == 3 && slots.get(3).is_none_or(|t| t.raw.is_empty()) {
            let t = "Shader type Parallax without a height map (slot 4)".into();
            push(out, Level::Warn, block, t, None);
        }
        if l.slsf2 & SLSF2_DOUBLE_SIDED == 0 {
            inside_out(block, &s, out);
        }
    }
    Some(s)
}

type Box3 = [[f32; 3]; 2];

/// Around the vertices where the tree puts them.
fn world_box(h: &Header, b: &[u8], g: &NodeGraph, block: u32, s: &Stored) -> Option<Box3> {
    let m = place(g, h, b, block)?;
    let mut out = [[f32::MAX; 3], [f32::MIN; 3]];
    for p in &s.positions {
        for i in 0..3 {
            let v = m[i][0] * p[0] + m[i][1] * p[1] + m[i][2] * p[2] + m[i][3];
            out[0][i] = out[0][i].min(v);
            out[1][i] = out[1][i].max(v);
        }
    }
    let fine = out.as_flattened().iter().all(|&v| usable(v));
    (fine && !s.positions.is_empty()).then_some(out)
}

/// A shape that stands far from all the others, for its size and theirs.
fn far_off(h: &Header, b: &[u8], boxes: &[(u32, Box3)], out: &mut Vec<Found>) {
    let size = |x: &Box3| (0..3).map(|i| x[1][i] - x[0][i]).fold(0.0, f32::max);
    let gap = |a: &Box3, b: &Box3| {
        let apart = (0..3).map(|i| (a[0][i] - b[1][i]).max(b[0][i] - a[1][i]).max(0.0));
        apart.map(|d| d * d).sum::<f32>().sqrt()
    };
    // shortcut: every pair of shapes; a file with thousands of them is left alone.
    if boxes.len() < 2 || boxes.len() > 512 {
        return;
    }
    for (i, (block, own)) in boxes.iter().enumerate() {
        let others = boxes
            .iter()
            .enumerate()
            .filter(|x| x.0 != i)
            .map(|x| &(x.1).1);
        let near = others.clone().map(|o| gap(own, o)).fold(f32::MAX, f32::min);
        let big = others.map(size).fold(size(own), f32::max);
        if near > 1000.0 && near > 4.0 * big {
            let t = format!(
                "{} is {near:.0} units away from every other shape",
                name(h, b, *block)
            );
            push(out, Level::Warn, *block, t, None);
        }
    }
}

fn first_and_count<T>(v: &[T], bad: impl Fn(&T) -> bool) -> Option<(usize, usize)> {
    let first = v.iter().position(&bad)?;
    Some((first, v.iter().filter(|x| bad(x)).count()))
}

fn sphere(h: &Header, block: u32, s: &Stored, out: &mut Vec<Found>) {
    let [x, y, z, radius] = s.sphere;
    let far = |c: [f32; 3]| {
        let d = |p: &[f32; 3]| (0..3).map(|i| (p[i] - c[i]).powi(2)).sum::<f32>();
        s.positions.iter().map(d).fold(0.0, f32::max).sqrt()
    };
    let reach = far([x, y, z]);
    let text = if !s.sphere.iter().all(|v| v.is_finite()) {
        "The bounding sphere is no number or not finite".to_string()
    } else if radius <= 0.0 && reach > 0.0 {
        "The bounding sphere has radius 0: the game may not draw it".to_string()
    } else if reach > radius * 1.01 + 0.01 {
        format!("The bounding sphere doesn't hold the vertices: they reach {reach} from its centre, its radius is {radius}")
    } else {
        return;
    };
    let mut low = [f32::MAX; 3];
    let mut high = [f32::MIN; 3];
    for p in &s.positions {
        for i in 0..3 {
            low[i] = low[i].min(p[i]);
            high[i] = high[i].max(p[i]);
        }
    }
    let c = [0, 1, 2].map(|i| (low[i] + high[i]) / 2.0);
    let at = s.block;
    let kind = crate::text::lossy(h.kind(at as usize));
    let fix = format!(
        "set --block {at} \"Bounding Sphere.Center={},{},{}\" \"Bounding Sphere.Radius={}\" ({kind})",
        c[0], c[1], c[2], far(c)
    );
    push(out, Level::Warn, block, text, Some(fix));
}

fn inside_out(block: u32, s: &Stored, out: &mut Vec<Found>) {
    if s.normals.len() != s.positions.len() {
        return;
    }
    let (mut against, mut all) = (0, 0);
    for t in &s.triangles {
        let corners = t.map(usize::from);
        let Some(p) = corners
            .map(|i| s.positions.get(i))
            .into_iter()
            .collect::<Option<Vec<_>>>()
        else {
            continue;
        };
        let edge = |to: usize| [0, 1, 2].map(|i| p[to][i] - p[0][i]);
        let (a, b) = (edge(1), edge(2));
        let face = [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ];
        let normal = corners.iter().map(|&i| s.normals[i]);
        let dot: f32 = normal
            .map(|n| (0..3).map(|i| n[i] * face[i]).sum::<f32>())
            .sum();
        if dot != 0.0 && dot.is_finite() {
            all += 1;
            against += usize::from(dot < 0.0);
        }
    }
    // Under four a flat card or two says nothing.
    if all >= 4 && against * 100 > all * 95 {
        let t = format!("{against} of {all} triangles face against their normals: inside out");
        push(out, Level::Warn, block, t, None);
    }
}
