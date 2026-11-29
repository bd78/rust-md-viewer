//! md-view: a read-only desktop viewer for Markdown, Mermaid, CSV, SVG and images.

#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

use md_view::cli::parse_args;
use md_view::host::run_host;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let parsed = match parse_args(args.into_iter().skip(1)) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::FAILURE;
        }
    };

    if parsed.help {
        println!(
            "md-view {} — read-only document viewer",
            env!("CARGO_PKG_VERSION")
        );
        println!("Usage: md-view [OPTIONS] [FILES...]");
        return ExitCode::SUCCESS;
    }

    if parsed.version {
        println!("md-view {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }

    match run_host(parsed) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}
