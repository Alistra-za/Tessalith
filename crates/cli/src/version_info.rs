//! The texts in the version resource of an exe. A file of its own, without a word of this crate, because the tests of both
//! programs include it through `#[path]`: they read their exe as `sdc` reads `tessalith.exe` (Note PX42).
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use windows_sys::Win32::Storage::FileSystem::{
    GetFileVersionInfoExW, GetFileVersionInfoSizeExW, VerQueryValueW, FILE_VER_GET_NEUTRAL,
};

fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain([0]).collect()
}

/// The texts `names` of the version resource in the block `winres::embed` writes; `None` for one that is not there.
pub fn resource<const N: usize>(path: &Path, names: [&str; N]) -> [Option<String>; N] {
    let file = wide(path.as_os_str());
    let mut unused = 0;
    // SAFETY: `file` ends with its zero, and `unused` is a live u32.
    let size =
        unsafe { GetFileVersionInfoSizeExW(FILE_VER_GET_NEUTRAL, file.as_ptr(), &mut unused) };
    // The structures in it are aligned to 32 bits.
    let mut block = vec![0u32; (size as usize).div_ceil(4)];
    let to = block.as_mut_ptr().cast();
    // SAFETY: `file` ends with its zero, and `to` has room for `size` bytes.
    let read = size > 0
        && unsafe { GetFileVersionInfoExW(FILE_VER_GET_NEUTRAL, file.as_ptr(), 0, size, to) } != 0;
    // SAFETY: any two u16 are a valid view of a u32.
    let (_, units, _) = unsafe { block.align_to::<u16>() };
    names.map(|name| {
        let key = wide(OsStr::new(&format!(r"\StringFileInfo\040904B0\{name}")));
        let (mut at, mut len) = (std::ptr::null_mut(), 0);
        // SAFETY: `block` holds what `GetFileVersionInfoExW` read, `key` ends with its zero, and the other two are live.
        let found = read
            && unsafe { VerQueryValueW(block.as_ptr().cast(), key.as_ptr(), &mut at, &mut len) }
                != 0;
        // The place and the length come from the file, so they are taken as an offset into `units`, which checks both.
        let from = (at as usize).checked_sub(units.as_ptr() as usize)? / 2;
        let text = units.get(from..).filter(|_| found)?.iter().copied();
        let text: Vec<u16> = text.take(len as usize).take_while(|c| *c != 0).collect();
        String::from_utf16(&text).ok()
    })
}
