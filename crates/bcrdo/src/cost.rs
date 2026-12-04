//! LZ4 sequence cost and the prototype's per-symbol price in units of 1/255 bit.

pub(crate) const MAXL: usize = 16;
pub(crate) const MAX_SPANS: usize = (MAXL - 3) * (MAXL - 2) / 2;
const LIT: u32 = 8 * 255;
const MATCH: u32 = sequence_bytes(0, 4) as u32 * LIT;
pub(crate) const CONT: u32 = 8;

/// Encoded length of an LZ4 sequence. A final literal-only sequence has a match length of zero.
const fn sequence_bytes(literals: usize, matched: usize) -> usize {
    const fn extra(field: usize) -> usize {
        if field < 15 {
            0
        } else {
            1 + (field - 15) / 255
        }
    }
    1 + literals
        + extra(literals)
        + if matched == 0 {
            0
        } else {
            2 + extra(matched - 4)
        }
}

pub(crate) fn bits(rate: u32) -> f32 {
    rate as f32 * (1.0f32 / 255.0f32)
}

pub(crate) struct Parse {
    pub(crate) f: [u32; MAXL + 1],
    pub(crate) suf: [u32; MAXL + 1],
    pub(crate) tail: [Option<usize>; MAXL + 1],
    pub(crate) rate: u32,
    pub(crate) continuation: Option<usize>,
}

/// Forward and backward DP from the prototype's `core::run_unit`, including the original's continuation.
pub(crate) fn parse(
    l: usize,
    ml: &[usize; MAXL],
    mp: &[usize; MAXL],
    c0: usize,
    cont: Option<usize>,
) -> Parse {
    let mut f = [u32::MAX; MAXL + 1];
    f[0] = 0;
    for j in 1..=l {
        let mut v = f[j - 1] + LIT;
        if j <= c0 {
            v = v.min(j as u32 * CONT);
        }
        for i in 0..j {
            if j - i >= 4 && ml[i] >= j - i && f[i] != u32::MAX {
                v = v.min(f[i] + MATCH);
            }
        }
        f[j] = v;
    }
    let mut suf = [0u32; MAXL + 1];
    let mut tail: [Option<usize>; MAXL + 1] = [None; MAXL + 1];
    for i in (0..l).rev() {
        let mut v = LIT + suf[i + 1];
        let mut t = if i + 1 == l { None } else { tail[i + 1] };
        if ml[i] >= 4 {
            for m in 4..=ml[i] {
                let w = MATCH + suf[i + m];
                if w <= v {
                    v = w;
                    t = if i + m == l {
                        Some(mp[i] + m)
                    } else {
                        tail[i + m]
                    };
                }
            }
        }
        suf[i] = v;
        tail[i] = t;
    }
    let mut rate0 = suf[0];
    let mut tail0 = tail[0];
    for k in 1..=c0 {
        let w = k as u32 * CONT + suf[k];
        if w <= rate0 {
            rate0 = w;
            tail0 = if k == l {
                cont.map(|cs| cs + l)
            } else {
                tail[k]
            };
        }
    }
    Parse {
        f,
        suf,
        tail,
        rate: rate0,
        continuation: tail0,
    }
}

type Span = (u32, u8, u8);

/// Span ordering from the prototype's `core::run_unit`: lowest rate, longest match, earliest start.
pub(crate) fn spans<'a>(
    l: usize,
    f: &[u32; MAXL + 1],
    suf: &[u32; MAXL + 1],
    buf: &'a mut [Span; MAX_SPANS],
) -> &'a [Span] {
    let mut n = 0;
    for o in 0..=l - 4 {
        for len in 4..=l - o {
            buf[n] = (f[o] + MATCH + suf[o + len], o as u8, len as u8);
            n += 1;
        }
    }
    let order = &mut buf[..n];
    order.sort_unstable_by(|a, b| a.0.cmp(&b.0).then(b.2.cmp(&a.2)).then(a.1.cmp(&b.1)));
    order
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_sequence(out: &mut Vec<u8>, literals: &[u8], matched: usize) {
        fn field(out: &mut Vec<u8>, mut rest: usize) {
            while rest >= 255 {
                out.push(255);
                rest -= 255;
            }
            out.push(rest as u8);
        }

        let m = matched.saturating_sub(4);
        out.push(((literals.len().min(15) * 16) + m.min(15)) as u8);
        if literals.len() >= 15 {
            field(out, literals.len() - 15);
        }
        out.extend_from_slice(literals);
        if matched != 0 {
            out.extend_from_slice(&1u16.to_le_bytes());
            if m >= 15 {
                field(out, m - 15);
            }
        }
    }

    #[test]
    fn cost_is_exact_for_its_own_parse() {
        let sequences = [(14, 18), (15, 19), (270, 274), (5, 0)];
        let mut written = Vec::new();
        let mut price = 0;
        for (literals, matched) in sequences {
            write_sequence(&mut written, &[42; 270][..literals], matched);
            price += sequence_bytes(literals, matched);
        }
        assert_eq!(price, written.len());
        assert_eq!(sequence_bytes(15, 0), 17); // Hand value: token, extension byte, 15 literals.
        assert_eq!(sequence_bytes(0, 19), 4); // Hand value: token, two offset bytes, extension byte.
    }

    #[test]
    fn original_parse_accounts_for_matches_and_continuation() {
        let mut lengths = [0; MAXL];
        let mut sources = [0; MAXL];
        lengths[2] = 6;
        sources[2] = 27;
        let matched = parse(8, &lengths, &sources, 0, None);
        assert_eq!(matched.rate, 2 * LIT + MATCH);
        assert_eq!(matched.continuation, Some(33));
        let continued = parse(8, &lengths, &sources, 8, Some(10));
        assert_eq!(continued.rate, 8 * CONT);
        assert_eq!(continued.continuation, Some(18));
    }
}
