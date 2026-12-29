//! LZ4 sequence cost and the prototype's per-symbol price in units of 1/255 bit.

pub(crate) const MAXL: usize = 16;
pub(crate) const MAX_SPANS: usize = (MAXL - 3) * (MAXL - 2) / 2;
const LIT: u32 = 8 * 255;
// A match of 4 to 16 bytes costs one token and two offset bytes.
const MATCH: u32 = 3 * LIT;
pub(crate) const CONT: u32 = 8;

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

    #[test]
    fn original_parse_accounts_for_matches_and_continuation() {
        let mut lengths = [0; MAXL];
        let mut sources = [0; MAXL];
        lengths[2] = 6;
        sources[2] = 27;
        let matched = parse(8, &lengths, &sources, 0, None);
        assert_eq!(matched.rate, 5 * LIT);
        assert_eq!(matched.continuation, Some(33));
        let continued = parse(8, &lengths, &sources, 8, Some(10));
        assert_eq!(continued.rate, 8 * CONT);
        assert_eq!(continued.continuation, Some(18));
    }
}
