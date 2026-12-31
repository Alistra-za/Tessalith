use texcore::dds::{from_dxgi, DdsPixelFormat as P, DDSCAPS2_CUBE_ALLFACES};

pub fn put(bytes: &mut [u8], at: usize, value: u32) {
    bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

pub fn formats() -> Vec<(P, bool)> {
    use P::*;
    let mut all = vec![
        Rgb8,
        La8,
        R16,
        R8,
        Rg8,
        Rgba16f,
        Rgba32f,
        Bgrx8,
        Bc4,
        Bc5,
        Bc1 { srgb: false },
        Bc2 { srgb: false },
        Bc3 { srgb: false },
        Bgra8 { srgb: false },
        Rgba8 { srgb: false },
    ]
    .into_iter()
    .map(|p| (p, false))
    .collect::<Vec<_>>();
    all.extend((1..=99).filter_map(from_dxgi).map(|p| (p, true)));
    all
}

pub fn fixture(p: P, dx: bool, cube: bool, w: u32, h: u32, n: usize) -> Vec<u8> {
    use P::*;
    let mut b = vec![0; if dx { 148 } else { 128 }];
    b[..4].copy_from_slice(b"DDS ");
    put(&mut b, 4, 124);
    let block = p.block_bytes().is_some();
    put(
        &mut b,
        8,
        0x1007 | if block { 0x80000 } else { 8 } | if n > 1 { 0x20000 } else { 0 },
    );
    put(&mut b, 12, h);
    put(&mut b, 16, w);
    put(
        &mut b,
        20,
        p.level_size(w, if block { h } else { 1 }) as u32,
    );
    put(&mut b, 28, n as u32);
    b[32..76].fill(0xad);
    put(&mut b, 76, 32);
    put(&mut b, 80, 4);
    put(&mut b, 108, 0x1000 | if n > 1 { 0x400008 } else { 0 });
    if cube {
        put(&mut b, 112, DDSCAPS2_CUBE_ALLFACES);
    }
    b[116..128].fill(0x79);
    if dx {
        b[84..88].copy_from_slice(b"DX10");
        for (i, v) in [p.dxgi(), 3, if cube { 4 } else { 0 }, 1, 2]
            .into_iter()
            .enumerate()
        {
            put(&mut b, 128 + 4 * i, v);
        }
    } else {
        let code = match p {
            Bc1 { .. } => *b"DXT1",
            Bc2 { .. } => *b"DXT3",
            Bc3 { .. } => *b"DXT5",
            Bc4 => *b"ATI1",
            Bc5 => *b"ATI2",
            Rgba16f => 113u32.to_le_bytes(),
            Rgba32f => 116u32.to_le_bytes(),
            _ => {
                let masks = match p {
                    R8 => [0xff, 0, 0, 0],
                    R16 => [0xffff, 0, 0, 0],
                    Rg8 => [0xff, 0xff00, 0, 0],
                    La8 => [0xff, 0, 0, 0xff00],
                    Rgba8 { .. } => [0xff, 0xff00, 0xff0000, 0xff000000],
                    Bgra8 { .. } => [0xff0000, 0xff00, 0xff, 0xff000000],
                    Bgrx8 | Rgb8 => [0xff0000, 0xff00, 0xff, 0],
                    _ => unreachable!(),
                };
                put(
                    &mut b,
                    80,
                    if matches!(p, R8 | R16 | La8) {
                        0x20000
                    } else {
                        0x40
                    } | u32::from(masks[3] != 0),
                );
                put(&mut b, 88, p.bytes_per_pixel() as u32 * 8);
                for (i, m) in masks.into_iter().enumerate() {
                    put(&mut b, 92 + 4 * i, m);
                }
                [0; 4]
            }
        };
        b[84..88].copy_from_slice(&code);
    }
    for face in 0..if cube { 6 } else { 1 } {
        for i in 0..n {
            let size = p.level_size((w >> i).max(1), (h >> i).max(1));
            b.extend((0..size).map(|j| (face * 37 + i * 11 + j) as u8));
        }
    }
    b
}
