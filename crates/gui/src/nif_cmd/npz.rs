//! The npz file of `export` and `set --npz` (Note KR): a zip of arrays as `numpy.savez_compressed` writes it and
//! `numpy.load` opens it without pickle.
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use flate2::{Compression, Crc};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};

/// Values of one array, or of all that a file gives.
pub const MOST: usize = 64 << 20;

#[derive(Debug, Clone, PartialEq)]
pub enum Data {
    F32(Vec<f32>),
    I32(Vec<i32>),
    Text(Vec<String>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Array {
    /// Without ".npy".
    pub name: String,
    /// Empty for a single value.
    pub shape: Vec<usize>,
    /// The last index changes fastest.
    pub data: Data,
}

/// Equal arrays give equal bytes. Refuses two of one name, and what a plain zip can't hold.
pub fn write(arrays: &[Array]) -> Result<Vec<u8>, String> {
    let too_much = || "more than an npz of this kind can hold (65,535 arrays, 4 GiB)".to_string();
    let count = u16::try_from(arrays.len()).map_err(|_| too_much())?;
    let mut names = HashSet::new();
    let (mut out, mut directory) = (vec![], vec![]);
    for a in arrays {
        if !names.insert(&a.name) {
            return Err(format!("two arrays would have the name {}", a.name));
        }
        let name = format!("{}.npy", a.name);
        let raw = npy(a)?;
        let at = u32::try_from(out.len()).map_err(|_| too_much())?;
        let mut crc = Crc::new();
        crc.update(&raw);
        let mut z = DeflateEncoder::new(vec![], Compression::fast());
        z.write_all(&raw).map_err(|e| e.to_string())?;
        let packed = z.finish().map_err(|e| e.to_string())?;
        // Version, flags (bit 11: the name is UTF-8), deflate, no time, 1980-01-01.
        let mut head = vec![];
        for v in [20u16, if name.is_ascii() { 0 } else { 1 << 11 }, 8, 0, 0x21] {
            head.extend(v.to_le_bytes());
        }
        head.extend(crc.sum().to_le_bytes());
        for n in [packed.len(), raw.len()] {
            let n = u32::try_from(n).map_err(|_| too_much())?;
            head.extend(n.to_le_bytes());
        }
        let len = u16::try_from(name.len()).map_err(|_| format!("too long a name: {name}"))?;
        head.extend(len.to_le_bytes());
        head.extend([0, 0]);
        out.extend(b"PK\x03\x04");
        out.extend(&head);
        out.extend(name.as_bytes());
        out.extend(packed);
        directory.extend(b"PK\x01\x02\x14\0");
        directory.extend(&head);
        // Comment, disk, attributes.
        directory.extend([0; 10]);
        directory.extend(at.to_le_bytes());
        directory.extend(name.as_bytes());
    }
    let ends = [directory.len(), out.len()].map(|n| u32::try_from(n).map_err(|_| too_much()));
    out.extend(directory);
    out.extend(b"PK\x05\x06\0\0\0\0");
    out.extend([count.to_le_bytes(); 2].concat());
    for n in ends {
        out.extend(n?.to_le_bytes());
    }
    out.extend([0, 0]);
    Ok(out)
}

/// The array as an `.npy` file: a header padded to 64 bytes, then the values.
fn npy(a: &Array) -> Result<Vec<u8>, String> {
    let (descr, len) = match &a.data {
        Data::F32(v) => ("<f4".to_string(), v.len()),
        Data::I32(v) => ("<i4".to_string(), v.len()),
        Data::Text(v) => {
            let most = v.iter().map(|t| t.chars().count()).max();
            (format!("<U{}", most.unwrap_or(0).max(1)), v.len())
        }
    };
    let wide = descr.strip_prefix("<U").and_then(|n| n.parse().ok());
    let values = len.saturating_mul(wide.unwrap_or(1));
    if values > MOST || a.shape.iter().product::<usize>() != len {
        return Err(format!("{}: {len} values, shape {:?}", a.name, a.shape));
    }
    let mut shape: String = a.shape.iter().map(|n| format!("{n}, ")).collect();
    shape.truncate(
        shape
            .len()
            .saturating_sub(if a.shape.len() == 1 { 1 } else { 2 }),
    );
    let mut head = format!("{{'descr': '{descr}', 'fortran_order': False, 'shape': ({shape}), }}");
    // numpy leaves room for the first number to grow to 21 digits, then fills up to 64 with 10 bytes before the header
    // and a newline behind it.
    let grow = a.shape.first().map_or(0, |n| 21 - n.to_string().len());
    let pad = grow + 64 - (head.len() + grow + 11) % 64;
    head.push_str(&" ".repeat(pad));
    head.push('\n');
    let mut out = b"\x93NUMPY\x01\x00".to_vec();
    let n = u16::try_from(head.len()).map_err(|_| format!("{}: too long a header", a.name))?;
    out.extend(n.to_le_bytes());
    out.extend(head.as_bytes());
    match &a.data {
        Data::F32(v) => out.extend(v.iter().flat_map(|x| x.to_le_bytes())),
        Data::I32(v) => out.extend(v.iter().flat_map(|x| x.to_le_bytes())),
        Data::Text(v) => {
            let wide: usize = descr[2..].parse().unwrap_or(1);
            for t in v {
                let chars = t.chars().map(u32::from).chain(std::iter::repeat(0));
                out.extend(chars.take(wide).flat_map(u32::to_le_bytes));
            }
        }
    }
    Ok(out)
}

/// An npz file; its arrays are unpacked one by one.
pub struct Npz<'a> {
    entries: HashMap<String, Entry<'a>>,
    /// Of the arrays, without ".npy", in the order of the file.
    pub names: Vec<String>,
}

impl<'a> Npz<'a> {
    pub fn open(b: &'a [u8]) -> Result<Npz<'a>, String> {
        let (mut entries, mut names) = (HashMap::new(), vec![]);
        for (name, e) in directory(b).ok_or("not a zip file, or a damaged one")? {
            let Some(name) = name.strip_suffix(".npy") else {
                continue;
            };
            if entries.insert(name.to_string(), e).is_some() {
                return Err(format!("{name}: it is in there twice"));
            }
            names.push(name.to_string());
        }
        Ok(Npz { entries, names })
    }

    /// Refused when it has more than `most` values or letters. float64 becomes float32, and Fortran order the usual one.
    pub fn get(&self, name: &str, most: usize) -> Result<Option<Array>, String> {
        let Some(e) = self.entries.get(name) else {
            return Ok(None);
        };
        let (shape, data) = unpack(e, most).map_err(|why| format!("{name}: {why}"))?;
        let name = name.to_string();
        Ok(Some(Array { name, shape, data }))
    }
}

struct Entry<'a> {
    deflated: bool,
    crc: u32,
    /// Its size unpacked, as the directory says.
    size: usize,
    packed: &'a [u8],
}

fn number(b: &[u8], at: usize, len: usize) -> Option<usize> {
    let v = b.get(at..at.checked_add(len)?)?;
    Some(v.iter().rev().fold(0, |n, x| n << 8 | usize::from(*x)))
}

/// The directory at the end, because numpy leaves the sizes out of the local headers. It must fill its place exactly,
/// and the local headers must have the same names, or a changed byte would rename an array without a word.
fn directory(b: &[u8]) -> Option<Vec<(String, Entry<'_>)>> {
    // The end record: 22 bytes and a comment, whose length it says.
    let first = b.len().saturating_sub(22 + 0xFFFF);
    let end = (first..=b.len().checked_sub(22)?).rev().find(|at| {
        b[*at..].starts_with(b"PK\x05\x06") && number(b, at + 20, 2) == Some(b.len() - at - 22)
    })?;
    let (count, size) = (number(b, end + 10, 2)?, number(b, end + 12, 4)?);
    let start = number(b, end + 16, 4)?;
    if start.checked_add(size)? != end {
        return None;
    }
    let mut at = start;
    let mut out = vec![];
    for _ in 0..count {
        let h = b.get(at..at + 46)?;
        let n = |i, len| number(h, i, len);
        let (flags, method, name) = (n(8, 2)?, n(10, 2)?, n(28, 2)?);
        if !h.starts_with(b"PK\x01\x02") || flags & 1 != 0 || !matches!(method, 0 | 8) {
            return None;
        }
        let raw = b.get(at + 46..at + 46 + name)?;
        let local = n(42, 4)?;
        let l = b.get(local..local.checked_add(30)?)?;
        let named = local + 30..local + 30 + number(l, 26, 2)?;
        let body = named.end + number(l, 28, 2)?;
        if !l.starts_with(b"PK\x03\x04") || b.get(named)? != raw {
            return None;
        }
        let packed = b.get(body..body.checked_add(n(20, 4)?)?)?;
        let entry = Entry {
            deflated: method == 8,
            crc: n(16, 4)? as u32,
            size: n(24, 4)?,
            packed,
        };
        out.push((String::from_utf8(raw.to_vec()).ok()?, entry));
        at += 46 + name + n(30, 2)? + n(32, 2)?;
    }
    (at == end).then_some(out)
}

fn unpack(e: &Entry, most: usize) -> Result<(Vec<usize>, Data), String> {
    let mut from: Box<dyn Read + '_> = match e.deflated {
        true => Box::new(DeflateDecoder::new(e.packed)),
        false => Box::new(e.packed),
    };
    let mut head = vec![];
    let mut take = |n: usize| {
        let mut v = vec![];
        let read = from.by_ref().take(n as u64).read_to_end(&mut v);
        read.map_err(|e| e.to_string())?;
        match v.len() == n {
            true => Ok(v),
            false => Err("it is cut off".to_string()),
        }
    };
    head.extend(take(8)?);
    if !head.starts_with(b"\x93NUMPY") {
        return Err("not a numpy array".into());
    }
    // Version 1 has 2 bytes for the length, 2 and 3 have 4.
    let len = take(if head[6] == 1 { 2 } else { 4 })?;
    let n = number(&len, 0, len.len()).filter(|n| *n <= 0xFFFF);
    head.extend(len);
    let text = take(n.ok_or("too long a header")?)?;
    head.extend(&text);
    let text = String::from_utf8(text).map_err(|_| "not a numpy header")?;
    let (descr, fortran, shape) = header(&text).ok_or("not a numpy header")?;
    let count = shape.iter().try_fold(1usize, |n, d| n.checked_mul(*d));
    // Bytes of a value, and how many it counts for.
    let (wide, letters) = match descr.strip_prefix("<U").map(str::parse::<usize>) {
        Some(n) => {
            let n = n.unwrap_or(usize::MAX);
            (n.saturating_mul(4), n.max(1))
        }
        None => match descr.as_str() {
            "<f4" | "<i4" => (4, 1),
            "<f8" => (8, 1),
            other => {
                return Err(format!(
                "its type is {other}; save it as float32 (int32 for whole numbers), little-endian"
            ))
            }
        },
    };
    let values = count.and_then(|c| c.checked_mul(letters));
    if values.is_none_or(|v| v > most) {
        return Err(format!("more than {most} values"));
    }
    let count = count.unwrap_or(0);
    let bytes = count * wide;
    if head.len().checked_add(bytes) != Some(e.size) {
        return Err(format!("its size isn't that of its shape, {shape:?}"));
    }
    let v = take(bytes)?;
    let mut crc = Crc::new();
    crc.update(&head);
    crc.update(&v);
    if crc.sum() != e.crc {
        return Err("it is damaged".into());
    }
    let four = || v.as_chunks().0.iter().copied();
    let turn = |shape: &[usize]| fortran && shape.len() > 1;
    let data = match descr.as_str() {
        "<f4" => Data::F32(four().map(f32::from_le_bytes).collect()),
        "<f8" => {
            let all = v.as_chunks().0.iter();
            Data::F32(all.map(|x| f64::from_le_bytes(*x) as f32).collect())
        }
        "<i4" => Data::I32(four().map(i32::from_le_bytes).collect()),
        _ => {
            let one = |t: &[u8]| -> Option<String> {
                let c = t.as_chunks().0.iter();
                let t: Option<String> = c.map(|x| char::from_u32(u32::from_le_bytes(*x))).collect();
                Some(t?.trim_end_matches('\0').to_string())
            };
            let texts = match wide {
                0 => vec![Some(String::new()); count],
                w => v.chunks_exact(w).map(one).collect(),
            };
            let texts: Option<Vec<String>> = texts.into_iter().collect();
            Data::Text(texts.ok_or("a text in it isn't Unicode")?)
        }
    };
    let data = match (turn(&shape), data) {
        (false, d) => d,
        (true, Data::F32(v)) => Data::F32(turned(&v, &shape)),
        (true, Data::I32(v)) => Data::I32(turned(&v, &shape)),
        (true, Data::Text(v)) => Data::Text(turned(&v, &shape)),
    };
    Ok((shape, data))
}

/// The type, whether it is in Fortran order, and the shape, out of the Python text of a header.
fn header(text: &str) -> Option<(String, bool, Vec<usize>)> {
    let after = |key: &str| {
        let at = text.find(&format!("'{key}'"))? + key.len() + 2;
        Some(text[at..].trim_start().strip_prefix(':')?.trim_start())
    };
    let descr = after("descr")?;
    let descr = match descr.strip_prefix('\'') {
        Some(d) => d.split('\'').next()?,
        None => "a structure",
    };
    let fortran = after("fortran_order")?;
    let fortran = match (fortran.starts_with("True"), fortran.starts_with("False")) {
        (false, false) => return None,
        (t, _) => t,
    };
    let shape = after("shape")?.strip_prefix('(')?;
    let shape = shape[..shape.find(')')?].split(',').map(str::trim);
    let shape = shape.filter(|n| !n.is_empty()).map(|n| n.parse().ok());
    let shape: Vec<usize> = shape.collect::<Option<_>>()?;
    // As many as numpy took before 2.0.
    (shape.len() <= 32).then(|| (descr.to_string(), fortran, shape))
}

/// From first index fastest to last index fastest.
fn turned<T: Clone>(v: &[T], shape: &[usize]) -> Vec<T> {
    let place = |mut i: usize| {
        let mut step = v.len();
        shape.iter().rev().fold(0, |at, n| {
            step /= n;
            let k = i % n;
            i /= n;
            at + k * step
        })
    };
    (0..v.len()).map(|i| v[place(i)].clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Made with numpy 2.5.3, `savez` and `savez_compressed`:
    // a_c=np.array([[0,.25,.5,.75],[1,0,1,0],[.1,.2,.3,.4]],np.float32).T, a_v=np.array([[1,2,3],[4,5,.1]],np.float64),
    // names=np.array(['Hé','abc']), a_eye=np.array([0,1],np.float32), a_t=np.array([[0,1,2]],np.int64),
    // extra=np.array([1j],np.complex64), one=np.array('text')
    const FILES: [&[u8]; 2] = [
        include_bytes!("../../tests/fixtures/numpy_savez.npz"),
        include_bytes!("../../tests/fixtures/numpy_compressed.npz"),
    ];

    fn read(b: &[u8], wanted: &dyn Fn(&str) -> bool, most: usize) -> Result<Vec<Array>, String> {
        let npz = Npz::open(b)?;
        let names = npz.names.iter().filter(|n| wanted(n));
        names
            .map(|n| npz.get(n, most).map(|a| a.unwrap()))
            .collect()
    }

    fn array(name: &str, shape: &[usize], data: Data) -> Array {
        Array {
            name: name.into(),
            shape: shape.into(),
            data,
        }
    }

    fn text(v: &[&str]) -> Data {
        Data::Text(v.iter().map(|t| t.to_string()).collect())
    }

    fn six() -> Array {
        let v = vec![0.0, 1.5, -2.0, 3.0, 4.0, 5.0];
        array("a_v", &[2, 3], Data::F32(v))
    }

    fn known(name: &str) -> bool {
        !matches!(name, "extra" | "a_t")
    }

    #[test]
    fn an_array_is_what_numpy_writes() {
        let b = npy(&six()).unwrap();
        let mut head = b"\x93NUMPY\x01\x00\x76\x00".to_vec();
        head.extend(b"{'descr': '<f4', 'fortran_order': False, 'shape': (2, 3), }");
        head.resize(127, b' ');
        head.push(b'\n');
        assert_eq!(&b[..128], &head[..]);
        assert_eq!(b.len(), 128 + 24);
        // The arrays of the fixture that are stored as we write them, byte for byte.
        let stored = |name: &str| {
            let all = directory(FILES[0]).unwrap();
            let e = all.into_iter().find(|e| e.0 == name).unwrap();
            e.1.packed.to_vec()
        };
        let eye = array("a_eye", &[2], Data::F32(vec![0.0, 1.0]));
        assert!(npy(&eye).unwrap() == stored("a_eye.npy"));
        let names = array("names", &[2], text(&["H\u{e9}", "abc"]));
        assert!(npy(&names).unwrap() == stored("names.npy"));
        let one = array("one", &[], text(&["text"]));
        assert!(npy(&one).unwrap() == stored("one.npy"));
    }

    #[test]
    fn numpy_files_read_back() {
        let c = [0.0, 1.0, 0.1, 0.25, 0.0, 0.2, 0.5, 1.0, 0.3, 0.75, 0.0, 0.4];
        let want = [
            array("a_c", &[4, 3], Data::F32(c.to_vec())),
            array(
                "a_v",
                &[2, 3],
                Data::F32(vec![1.0, 2.0, 3.0, 4.0, 5.0, 0.1]),
            ),
            array("names", &[2], text(&["H\u{e9}", "abc"])),
            array("a_eye", &[2], Data::F32(vec![0.0, 1.0])),
            array("one", &[], text(&["text"])),
        ];
        for b in FILES {
            assert_eq!(read(b, &known, 12).unwrap(), want);
            assert!(read(b, &known, 11)
                .unwrap_err()
                .contains("a_c: more than 11"));
        }
    }

    #[test]
    fn what_we_write_reads_back() {
        let all = [
            six(),
            array("a/b:0@#1_t", &[1, 3], Data::I32(vec![-1, 0, i32::MAX])),
            array("H\u{e9}", &[0, 3], Data::F32(vec![])),
            array("none", &[0], text(&[])),
            array("one", &[], text(&[""])),
        ];
        let b = write(&all).unwrap();
        assert_eq!(read(&b, &|_| true, MOST).unwrap(), all);
        assert!(b == write(&all).unwrap(), "twice the same bytes");
        assert_eq!(read(&write(&[]).unwrap(), &|_| true, MOST).unwrap(), []);
    }

    #[test]
    fn a_wanted_one_of_another_type_is_named() {
        for b in FILES {
            let e = read(b, &|n| n == "extra", MOST).unwrap_err();
            assert!(e.contains("extra") && e.contains("<c8"), "{e}");
            let e = read(b, &|n| n == "a_t", MOST).unwrap_err();
            assert!(e.contains("a_t") && e.contains("<i8"), "{e}");
        }
    }

    /// One stored array with a header of our own.
    fn made(header: &str, body: &[u8]) -> Vec<u8> {
        let mut b = write(&[six()]).unwrap();
        let mut raw = b"\x93NUMPY\x01\x00".to_vec();
        raw.extend((header.len() as u16).to_le_bytes());
        raw.extend(header.as_bytes());
        raw.extend(body);
        let mut crc = Crc::new();
        crc.update(&raw);
        let n = (raw.len() as u32).to_le_bytes();
        let sizes = [&crc.sum().to_le_bytes()[..], &n, &n].concat();
        // The local header is 30 bytes and "a_v.npy".
        let mut local = b[..37].to_vec();
        local[8] = 0;
        local[14..26].copy_from_slice(&sizes);
        let at = b.len() - 22 - 53;
        let mut directory = b.split_off(at);
        directory[10] = 0;
        directory[16..28].copy_from_slice(&sizes);
        let start = (local.len() + raw.len()) as u32;
        directory[53 + 16..53 + 20].copy_from_slice(&start.to_le_bytes());
        [local, raw, directory].concat()
    }

    fn head(descr: &str, fortran: &str, shape: &str) -> String {
        format!("{{'descr': '{descr}', 'fortran_order': {fortran}, 'shape': {shape}, }}\n")
    }

    /// Little in the file, much in memory.
    #[test]
    fn a_small_file_stays_small() {
        let shape = "1, ".repeat(33);
        let of =
            |descr, shape: &str| read(&made(&head(descr, "True", shape), &[0; 4]), &|_| true, 100);
        assert!(of("<f4", &format!("({shape})"))
            .unwrap_err()
            .contains("header"));
        assert!(of("<f4", &format!("({})", &shape[3..])).is_ok());
        assert!(of("<U0", "(101,)").unwrap_err().contains("more than 100"));
        assert!(of("<U1", "(1,)").is_ok());
        let wide = "x".repeat(1 << 20);
        let texts = vec![&wide[..]; 65];
        assert!(npy(&array("a", &[65], text(&texts))).is_err());
    }

    /// Without the flag numpy takes it for another name.
    #[test]
    fn a_name_beyond_ascii_says_so() {
        let of = |name: &str| write(&[array(name, &[0], text(&[]))]).unwrap();
        assert_eq!((of("H\u{e9}")[7], of("He")[7]), (8, 0));
    }

    #[test]
    fn fortran_order_of_three_dimensions() {
        let body: Vec<u8> = (0..24i32).flat_map(i32::to_le_bytes).collect();
        let b = made(&head("<i4", "True", "(2, 3, 4)"), &body);
        let Data::I32(v) = &read(&b, &|_| true, MOST).unwrap()[0].data else {
            panic!()
        };
        // Value (i, j, k) is i + 2 j + 6 k.
        assert_eq!(v[..5], [0, 6, 12, 18, 2]);
        assert_eq!(v[23], 23);
    }

    #[test]
    fn cut_and_garbled_files_are_errors() {
        for b in FILES {
            let whole = read(b, &known, MOST).unwrap();
            for n in 0..b.len() {
                assert!(read(&b[..n], &known, MOST).is_err(), "the first {n} bytes");
            }
            let start = number(b, b.len() - 6, 4).unwrap();
            for i in start..b.len() {
                for bit in 0..8 {
                    let mut c = b.to_vec();
                    c[i] ^= 1 << bit;
                    if let Ok(got) = read(&c, &known, MOST) {
                        assert_eq!(got, whole, "byte {i}, bit {bit}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_changed_value_is_an_error() {
        let mut b = FILES[0].to_vec();
        let ones = 1f32.to_le_bytes();
        let at = b.windows(4).position(|w| w == ones).unwrap();
        b[at] = 1;
        assert!(read(&b, &known, MOST).unwrap_err().contains("damaged"));
    }

    #[test]
    fn a_header_that_promises_too_much_is_an_error() {
        let of = |descr, shape| {
            read(
                &made(&head(descr, "False", shape), &[0; 10]),
                &|_| true,
                MOST,
            )
        };
        for (descr, shape) in [
            ("<f4", "(4000000000, 4)"),
            ("<f4", "(67108865,)"),
            ("<f4", "(18446744073709551615, 18446744073709551615)"),
            ("<U67108865", "(1,)"),
            ("<U4611686018427387904", "(4,)"),
        ] {
            let e = of(descr, shape).unwrap_err();
            assert!(e.contains("more than 67108864"), "{descr} {shape}: {e}");
        }
        assert!(of("<f4", "(67108864,)").unwrap_err().contains("its shape"));
        assert!(of("<U0", "(1000000000,)").is_err());
        assert!(of("<f4", "(2,").is_err());
        assert!(
            of("<f4", "(0, 4000000000000)").is_err(),
            "10 bytes too many"
        );
    }

    #[test]
    fn equal_names_are_refused() {
        assert!(write(&[six(), six()]).unwrap_err().contains("a_v"));
        let wrong = array("a", &[2], Data::F32(vec![0.0]));
        assert!(write(&[wrong]).is_err());
        // In a file from outside: rename "a_u" in both places.
        let mut other = six();
        other.name = "a_u".into();
        let mut b = write(&[six(), other]).unwrap();
        for i in 0..b.len() - 7 {
            if &b[i..i + 7] == b"a_u.npy" {
                b[i + 2] = b'v';
            }
        }
        assert!(read(&b, &|_| true, MOST).unwrap_err().contains("twice"));
    }
}
