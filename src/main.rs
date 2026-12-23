//! md-view: a read-only desktop viewer for Markdown, Mermaid, CSV, SVG and images.

// No console window behind the viewer on Windows; `report` shows CLI output in a message box instead.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

use md_view::assets::{fetch_mermaid, FETCH_TIMEOUT};
use md_view::association::{register_command, unregister_command, Outcome};
use md_view::cli::{parse_args, resolve_paths, HELP};
use md_view::config::{data_dir, APP_NAME};
use md_view::host::run_host;
use md_view::instance::{launch, Launch};
use std::io::{self, Write};
use std::process::ExitCode;

/// Writes one line; a failed write is ignored, as there is nowhere left to report it.
fn write_line(out: &mut dyn Write, text: &str) {
    let _ = writeln!(out, "{text}");
}

/// Whether stdout and stderr exist. A Windows release build started without redirection has
/// neither; a parent that captures output gives it at least one.
#[cfg(windows)]
fn streams() -> (bool, bool) {
    use std::os::windows::io::AsRawHandle;
    (
        !io::stdout().as_raw_handle().is_null(),
        !io::stderr().as_raw_handle().is_null(),
    )
}

#[cfg(not(windows))]
fn streams() -> (bool, bool) {
    (true, true)
}

#[derive(Debug, PartialEq)]
enum Target {
    Stdout,
    Stderr,
    Dialog,
}

/// Errors go to stderr and the rest to stdout, falling back to whichever stream exists; a
/// message box only when neither does, so a script capturing output is never blocked.
fn target(error: bool, (stdout, stderr): (bool, bool)) -> Target {
    match (stdout, stderr) {
        (false, false) => Target::Dialog,
        (true, false) => Target::Stdout,
        (false, true) => Target::Stderr,
        (true, true) if error => Target::Stderr,
        (true, true) => Target::Stdout,
    }
}

/// Prints `text`, or shows it in a message box when there is no stream to print to.
fn report(text: &str, error: bool) {
    match target(error, streams()) {
        Target::Stdout => write_line(&mut io::stdout(), text),
        Target::Stderr => write_line(&mut io::stderr(), text),
        Target::Dialog => show_dialog(text, error),
    }
}

fn show_dialog(text: &str, error: bool) {
    let level = if error {
        rfd::MessageLevel::Error
    } else {
        rfd::MessageLevel::Info
    };
    rfd::MessageDialog::new()
        .set_title("md-view")
        .set_description(text)
        .set_level(level)
        .show();
}

fn main() -> ExitCode {
    // `args_os`: `args` panics on a file name that is not Unicode.
    let parsed = match parse_args(std::env::args_os().skip(1)) {
        Ok(p) => p,
        Err(e) => {
            report(&format!("error: {e}"), true);
            return ExitCode::FAILURE;
        }
    };

    if parsed.help {
        report(HELP, false);
        return ExitCode::SUCCESS;
    }

    if parsed.version {
        report(&format!("md-view {}", env!("CARGO_PKG_VERSION")), false);
        return ExitCode::SUCCESS;
    }

    // Like Python, these commands run instead of the window.
    let command = if parsed.register {
        Some(register_command())
    } else if parsed.unregister {
        Some(unregister_command())
    } else {
        None
    };
    if let Some(Outcome { text, code }) = command {
        report(&text, code != 0);
        return ExitCode::from(code);
    }

    if parsed.fetch_assets {
        // cli.py prints each line as it goes; without a console they are shown together.
        let mut held = Vec::new();
        let ok = fetch_mermaid(parsed.force, FETCH_TIMEOUT, &mut |line| {
            if target(true, streams()) == Target::Dialog {
                held.push(line.to_string());
            } else {
                report(line, true);
            }
        });
        if !held.is_empty() {
            show_dialog(
                &held.join(
                    "
",
                ),
                !ok,
            );
        }
        return if ok {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }

    let mut parsed = parsed;
    parsed.paths = match resolve_paths(&parsed.paths) {
        Ok(paths) => paths,
        Err(missing) => {
            report(
                &format!("{APP_NAME}: no such file: {}", missing.display()),
                true,
            );
            return ExitCode::FAILURE;
        }
    };
    let mut gone = |p: &std::path::Path| {
        report(&format!("{APP_NAME}: no such file: {}", p.display()), true);
    };
    let owner = match launch(&data_dir(), &mut parsed.paths, parsed.new_window, &mut gone) {
        Launch::HandedOff => return ExitCode::SUCCESS,
        Launch::NothingLeft => return ExitCode::FAILURE,
        Launch::Window(owner) => owner,
    };

    match run_host(parsed, owner) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            report(&format!("error: {e}"), true);
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Broken;

    impl Write for Broken {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::Error::new(io::ErrorKind::BrokenPipe, "closed"))
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_closed_output_does_not_panic() {
        write_line(&mut Broken, "md-view 0.1.0");
    }

    #[test]
    fn output_falls_back_to_the_stream_that_exists() {
        assert_eq!(target(true, (true, true)), Target::Stderr);
        assert_eq!(target(false, (true, true)), Target::Stdout);
        // A captured stdout with no stderr still receives the error.
        assert_eq!(target(true, (true, false)), Target::Stdout);
        assert_eq!(target(false, (false, true)), Target::Stderr);
        assert_eq!(target(true, (false, false)), Target::Dialog);
        assert_eq!(target(false, (false, false)), Target::Dialog);
    }

    #[test]
    fn tests_run_with_output_so_no_dialog_is_shown() {
        assert_ne!(target(true, streams()), Target::Dialog);
    }
}
