//! `pins::Mode::from_env` reads `SDC_ACCEPT_PINS` as it is set, so a present value that is not valid Unicode is
//! refused like any other value but `1`, never read as unset (RX-C16). A binary of its own, because the test sets a
//! process-wide variable.
#[path = "support/pins.rs"]
mod pins;

#[test]
fn a_non_unicode_accept_value_is_refused() {
    #[cfg(windows)]
    let v = {
        use std::os::windows::ffi::OsStringExt as _;
        std::ffi::OsString::from_wide(&[0xD800]) // a lone surrogate
    };
    #[cfg(unix)]
    let v = {
        use std::os::unix::ffi::OsStrExt as _;
        std::ffi::OsStr::from_bytes(&[0xFF]).to_os_string()
    };
    assert!(v.to_str().is_none(), "the fixture is not valid Unicode");
    std::env::set_var("SDC_ACCEPT_PINS", &v);
    let got = std::panic::catch_unwind(pins::Mode::from_env);
    std::env::remove_var("SDC_ACCEPT_PINS");
    let payload = got.expect_err("a non-Unicode SDC_ACCEPT_PINS was read as unset (check mode)");
    let text = payload
        .downcast_ref::<String>()
        .cloned()
        .unwrap_or_default();
    assert!(text.contains("must be 1 or unset"), "{text}");
}
