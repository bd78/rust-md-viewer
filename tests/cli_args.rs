//! Command-line arguments the OS allows but UTF-8 does not, through the real binary.

use std::ffi::OsString;
use std::process::Command;

#[cfg(windows)]
fn not_unicode() -> OsString {
    use std::os::windows::ffi::OsStringExt;
    OsString::from_wide(&[0x61, 0xd800, 0x2e, 0x6d, 0x64])
}

#[cfg(unix)]
fn not_unicode() -> OsString {
    use std::os::unix::ffi::OsStringExt;
    OsString::from_vec(b"a\xff.md".to_vec())
}

#[test]
fn a_file_name_that_is_not_unicode_does_not_crash() {
    // `std::env::args()` panicked (exit 101) before anything was parsed.
    let run = |args: &[OsString]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_md-view"));
        command.args(args).output().unwrap()
    };
    let out = run(&[not_unicode(), "--version".into()]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    // The file does not exist: an ordinary error, not a panic.
    let out = run(&[not_unicode()]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("no such file"));
}
