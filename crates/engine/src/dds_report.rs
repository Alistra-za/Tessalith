//! Read-only DDS reports for inspect and project status.
use crate::dds::{
    check_header, read_dds, read_dds_header, DdsFile, DdsPixelFormat, DDS_HEADER_MAX,
};
use crate::decode::{decode_level, Decoded};
use crate::reports::{
    DdsHeaderInfo, DdsInfo, DdsInfoKind, DdsMipInfo, DdsUnreadable, REPORT_SCHEMA,
};
use crate::validate::alpha::alpha_stats;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;

/// Formats whose decoded RGBA carries a meaningful alpha channel.
pub fn carries_alpha(f: DdsPixelFormat) -> bool {
    use DdsPixelFormat::*;
    matches!(
        f,
        Bc1 { .. }
            | Bc2 { .. }
            | Bc3 { .. }
            | Bc7 { .. }
            | Rgba8 { .. }
            | Bgra8 { .. }
            | Rgba16f
            | Rgba32f
    )
}

/// `("Bc7", Some(false))`: the format's name and, where it has one, its `_SRGB` tag.
pub fn format_name(f: DdsPixelFormat) -> (String, Option<bool>) {
    match serde_json::to_value(f) {
        Ok(Value::String(s)) => (s, None),
        Ok(Value::Object(m)) => m.into_iter().next().map_or_else(
            || (format!("{f:?}"), None),
            |(k, v)| (k, v.get("srgb").and_then(Value::as_bool)),
        ),
        _ => (format!("{f:?}"), None),
    }
}

#[cfg(feature = "test-hooks")]
thread_local! {
    /// DDS files `read_file` read on this thread.
    pub static WHOLE_READS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// The original bytes and parsed DDS for validation or a named report.
pub fn read_file(path: &Path) -> Result<(Vec<u8>, DdsFile), String> {
    #[cfg(feature = "test-hooks")]
    WHOLE_READS.with(|n| n.set(n.get() + 1));
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let file = read_dds(&bytes).map_err(|e| e.to_string())?;
    Ok((bytes, file))
}

fn header_issues(path: &str, file: &DdsFile) -> Vec<String> {
    let mut issues = check_header(file);
    issues.extend(crate::cube::checks::inspect_issues(path, file));
    issues
}

/// The header issues of a DDS, or why it can't be read, as [`dds_info`] finds them. Reads the header and, for a 1x1 cube, the +Y texel.
pub fn dds_issues(path: &Path) -> Result<Vec<String>, String> {
    use std::io::Read;
    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let len = file.metadata().map_err(|e| e.to_string())?.len();
    let mut head = Vec::with_capacity(DDS_HEADER_MAX);
    file.by_ref()
        .take(DDS_HEADER_MAX as u64)
        .read_to_end(&mut head)
        .map_err(|e| e.to_string())?;
    let mut dds = read_dds_header(&head, len).map_err(|e| e.to_string())?;
    // Marker detection looks at +Y. A legacy header read can already include this texel.
    if dds.is_cubemap && (dds.width, dds.height) == (1, 1) {
        let offset = dds.payload_offset();
        let end = offset + dds.surfaces()[2].2.end;
        if head.len() < end {
            let from = head.len();
            head.resize(end, 0);
            file.read_exact(&mut head[from..])
                .map_err(|e| e.to_string())?;
        }
        dds.data = head.split_off(offset);
    }
    Ok(header_issues(&path.to_string_lossy(), &dds))
}

/// The `dds_info` object for one file: header facts and per-mip decoded-alpha statistics.
pub fn dds_info(path: &Path) -> DdsInfo {
    let path_s = path.to_string_lossy().replace('\\', "/");
    let file = match read_file(path) {
        Ok((_, f)) => f,
        Err(error) => {
            return DdsInfo::Unreadable(DdsUnreadable {
                target: None,
                kind: DdsInfoKind::DdsInfo,
                schema: REPORT_SCHEMA,
                path: path_s,
                error,
            })
        }
    };
    let mips: Vec<DdsMipInfo> = file
        .levels
        .iter()
        .map(|(w, h, r)| {
            let mut m = DdsMipInfo {
                width: *w,
                height: *h,
                alpha: None,
                decode_error: None,
            };
            if carries_alpha(file.format) {
                match decode_level(file.format, *w, *h, &file.data[r.clone()]) {
                    Ok(Decoded::Ldr(px)) => m.alpha = Some(alpha_stats(&px)),
                    Ok(Decoded::Hdr(_)) => {}
                    Err(e) => m.decode_error = Some(e.to_string()),
                }
            }
            m
        })
        .collect();
    let (format, srgb) = format_name(file.format);
    DdsInfo::Info(DdsHeaderInfo {
        target: None,
        kind: DdsInfoKind::DdsInfo,
        schema: REPORT_SCHEMA,
        path: path_s.clone(),
        format,
        srgb,
        header: file.header_kind,
        width: file.width,
        height: file.height,
        mip_count: file.mip_count,
        cubemap: file.is_cubemap,
        header_issues: header_issues(&path_s, &file),
        mips,
    })
}

/// The DDS files found in a folder.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DdsFiles {
    pub count: usize,
    pub unreadable: usize,
    pub issues: usize,
    /// One for each file with a problem.
    pub rows: Vec<String>,
}

impl DdsFiles {
    /// One more: its header issues, or why it can't be read. Runs once for each file: `name` only for one with a problem.
    pub fn add(&mut self, name: impl Fn() -> String, issues: Result<Vec<String>, String>) {
        self.count += 1;
        match issues {
            Err(error) => {
                self.unreadable += 1;
                self.rows
                    .push(format!("{}: cannot be read: {error}", name()));
            }
            Ok(issues) if !issues.is_empty() => {
                self.issues += 1;
                let issues = issues.join("; ");
                self.rows
                    .push(format!("{}: header issue: {issues}", name()));
            }
            Ok(_) => {}
        }
    }
}
