//! Writes small Havok packfiles for tests: a skeleton, and a clip of blocks that the test writes itself.
#![allow(dead_code, reason = "not every test binary uses every helper")]

#[derive(Default)]
pub struct Pack {
    pub data: Vec<u8>,
    local: Vec<[u32; 2]>,
    global: Vec<[u32; 3]>,
    objects: Vec<(u32, &'static str, u32)>,
}

pub const REST: [f32; 10] = [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];

/// Translation, turn `x y z w`, scale: 48 bytes.
pub fn place(p: &[f32; 10]) -> Vec<u8> {
    let [a, b, c, x, y, z, w, d, e, f] = *p;
    let all = [a, b, c, 0.0, x, y, z, w, d, e, f, 1.0];
    all.iter().flat_map(|v| v.to_le_bytes()).collect()
}

impl Pack {
    fn room(&mut self, n: usize) -> usize {
        self.data.resize(self.data.len().next_multiple_of(16), 0);
        let at = self.data.len();
        self.data.resize(at + n, 0);
        at
    }
    pub fn object(&mut self, kind: &'static str, sign: u32, size: usize) -> usize {
        let at = self.room(size);
        self.objects.push((at as u32, kind, sign));
        at
    }
    pub fn put(&mut self, at: usize, b: &[u8]) {
        self.data[at..at + b.len()].copy_from_slice(b);
    }
    pub fn array(&mut self, at: usize, count: usize, b: &[u8]) -> usize {
        self.put(at + 8, &(count as u32).to_le_bytes());
        let to = self.room(b.len());
        self.put(to, b);
        if count > 0 {
            self.local.push([at as u32, to as u32]);
        }
        to
    }
    pub fn string(&mut self, at: usize, s: &str) {
        let to = self.room(s.len() + 1);
        self.put(to, s.as_bytes());
        self.local.push([at as u32, to as u32]);
    }
    /// Name, parent and place of each bone.
    pub fn skeleton(&mut self, name: &str, bones: &[(&str, i16, [f32; 10])]) -> usize {
        let at = self.object("hkaSkeleton", 0x366e_8220, 120);
        self.string(at + 16, name);
        let n = bones.len();
        let parents: Vec<u8> = bones.iter().flat_map(|b| b.1.to_le_bytes()).collect();
        self.array(at + 24, n, &parents);
        let names = self.array(at + 40, n, &vec![0; 16 * n]);
        for (i, b) in bones.iter().enumerate() {
            self.string(names + 16 * i, b.0);
        }
        let places: Vec<u8> = bones.iter().flat_map(|b| place(&b.2)).collect();
        self.array(at + 56, n, &places);
        at
    }
    /// The names of a project's character files.
    pub fn project(&mut self, characters: &[&str]) -> usize {
        let at = self.object("hkbProjectStringData", 0x076a_d60a, 120);
        let n = characters.len();
        let names = self.array(at + 48, n, &vec![0; 8 * n]);
        for (i, c) in characters.iter().enumerate() {
            self.string(names + 8 * i, c);
        }
        at
    }
    /// The skeleton of a character.
    pub fn character(&mut self, rig: &str) -> usize {
        let at = self.object("hkbCharacterStringData", 0x655b_42bc, 192);
        self.string(at + 168, rig);
        at
    }
    pub fn binding(&mut self, clip: usize, bones: &[i16], hint: u8) -> usize {
        let at = self.object("hkaAnimationBinding", 0x66ea_c971, 72);
        self.global.push([at as u32 + 24, 2, clip as u32]);
        let table: Vec<u8> = bones.iter().flat_map(|b| b.to_le_bytes()).collect();
        self.array(at + 32, bones.len(), &table);
        self.put(at + 64, &[hint]);
        at
    }
    /// An object that is said to be at `at`.
    pub fn lost(&mut self, kind: &'static str, sign: u32, at: u32) {
        self.objects.push((at, kind, sign));
    }
    /// The way over the ground of a clip: x, y, z and the turn of each moment.
    pub fn way(&mut self, clip: usize, way: &[[f32; 4]]) -> usize {
        let at = self.object("hkaDefaultAnimatedReferenceFrame", 0x6d85_e445, 72);
        self.global.push([clip as u32 + 32, 2, at as u32]);
        self.array(at + 56, way.len(), &floats(&way.concat()));
        at
    }
    /// `long`: frames of a block.
    pub fn spline(
        &mut self,
        duration: f32,
        tracks: usize,
        frames: usize,
        long: usize,
        blocks: &[Vec<u8>],
    ) -> usize {
        let at = self.object("hkaSplineCompressedAnimation", 0x792e_e0bb, 176);
        self.put(at + 20, &duration.to_le_bytes());
        for (to, v) in [(24, tracks), (56, frames), (60, blocks.len()), (64, long)] {
            self.put(at + to, &(v as u32).to_le_bytes());
        }
        let (mut starts, mut data) = (vec![], vec![]);
        for b in blocks {
            starts.extend((data.len() as u32).to_le_bytes());
            data.extend(b);
            data.resize(data.len().next_multiple_of(16), 0u8);
        }
        self.array(at + 88, blocks.len(), &starts);
        self.array(at + 152, data.len(), &data);
        at
    }
    pub fn plain(&mut self, duration: f32, tracks: usize, places: &[[f32; 10]]) -> usize {
        let at = self.object("hkaInterleavedUncompressedAnimation", 0x930a_f031, 88);
        self.put(at + 20, &duration.to_le_bytes());
        self.put(at + 24, &(tracks as u32).to_le_bytes());
        let b: Vec<u8> = places.iter().flat_map(place).collect();
        self.array(at + 56, places.len(), &b);
        at
    }

    pub fn bytes(&self) -> Vec<u8> {
        let (mut names, mut at_name) = (vec![], std::collections::HashMap::new());
        for (_, kind, sign) in &self.objects {
            at_name.entry(*kind).or_insert_with(|| {
                names.extend(sign.to_le_bytes());
                names.push(9);
                let at = names.len() as u32;
                names.extend(kind.as_bytes());
                names.push(0);
                at
            });
        }
        names.resize(names.len().next_multiple_of(16), 0xFF);
        let four = |rows: Vec<u32>| -> Vec<u8> {
            let mut b: Vec<u8> = rows.iter().flat_map(|v| v.to_le_bytes()).collect();
            b.resize((b.len() + 4).next_multiple_of(16), 0xFF);
            b
        };
        let local = four(self.local.concat());
        let global = four(self.global.concat());
        let of = |o: &(u32, &str, u32)| [o.0, 0, at_name[o.1]];
        let virt = four(self.objects.iter().flat_map(of).collect());
        let mut data = self.data.clone();
        data.resize(data.len().next_multiple_of(16), 0);
        let mut out = vec![0x57, 0xE0, 0xE0, 0x57, 0x10, 0xC0, 0xC0, 0x10];
        out.extend([0u32, 8].iter().flat_map(|v| v.to_le_bytes()));
        out.extend([8, 1, 0, 1]);
        out.extend([3u32, 2, 0, 0, 0].iter().flat_map(|v| v.to_le_bytes()));
        out.extend(b"hk_2010.2.0-r1\0\xFF");
        out.resize(0x40, 0xFF);
        let first = 0x40 + 3 * 0x30;
        let ends = [
            data.len(),
            data.len() + local.len(),
            data.len() + local.len() + global.len(),
            data.len() + local.len() + global.len() + virt.len(),
        ];
        let end = ends[3];
        let n = names.len();
        for (name, start, ends) in [
            ("__classnames__", first, [n; 6]),
            ("__types__", first + n, [0; 6]),
            (
                "__data__",
                first + n,
                [ends[0], ends[1], ends[2], end, end, end],
            ),
        ] {
            let at = out.len();
            out.extend(name.as_bytes());
            out.resize(at + 19, 0);
            out.push(0xFF);
            out.extend((start as u32).to_le_bytes());
            ends.iter()
                .for_each(|e| out.extend((*e as u32).to_le_bytes()));
        }
        for part in [&names, &data, &local, &global, &virt] {
            out.extend(part);
        }
        out
    }
}

/// The parts of one block: what each track has, then the tracks, each part padded as Havok does.
#[derive(Default)]
pub struct Block {
    kinds: Vec<u8>,
    body: Vec<u8>,
}

impl Block {
    /// Forms, and the kinds of translation, turn and scale; `parts` are padded to 4 bytes.
    pub fn track(&mut self, kinds: [u8; 4], parts: &[&[u8]]) {
        self.kinds.extend(kinds);
        for p in parts {
            self.body.extend(*p);
            self.body.resize(self.body.len().next_multiple_of(4), 0);
        }
    }
    pub fn bytes(self) -> Vec<u8> {
        [self.kinds, self.body].concat()
    }
}

/// The head of a curve: how many points, its degree, its knots.
pub fn curve(points: u16, degree: u8, knots: &[u8]) -> Vec<u8> {
    assert_eq!(knots.len(), usize::from(points) + usize::from(degree) + 1);
    let mut b = (points - 1).to_le_bytes().to_vec();
    b.push(degree);
    b.extend(knots);
    b
}

pub fn floats(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// A turn in 5 bytes; the largest number is left out.
pub fn five(q: [f32; 4]) -> Vec<u8> {
    let (place, small, minus) = largest(q);
    let mut all = (place as u64) << 36 | u64::from(minus) << 38;
    for (i, v) in small.iter().enumerate() {
        all |= (((v / 0.000_345_436).round() as i64 + 2047) as u64) << (12 * i);
    }
    all.to_le_bytes()[..5].to_vec()
}

/// The same in 6 bytes.
pub fn six(q: [f32; 4]) -> Vec<u8> {
    let (place, small, minus) = largest(q);
    let mut n = small.map(|v| ((v / 0.000_043_161).round() as i32 + 16383) as u16);
    n[0] |= (place as u16 & 1) << 15;
    n[1] |= (place as u16 >> 1) << 15;
    n[2] |= u16::from(minus) << 15;
    n.iter().flat_map(|n| n.to_le_bytes()).collect()
}

fn largest(q: [f32; 4]) -> (usize, [f32; 3], bool) {
    let at = (0..4).max_by(|a, b| q[*a].abs().total_cmp(&q[*b].abs()));
    let at = at.unwrap();
    let rest: Vec<f32> = (0..4).filter(|i| *i != at).map(|i| q[i]).collect();
    (at, [rest[0], rest[1], rest[2]], q[at] < 0.0)
}
