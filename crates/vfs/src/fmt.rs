//! Text for sizes and times that the CLI and the GUI print the same way (Note IW).

/// "5.3 MiB", "148 B".
pub fn human(bytes: u64) -> String {
    const U: [&str; 4] = ["B", "KiB", "MiB", "GiB"];
    let mut v = bytes as f64;
    let mut i = 0;
    // 1023.95 of a unit prints as "1024.0", so it takes the next one.
    while v >= 1023.95 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{bytes} B")
    } else {
        format!("{v:.1} {}", U[i])
    }
}

fn unix_nanoseconds(t: std::time::SystemTime) -> i128 {
    match t.duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => d.as_nanos() as i128,
        Err(e) => -(e.duration().as_nanos() as i128),
    }
}

/// `YYYY-MM-DD HH:MM` in the local time zone, with that date's daylight saving when Windows can convert it.
#[cfg(windows)]
pub fn local_date_time(t: std::time::SystemTime) -> Option<String> {
    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
    /// FILETIME counts 100 ns ticks since 1601-01-01.
    const EPOCH_TICKS: i128 = 116_444_736_000_000_000;
    let ticks = u64::try_from(EPOCH_TICKS + unix_nanoseconds(t).div_euclid(100)).ok()?;
    let ft = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    // SAFETY: both calls only read the structs passed by pointer and write the ones passed for output; a null time
    // zone means the system's current one.
    let local = unsafe {
        let mut utc: SYSTEMTIME = std::mem::zeroed();
        let mut local: SYSTEMTIME = std::mem::zeroed();
        (FileTimeToSystemTime(&ft, &mut utc) != 0
            && SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) != 0)
            .then_some(local)
    }?;
    Some(format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        local.wYear, local.wMonth, local.wDay, local.wHour, local.wMinute
    ))
}

/// shortcut: UTC off Windows (the GUI ships for Windows only); use the platform's local time when it ships elsewhere.
#[cfg(not(windows))]
pub fn local_date_time(t: std::time::SystemTime) -> Option<String> {
    let s = unix_nanoseconds(t).div_euclid(1_000_000_000);
    // Days to a civil date (Howard Hinnant's algorithm).
    let z = s.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i128::from(month <= 2);
    Some(format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}",
        s.div_euclid(3600).rem_euclid(24),
        s.div_euclid(60).rem_euclid(60)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn human_sizes() {
        assert_eq!(human(148), "148 B");
        assert_eq!(human(1024), "1.0 KiB");
        assert_eq!(human(5 * 1024 * 1024 + 300 * 1024), "5.3 MiB");
        assert_eq!(human(3 << 30), "3.0 GiB");
        // Just below a unit it rounds to the unit, not to "1024.0" of the one before.
        assert_eq!(human(1023), "1023 B");
        assert_eq!(human(1_048_575), "1.0 MiB");
        assert_eq!(human((1 << 30) - 1), "1.0 GiB");
    }
}
