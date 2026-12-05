//! Command-line argument parsing matching py-md-view (T6.1).

use crate::config::STYLES;
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq)]
pub struct Args {
    pub paths: Vec<PathBuf>,
    pub style: Option<String>,
    pub font: Option<String>,
    pub zoom: Option<f64>,
    pub no_watch: bool,
    pub no_mermaid: bool,
    pub register: bool,
    pub unregister: bool,
    pub fetch_assets: bool,
    pub force: bool,
    pub new_window: bool,
    pub debug: bool,
    pub help: bool,
    pub version: bool,
}

pub fn parse_args<I, T>(iter: I) -> Result<Args, String>
where
    I: IntoIterator<Item = T>,
    T: Into<String>,
{
    let mut paths = Vec::new();
    let mut style = None;
    let mut style_count = 0;
    let mut font = None;
    let mut zoom = None;
    let mut no_watch = false;
    let mut no_mermaid = false;
    let mut register = false;
    let mut unregister = false;
    let mut fetch_assets = false;
    let mut force = false;
    let mut new_window = false;
    let mut debug = false;
    let mut help = false;
    let mut version = false;

    let mut args = iter.into_iter().peekable();

    while let Some(arg) = args.next() {
        let s = arg.into();
        // `--opt=value` is the same as `--opt value`, as with argparse.
        let (name, inline) = match s.split_once('=') {
            Some((n, v)) if n.starts_with("--") => (n, Some(v.to_string())),
            _ => (s.as_str(), None),
        };
        let mut value = |opt: &str| {
            inline
                .clone()
                .or_else(|| args.next().map(Into::into))
                .ok_or_else(|| format!("{opt} requires an argument"))
        };
        match name {
            "--style" => {
                let val_str = value(name)?;
                if STYLES.contains(&val_str.as_str()) {
                    style = Some(val_str);
                    style_count += 1;
                } else {
                    return Err(format!(
                        "unknown style: {val_str} (allowed: {})",
                        STYLES.join(", ")
                    ));
                }
            }
            "--font" => {
                let val_str = value(name)?;
                if crate::config::FONTS.contains(&val_str.as_str()) {
                    font = Some(val_str);
                } else {
                    return Err(format!(
                        "unknown font: {val_str} (allowed: {})",
                        crate::config::FONTS.join(", ")
                    ));
                }
            }
            "--zoom" => {
                let val_str = value(name)?;
                let f: f64 = val_str
                    .parse()
                    .map_err(|_| format!("invalid zoom factor: {val_str}"))?;
                zoom = Some(f);
            }
            _ if inline.is_some() => {
                return Err(format!("{name}: does not take a value"));
            }
            "-h" | "--help" => help = true,
            "-v" | "--version" => version = true,
            "--no-watch" => no_watch = true,
            "--no-mermaid" => no_mermaid = true,
            "--register" => register = true,
            "--unregister" => unregister = true,
            "--fetch-assets" => fetch_assets = true,
            "--force" => force = true,
            "--new-window" => new_window = true,
            "--debug" => debug = true,
            "--light" => {
                style = Some("light".to_string());
                style_count += 1;
            }
            "--dark" => {
                style = Some("dark".to_string());
                style_count += 1;
            }
            "--github" => {
                style = Some("github".to_string());
                style_count += 1;
            }
            "--github-ext" => {
                style = Some("github-ext".to_string());
                style_count += 1;
            }
            other if other.starts_with('-') => {
                return Err(format!("unknown option: {other}"));
            }
            other => {
                paths.push(PathBuf::from(other));
            }
        }
    }

    if style_count > 1 {
        return Err("mutually exclusive style options specified".to_string());
    }

    Ok(Args {
        paths,
        style,
        font,
        zoom,
        no_watch,
        no_mermaid,
        register,
        unregister,
        fetch_assets,
        force,
        new_window,
        debug,
        help,
        version,
    })
}

/// Options that parse but have no effect yet, each with whether it stops the program.
///
/// `--register`, `--unregister` and `--fetch-assets` are whole commands that would otherwise
/// open a window instead, so they stop. `--no-mermaid` and `--new-window` ask for what is
/// harmless to ignore or already happens (diagrams still render, every launch is its own
/// window), so they only warn. `--force` only means something with
/// `--fetch-assets`, as in Python.
pub fn not_implemented(args: &Args) -> Vec<(&'static str, bool)> {
    [
        (args.register, "--register", true),
        (args.unregister, "--unregister", true),
        (args.fetch_assets, "--fetch-assets", true),
        (args.no_mermaid, "--no-mermaid", false),
        (args.new_window, "--new-window", false),
    ]
    .into_iter()
    .filter(|(set, _, _)| *set)
    .map(|(_, name, stops)| (name, stops))
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_extended_cli_flags() {
        let args = parse_args([
            "readme.md",
            "--dark",
            "--font",
            "mono",
            "--zoom",
            "1.5",
            "--no-watch",
            "--fetch-assets",
            "--force",
            "--new-window",
            "--debug",
        ])
        .unwrap();
        assert_eq!(args.paths, vec![PathBuf::from("readme.md")]);
        assert_eq!(args.style.as_deref(), Some("dark"));
        assert_eq!(args.font.as_deref(), Some("mono"));
        assert_eq!(args.zoom, Some(1.5));
        assert!(args.no_watch);
        assert!(args.fetch_assets);
        assert!(args.force);
        assert!(args.new_window);
        assert!(args.debug);
    }

    #[test]
    fn rejects_invalid_zoom() {
        assert!(parse_args(["--zoom", "abc"]).is_err());
    }

    #[test]
    fn rejects_mutually_exclusive_styles() {
        assert!(parse_args(["--dark", "--light"]).is_err());
        assert!(parse_args(["--style", "dark", "--github"]).is_err());
        assert_eq!(
            parse_args(["--dark"]).unwrap().style.as_deref(),
            Some("dark")
        );
    }

    #[test]
    fn validates_font() {
        assert!(parse_args(["--font", "mono"]).is_ok());
        assert!(parse_args(["--font", "invalid-font"]).is_err());
    }

    #[test]
    fn accepts_inline_values_with_the_same_validation() {
        let args = parse_args(["--zoom=1.5", "--style=dark", "--font=mono", "a.md"]).unwrap();
        assert_eq!(args.zoom, Some(1.5));
        assert_eq!(args.style.as_deref(), Some("dark"));
        assert_eq!(args.font.as_deref(), Some("mono"));
        assert_eq!(args.paths, vec![PathBuf::from("a.md")]);
        assert!(parse_args(["--zoom=abc"]).is_err());
        assert!(parse_args(["--zoom="]).is_err());
        assert!(parse_args(["--style=nope"]).is_err());
        assert!(parse_args(["--font=nope"]).is_err());
        assert!(parse_args(["--style=dark", "--light"]).is_err());
        // A flag given a value is an error, not silently accepted.
        assert!(parse_args(["--debug=1"]).is_err());
        // An `=` inside a file name is part of the name.
        assert_eq!(
            parse_args(["a=b.md"]).unwrap().paths,
            vec![PathBuf::from("a=b.md")]
        );
    }

    #[test]
    fn reports_options_that_do_nothing_yet() {
        let none = parse_args(["a.md", "--dark", "--debug"]).unwrap();
        assert!(not_implemented(&none).is_empty());
        for (flag, stops) in [
            ("--register", true),
            ("--unregister", true),
            ("--fetch-assets", true),
            ("--no-mermaid", false),
            ("--new-window", false),
        ] {
            let args = parse_args([flag]).unwrap();
            assert_eq!(not_implemented(&args), vec![(flag, stops)], "{flag}");
        }
        let both = parse_args(["--no-mermaid", "--register"]).unwrap();
        assert_eq!(
            not_implemented(&both),
            vec![("--register", true), ("--no-mermaid", false)]
        );
        // Implemented: no warning.
        assert!(not_implemented(&parse_args(["--no-watch"]).unwrap()).is_empty());
    }
}
