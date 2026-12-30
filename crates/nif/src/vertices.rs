//! The vertex records of an SE shape, its copy for particles and its tangents: for the LE converter (Note KY) and for
//! `sdc nif shape` (Notes QC, QD).

pub(crate) type Three = [f32; 3];

pub(crate) fn half(v: f32) -> [u8; 2] {
    half::f16::from_f32(v).to_le_bytes()
}

/// Every list is empty or as long as `positions`.
#[derive(Default)]
pub(crate) struct Vertices<'a> {
    pub positions: &'a [Three],
    pub uvs: &'a [[f32; 2]],
    pub normals: &'a [Three],
    /// Along the V of the UVs.
    pub tangents: &'a [Three],
    /// Along their U.
    pub bitangents: &'a [Three],
    pub colors: &'a [[f32; 4]],
    /// The weights and bones of a skinned one.
    pub hung: Option<&'a [[u8; 12]]>,
    /// A `BSDynamicTriShape` keeps its positions beside.
    pub dynamic: bool,
    pub eye: bool,
    /// Added before a byte is cut off: 0 as the game's tools do it, 0.5 to round.
    pub add: f32,
}

impl Vertices<'_> {
    /// `n` records of the layout that the lists ask for, `stride` bytes each.
    pub fn records(&self, stride: usize) -> Vec<u8> {
        let n = self.positions.len();
        let unit = |v: f32| ((v + 1.0) / 2.0 * 255.0 + self.add) as u8;
        let share = |v: f32| (v * 255.0 + self.add) as u8;
        let mut records = Vec::with_capacity(n * stride);
        for v in 0..n {
            if !self.dynamic {
                records.extend(self.positions[v].iter().flat_map(|x| x.to_le_bytes()));
                records.extend(across(self.bitangents, v));
            }
            if let Some(uv) = self.uvs.get(v) {
                records.extend(uv.iter().flat_map(|x| half(*x)));
            }
            let side = self.bitangents.get(v).map(|b| b.map(unit));
            if let Some(up) = self.normals.get(v) {
                records.extend(up.map(unit));
                records.push(side.map_or(0, |b| b[1]));
            }
            if let Some(along) = self.tangents.get(v) {
                records.extend(along.map(unit));
                records.push(side.map_or(0, |b| b[2]));
            }
            if let Some(c) = self.colors.get(v) {
                records.extend(c.map(share));
            }
            if let Some(hung) = self.hung {
                records.extend(hung[v]);
            }
            if self.eye {
                let right = self.positions[v][0] > 0.0;
                records.extend(if right { 1.0f32 } else { 0.0 }.to_le_bytes());
            }
        }
        records
    }
}

/// The x of the bitangent, which stands beside the position.
pub(crate) fn across(bitangents: &[Three], v: usize) -> [u8; 4] {
    bitangents.get(v).map_or(0.0, |b| b[0]).to_le_bytes()
}

/// The bytes of triangles.
pub(crate) fn numbers(t: &[[u16; 3]]) -> Vec<u8> {
    t.as_flattened()
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect()
}

/// A partition of a skinned shape.
pub(crate) struct Part {
    /// From the numbers it counts to its bones.
    pub head: Vec<u8>,
    pub bones: Vec<u16>,
    pub map: Vec<u16>,
    /// Weights to a vertex.
    pub wide: usize,
    pub weights: Vec<u8>,
    pub indices: Vec<u8>,
    /// Numbers of the shape's vertices.
    pub triangles: Vec<[u16; 3]>,
    /// The level of detail, and whether the buffer is global.
    pub tail: Vec<u8>,
}

/// The `NiSkinPartition` of SE: the records of all `count` vertices, then each partition.
pub(crate) fn partition_block(parts: &[Part], records: &[u8], count: u16, desc: u64) -> Vec<u8> {
    let mut p = (parts.len() as u32).to_le_bytes().to_vec();
    p.extend((records.len() as u32).to_le_bytes());
    p.extend((records.len() as u32 / u32::from(count)).to_le_bytes());
    p.extend(desc.to_le_bytes());
    p.extend(records);
    for x in parts {
        let triangles = numbers(&x.triangles);
        p.extend(&x.head);
        p.push(1);
        p.extend(x.map.iter().flat_map(|v| v.to_le_bytes()));
        p.push(1);
        p.extend(&x.weights);
        p.push(1);
        p.extend(&triangles);
        p.push(1);
        p.extend(&x.indices);
        p.extend(&x.tail);
        p.extend(desc.to_le_bytes());
        p.extend(triangles);
    }
    p
}

/// What a shape that particles start from has behind its triangles, its size first. No normals: zeros.
pub(crate) fn particle_copy(positions: &[Three], normals: &[Three], t: &[[u16; 3]]) -> Vec<u8> {
    let n = positions.len();
    // Not bytes: numbers of 16 bits, but for the normals.
    let mut out = (n as u32 * 6 + t.len() as u32 * 3).to_le_bytes().to_vec();
    let halves =
        |v: &[Three]| -> Vec<u8> { v.as_flattened().iter().flat_map(|x| half(*x)).collect() };
    out.extend(halves(positions));
    match normals.is_empty() {
        true => out.extend(vec![0; 6 * n]),
        false => out.extend(halves(normals)),
    }
    out.extend(numbers(t));
    out
}

/// Along V and along U of the texture, at right angles to the normal and to each other.
pub(crate) fn tangents(
    positions: &[Three],
    normals: &[Three],
    uvs: &[[f32; 2]],
    triangles: &[[u16; 3]],
) -> (Vec<Three>, Vec<Three>) {
    let dot = |a: Three, b: Three| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let mix = |a: Three, x: f32, b: Three, y: f32| [0, 1, 2].map(|i| a[i] * x + b[i] * y);
    let unit = |v: Three| match dot(v, v).sqrt() {
        l if l > 0.0 && l.is_finite() => Some(v.map(|x| x / l)),
        _ => None,
    };
    let n = positions.len();
    let (mut along_v, mut along_u) = (vec![[0.0; 3]; n], vec![[0.0; 3]; n]);
    for t in triangles {
        let [a, b, c] = t.map(usize::from);
        let side = |to: usize| mix(positions[to], 1.0, positions[a], -1.0);
        let on = |to: usize| [0, 1].map(|i| uvs[to][i] - uvs[a][i]);
        let (e, f, [eu, ev], [fu, fv]) = (side(b), side(c), on(b), on(c));
        let way = if eu * fv - fu * ev < 0.0 { -1.0 } else { 1.0 };
        for (sum, dir) in [
            (&mut along_v, mix(f, eu * way, e, -fu * way)),
            (&mut along_u, mix(e, fv * way, f, -ev * way)),
        ] {
            let Some(dir) = unit(dir) else { continue };
            for i in [a, b, c] {
                sum[i] = mix(sum[i], 1.0, dir, 1.0);
            }
        }
    }
    for i in 0..n {
        let up = normals[i];
        let flat = |v: Three, off: Three| mix(v, 1.0, off, -dot(v, off));
        let v = unit(flat(along_v[i], up)).unwrap_or([up[1], up[2], up[0]]);
        let u = unit(flat(flat(along_u[i], up), v));
        let cross = [
            up[1] * v[2] - up[2] * v[1],
            up[2] * v[0] - up[0] * v[2],
            up[0] * v[1] - up[1] * v[0],
        ];
        (along_v[i], along_u[i]) = (v, u.unwrap_or(cross));
    }
    (along_v, along_u)
}
