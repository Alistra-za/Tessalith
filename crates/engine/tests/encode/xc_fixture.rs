/// `exact_constant_fixture` generalised (Note LR, LR14): a channel with `Some(v)` is v on every texel, and the other
/// channels follow its cluster rule, drawn in channel order, with each centre's p-bit the other one the flat value
/// needs. Every `Some` holds the same value, 0 or 255. `[None, Some(g), None]` is `exact_constant_fixture(g, seed)`.
pub fn xc_fixture(seed: u32, flat: [Option<u8>; 3]) -> Vec<[u8; 4]> {
    let v = flat.into_iter().flatten().next().expect("a flat channel");
    assert!(
        flat.into_iter().flatten().all(|x| x == v) && (v == 0 || v == 255),
        "{flat:?}"
    );
    let free: Vec<usize> = (0..3).filter(|&c| flat[c].is_none()).collect();
    let mut s = seed;
    let mut next = move || {
        s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (s >> 24) as i32
    };
    let centre = |d: i32| {
        if v == 0 {
            255 - 2 * (d % 16)
        } else {
            2 * (d % 16)
        }
    };
    let mut px = vec![[v, v, v, 255]; 64 * 64];
    for k in 0..256 {
        let (bx, by) = (k % 16 * 4, k / 16 * 4);
        let kind = k % 4;
        let c: [Vec<i32>; 2] =
            std::array::from_fn(|_| free.iter().map(|_| centre(next())).collect());
        for t in 0..16 {
            let (x, y) = (t % 4, t / 4);
            let vals: Vec<i32> = match kind {
                1 if x < 2 => c[0].clone(),
                0 | 1 => c[x / 2].iter().map(|m| m + next() % 5 - 2).collect(),
                2 => {
                    let up = i32::from(next() % 3 == 0);
                    c[0].iter().map(|m| m + up).collect()
                }
                _ => c[0].clone(),
            };
            let p = &mut px[(by + y) * 64 + bx + x];
            for (&ch, m) in free.iter().zip(vals) {
                p[ch] = m.clamp(0, 255) as u8;
            }
        }
    }
    px
}
