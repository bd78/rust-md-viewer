//! Command-line argument parsing matching py-md-view (T6.1).

use crate::config::STYLES;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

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
    T: Into<OsString>,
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
        let arg: OsString = arg.into();
        // Options are ASCII, so a lossy copy can only turn a bad one into an error.
        let s = arg.to_string_lossy();
        // `--opt=value` is the same as `--opt value`, as with argparse.
        let (name, inline) = match s.split_once('=') {
            Some((n, v)) if n.starts_with("--") => (n, Some(v.to_string())),
            _ => (s.as_ref(), None),
        };
        let mut value = |opt: &str| {
            inline
                .clone()
                .or_else(|| args.next().map(|v| v.into().to_string_lossy().into_owned()))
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
            _ => paths.push(match arg.to_str() {
                Some(path) => expand_user(path, &crate::config::home(), current_user().as_deref()),
                // shortcut: `~` is not expanded in a non-Unicode name, do it if anyone needs it.
                None => PathBuf::from(&arg),
            }),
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

/// `~`, `~/rest` (or `~\rest`) and `~user/rest` relative to `home`, as Python's `Path.expanduser`
/// on Windows: `~user` is the current `user`'s home, or else a sibling of the home folder named
/// `user`, guessed only when the home folder is named after the current user. Anything else, an
/// unknown home, or a `user` that is not one plain folder name (`..`, `a:b`) is left as given.
pub fn expand_user(arg: &str, home: &Path, user: Option<&str>) -> PathBuf {
    let given = || PathBuf::from(arg);
    if home.as_os_str().is_empty() {
        return given();
    }
    let Some(rest) = arg.strip_prefix('~') else {
        return given();
    };
    let (name, tail) = rest
        .split_once(['/', std::path::MAIN_SEPARATOR])
        .unwrap_or((rest, ""));
    let tail = tail.trim_start_matches(['/', std::path::MAIN_SEPARATOR]);
    let join = |base: &Path| match tail {
        "" => base.to_path_buf(),
        _ => base.join(tail),
    };
    if name.is_empty() || Some(name) == user {
        return join(home);
    }
    // Python bails out (and pathlib raises) when the home folder is not named after the user.
    let (Some(parent), Some(user)) = (home.parent(), user) else {
        return given();
    };
    let plain_name = matches!(
        Path::new(name).components().collect::<Vec<_>>()[..],
        [std::path::Component::Normal(_)]
    );
    if !plain_name || home.file_name() != Some(std::ffi::OsStr::new(user)) {
        return given();
    }
    join(&parent.join(name))
}

/// The current user's name, as Python's `ntpath.expanduser` reads it (`USER` off Windows).
fn current_user() -> Option<String> {
    std::env::var("USERNAME")
        .or_else(|_| std::env::var("USER"))
        .ok()
}

/// Absolute paths (another process may open them), or the first one that does not exist: Python
/// stops with "no such file" before anything else (`cli.py` `main`). A folder is allowed.
pub fn resolve_paths(paths: &[PathBuf]) -> Result<Vec<PathBuf>, PathBuf> {
    paths
        .iter()
        .map(|p| {
            let path = dunce::canonicalize(p)
                .or_else(|_| std::path::absolute(p))
                .unwrap_or_else(|_| p.clone());
            if path.exists() {
                Ok(path)
            } else {
                Err(path)
            }
        })
        .collect()
}

/// `--help`, as Python's argparse prints it (`cli.py` `build_parser`).
pub const HELP: &str = "usage: md-view [-h] [--zoom F]
               [--style {light,dark,github,github-ext} | --dark | --light | --github | --github-ext]
               [--font {system,sans,serif,mono}] [--no-watch] [--no-mermaid]
               [--register] [--unregister] [--fetch-assets] [--force]
               [--new-window] [--debug] [--version]
               [file ...]

Lightweight native viewer for Markdown, Mermaid, SVG and images.

positional arguments:
  file                  documents, sketches or images to display

options:
  -h, --help            show this help message and exit
  --zoom F              initial zoom factor, e.g. 1.25
  --style {light,dark,github,github-ext}
                        presentation style (default: remembered, else
                        github-ext)
  --dark                shorthand for --style dark
  --light               shorthand for --style light
  --github              shorthand for --style github
  --github-ext          shorthand for --style github-ext
  --font {system,sans,serif,mono}
                        body typeface (default: remembered, else the style's
                        own)
  --no-watch            do not reload when the file changes on disk
  --no-mermaid          skip mermaid rendering
  --register            associate .md/.mmd with this viewer and add a
                        right-click verb (Windows)
  --unregister          undo --register
  --fetch-assets        download mermaid.js into the user cache for offline
                        use
  --force               with --fetch-assets, re-download
  --new-window          always start a separate window instead of adding a tab
                        to the running viewer
  --debug               open devtools and print tracebacks
  --version             show program's version number and exit

Shortcuts: Ctrl++/Ctrl+- zoom, Ctrl+0 reset, F fit, W wide, F5 reload, Ctrl+F find, Ctrl+O open, Ctrl+B sidebar, Ctrl+D cycles style (or 1-4), [ back, F11 fullscreen.";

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
    fn a_file_name_that_is_not_unicode_is_kept_unchanged() {
        #[cfg(unix)]
        let odd: OsString = std::os::unix::ffi::OsStringExt::from_vec(b"a\xff.md".to_vec());
        #[cfg(windows)]
        let odd: OsString = std::os::windows::ffi::OsStringExt::from_wide(&[0x61, 0xd800]);
        let args = parse_args([odd.clone(), "--dark".into()]).unwrap();
        assert_eq!(args.paths, vec![PathBuf::from(&odd)]);
        assert_eq!(args.style.as_deref(), Some("dark"));
        assert!(parse_args(["--style".into(), odd]).is_err());
    }

    #[test]
    fn expands_a_leading_tilde_like_python() {
        let home = Path::new("home");
        let me = Some("me");
        assert_eq!(expand_user("~", home, me), home);
        assert_eq!(expand_user("~/a.md", home, me), home.join("a.md"));
        assert_eq!(expand_user("~//a.md", home, me), home.join("a.md"));
        #[cfg(windows)]
        assert_eq!(expand_user(r"~\a.md", home, me), home.join("a.md"));
        for kept in ["a~.md", "docs/~/a.md"] {
            assert_eq!(expand_user(kept, home, me), PathBuf::from(kept));
        }
        assert_eq!(
            expand_user("~/a.md", Path::new(""), me),
            PathBuf::from("~/a.md")
        );
    }

    #[test]
    fn expands_tilde_user_to_a_sibling_of_the_home_folder_like_python() {
        // Python 3.12 on Windows with USERPROFILE=C:\Users\me and USERNAME=me.
        let home = Path::new("Users").join("me");
        let users = Path::new("Users");
        let me = Some("me");
        assert_eq!(expand_user("~bob", &home, me), users.join("bob"));
        assert_eq!(
            expand_user("~bob/a.md", &home, me),
            users.join("bob").join("a.md")
        );
        assert_eq!(expand_user("~a.md", &home, me), users.join("a.md"));
        assert_eq!(expand_user("~me/x", &home, me), home.join("x"));
        // Python gives up when the home folder is not named after the user (pathlib then
        // raises); a name that is not one plain folder name never leaves the parent folder.
        assert_eq!(
            expand_user("~bob", &home, Some("other")),
            PathBuf::from("~bob")
        );
        assert_eq!(expand_user("~bob", &home, None), PathBuf::from("~bob"));
        for kept in ["~..", "~../x", "~."] {
            assert_eq!(expand_user(kept, &home, me), PathBuf::from(kept), "{kept}");
        }
        // `a:b` is a drive-relative path on Windows, but one plain folder name elsewhere.
        let colon = expand_user("~a:b", &home, me);
        if cfg!(windows) {
            assert_eq!(colon, PathBuf::from("~a:b"));
        } else {
            assert_eq!(colon, users.join("a:b"));
        }
    }

    #[test]
    fn a_missing_path_stops_before_anything_opens() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.md");
        std::fs::write(&file, "# a").unwrap();
        let missing = dir.path().join("gone.md");
        let ok = resolve_paths(&[file.clone(), dir.path().to_path_buf()]).unwrap();
        assert!(ok.iter().all(|p| p.is_absolute() && p.exists()));
        let err = resolve_paths(&[file, missing.clone()]).unwrap_err();
        assert_eq!(err.file_name(), missing.file_name());
    }

    #[test]
    fn help_lists_every_option_and_the_shortcuts() {
        for option in [
            "-h, --help",
            "--zoom F",
            "--style {light,dark,github,github-ext}",
            "--dark",
            "--light",
            "--github ",
            "--github-ext",
            "--font {system,sans,serif,mono}",
            "--no-watch",
            "--no-mermaid",
            "--register",
            "--unregister",
            "--fetch-assets",
            "--force",
            "--new-window",
            "--debug",
            "--version",
        ] {
            assert!(HELP.contains(option), "{option}");
        }
        // The lists come from the same constants the parser checks.
        assert!(HELP.contains(&format!("{{{}}}", STYLES.join(","))));
        assert!(HELP.contains(&format!("{{{}}}", crate::config::FONTS.join(","))));
        assert!(HELP.ends_with("[ back, F11 fullscreen."));
    }
}
