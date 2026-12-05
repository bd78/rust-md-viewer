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
        match s.as_str() {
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
            "--style" => {
                if let Some(val) = args.next() {
                    let val_str = val.into();
                    if STYLES.contains(&val_str.as_str()) {
                        style = Some(val_str);
                        style_count += 1;
                    } else {
                        return Err(format!(
                            "unknown style: {val_str} (allowed: {})",
                            STYLES.join(", ")
                        ));
                    }
                } else {
                    return Err("--style requires an argument".to_string());
                }
            }
            "--font" => {
                if let Some(val) = args.next() {
                    let val_str = val.into();
                    if crate::config::FONTS.contains(&val_str.as_str()) {
                        font = Some(val_str);
                    } else {
                        return Err(format!(
                            "unknown font: {val_str} (allowed: {})",
                            crate::config::FONTS.join(", ")
                        ));
                    }
                } else {
                    return Err("--font requires an argument".to_string());
                }
            }
            "--zoom" => {
                if let Some(val) = args.next() {
                    let val_str = val.into();
                    let f: f64 = val_str
                        .parse()
                        .map_err(|_| format!("invalid zoom factor: {val_str}"))?;
                    zoom = Some(f);
                } else {
                    return Err("--zoom requires an argument".to_string());
                }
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
}
