//! Windows file associations: `--register` and `--unregister` (windows_assoc.py, T6.3).
//!
//! Everything lives under `HKEY_CURRENT_USER\Software\Classes`, so no administrator rights are
//! needed. The registry is reached through [`Registry`], so tests run on an in-memory fake and
//! never touch the real one.

use std::io;
use std::path::Path;

use crate::config::{APP_NAME, MARKDOWN_EXTS, MERMAID_EXTS, RASTER_EXTS, SVG_EXTS};

const CLASSES: &str = r"Software\Classes";
const VERB_KEY: &str = "md-view.open";
const MARKDOWN_PROGID: &str = "md-view.markdown";
const MERMAID_PROGID: &str = "md-view.mermaid";

/// The registry under `HKEY_CURRENT_USER`. Key paths are relative to it; the value name `""` is
/// a key's default value. Missing keys and values are `io::ErrorKind::NotFound`.
pub trait Registry {
    /// Sets a string value, creating the key and its parents as needed.
    fn set_str(&mut self, key: &str, name: &str, value: &str) -> io::Result<()>;
    /// Sets an empty `REG_NONE` value, creating the key and its parents as needed.
    fn set_none(&mut self, key: &str, name: &str) -> io::Result<()>;
    /// A string value; `None` when it is missing, unreadable or not a string.
    fn get_str(&self, key: &str, name: &str) -> Option<String>;
    fn delete_value(&mut self, key: &str, name: &str) -> io::Result<()>;
    /// Deletes a key with everything under it.
    fn delete_tree(&mut self, key: &str) -> io::Result<()>;
}

fn sorted(lists: &[&[&'static str]]) -> Vec<&'static str> {
    let mut all: Vec<&'static str> = lists.iter().flat_map(|l| l.iter().copied()).collect();
    all.sort_unstable();
    all.dedup();
    all
}

/// Each ProgID with its label and extensions (windows_assoc.py's `PROGIDS`).
fn progids() -> [(&'static str, &'static str, Vec<&'static str>); 2] {
    [
        (
            MARKDOWN_PROGID,
            "Markdown Document",
            sorted(&[MARKDOWN_EXTS]),
        ),
        (MERMAID_PROGID, "Mermaid Diagram", sorted(&[MERMAID_EXTS])),
    ]
}

/// Types that get the right-click verb: images too, whose default handler is left alone.
fn context_menu_exts() -> Vec<&'static str> {
    sorted(&[MARKDOWN_EXTS, MERMAID_EXTS, RASTER_EXTS, SVG_EXTS])
}

/// Makes `exe` the default handler for Markdown and Mermaid files and adds a "View with md-view"
/// verb for those and every image type. Returns the text to print; the first failing write
/// stops it, as in Python.
pub fn register(reg: &mut dyn Registry, exe: &Path) -> io::Result<String> {
    let exe = exe.display();
    let command = format!("\"{exe}\" \"%1\"");
    let icon = format!("\"{exe}\",0");
    let open = format!("View with {APP_NAME}");
    let mut created = Vec::new();
    for (progid, label, exts) in progids() {
        let key = format!(r"{CLASSES}\{progid}");
        reg.set_str(&key, "", label)?;
        reg.set_str(&key, "FriendlyTypeName", label)?;
        reg.set_str(&format!(r"{key}\DefaultIcon"), "", &icon)?;
        reg.set_str(&format!(r"{key}\shell\open"), "", &open)?;
        reg.set_str(&format!(r"{key}\shell\open\command"), "", &command)?;
        for ext in exts {
            // Default handler: honoured when the user has no explicit UserChoice.
            reg.set_str(&format!(r"{CLASSES}\{ext}"), "", progid)?;
            // And always offered in the "Open with" list.
            reg.set_none(&format!(r"{CLASSES}\{ext}\OpenWithProgids"), progid)?;
            created.push(ext);
        }
    }
    let context = context_menu_exts();
    for ext in &context {
        let base = format!(r"{CLASSES}\SystemFileAssociations\{ext}\shell\{VERB_KEY}");
        reg.set_str(&base, "", &open)?;
        reg.set_str(&base, "Icon", &icon)?;
        reg.set_str(&format!(r"{base}\command"), "", &command)?;
    }
    Ok(format!(
        "Registered {APP_NAME} for: {}\n\
         Right-click '{open}' added for: {}\n\
         Command: {command}\n\
         \n\
         If Windows still opens another app for .md, that extension already has a\n\
         saved UserChoice. Fix it once via right-click > Open with > Choose another\n\
         app > {APP_NAME} > Always.\n\
         Explorer may show the change only after you sign out and back in.",
        created.join(", "),
        context.join(", "),
    ))
}

/// True when `result` removed something; a missing key or value is not an error, anything else
/// is recorded in `failed`.
fn removed(result: io::Result<()>, what: &str, failed: &mut Vec<String>) -> bool {
    match result {
        Ok(()) => true,
        Err(e) if e.kind() == io::ErrorKind::NotFound => false,
        Err(e) => {
            failed.push(format!("{what}: {e}"));
            false
        }
    }
}

/// Undoes [`register`]: deletes the ProgIDs and verbs, and resets an extension's default only
/// while it still points at md-view, so another app chosen since keeps it. Goes through every
/// item even after a failure; `Err` carries the text to print when something could not be
/// removed.
pub fn unregister(reg: &mut dyn Registry) -> Result<String, String> {
    let mut gone = Vec::new();
    let mut failed = Vec::new();
    for (progid, _, exts) in progids() {
        let key = format!(r"{CLASSES}\{progid}");
        if removed(reg.delete_tree(&key), &key, &mut failed) {
            gone.push(progid);
        }
        for ext in exts {
            let ext_key = format!(r"{CLASSES}\{ext}");
            if reg.get_str(&ext_key, "").as_deref() == Some(progid) {
                removed(reg.delete_value(&ext_key, ""), &ext_key, &mut failed);
            }
            let with = format!(r"{ext_key}\OpenWithProgids");
            removed(reg.delete_value(&with, progid), &with, &mut failed);
        }
    }
    for ext in context_menu_exts() {
        let verb = format!(r"{CLASSES}\SystemFileAssociations\{ext}\shell\{VERB_KEY}");
        removed(reg.delete_tree(&verb), &verb, &mut failed);
    }
    let text = if gone.is_empty() {
        "Removed: nothing was registered".to_string()
    } else {
        format!("Removed: {}", gone.join(", "))
    };
    if failed.is_empty() {
        Ok(text)
    } else {
        Err(format!(
            "{text}\nCould not remove:\n  {}",
            failed.join("\n  ")
        ))
    }
}

/// What a command prints and its exit code: 0 prints `text` to stdout, anything else to stderr.
pub struct Outcome {
    pub text: String,
    pub code: u8,
}

#[cfg(windows)]
mod windows {
    use super::Registry;
    use std::io;
    use winreg::enums::{RegType, HKEY_CURRENT_USER, KEY_SET_VALUE};
    use winreg::{RegKey, RegValue};

    /// The real registry, under `HKEY_CURRENT_USER`.
    pub struct CurrentUser(RegKey);

    impl CurrentUser {
        pub fn open() -> Self {
            Self(RegKey::predef(HKEY_CURRENT_USER))
        }
    }

    impl Registry for CurrentUser {
        fn set_str(&mut self, key: &str, name: &str, value: &str) -> io::Result<()> {
            self.0.create_subkey(key)?.0.set_value(name, &value)
        }

        fn set_none(&mut self, key: &str, name: &str) -> io::Result<()> {
            let empty = RegValue {
                bytes: Vec::new(),
                vtype: RegType::REG_NONE,
            };
            self.0.create_subkey(key)?.0.set_raw_value(name, &empty)
        }

        fn get_str(&self, key: &str, name: &str) -> Option<String> {
            self.0.open_subkey(key).ok()?.get_value(name).ok()
        }

        fn delete_value(&mut self, key: &str, name: &str) -> io::Result<()> {
            self.0
                .open_subkey_with_flags(key, KEY_SET_VALUE)?
                .delete_value(name)
        }

        fn delete_tree(&mut self, key: &str) -> io::Result<()> {
            // An empty path would empty HKEY_CURRENT_USER itself.
            if key.is_empty() {
                return Err(io::ErrorKind::InvalidInput.into());
            }
            self.0.delete_subkey_all(key)
        }
    }
}

/// `--register` on this machine (cli.py: exits without opening a window).
pub fn register_command() -> Outcome {
    #[cfg(windows)]
    {
        let exe = match std::env::current_exe() {
            Ok(exe) => dunce::simplified(&exe).to_path_buf(),
            Err(e) => {
                return Outcome {
                    text: format!("{APP_NAME}: cannot find this program's path ({e})"),
                    code: 1,
                }
            }
        };
        match register(&mut windows::CurrentUser::open(), &exe) {
            Ok(text) => Outcome { text, code: 0 },
            Err(e) => Outcome {
                text: format!("{APP_NAME}: registration failed ({e})"),
                code: 1,
            },
        }
    }
    #[cfg(not(windows))]
    Outcome {
        text: "--register currently supports Windows only.\n\
               On Linux, install a .desktop file; on macOS, use a small app bundle."
            .to_string(),
        code: 2,
    }
}

/// `--unregister` on this machine.
pub fn unregister_command() -> Outcome {
    #[cfg(windows)]
    {
        match unregister(&mut windows::CurrentUser::open()) {
            Ok(text) => Outcome { text, code: 0 },
            Err(text) => Outcome { text, code: 1 },
        }
    }
    #[cfg(not(windows))]
    Outcome {
        text: "--unregister currently supports Windows only.".to_string(),
        code: 2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[derive(Debug, Clone, PartialEq)]
    enum Data {
        Sz(String),
        None,
    }

    /// An in-memory registry: key path (lower case, as the registry ignores case) to values.
    #[derive(Default, Clone, PartialEq, Debug)]
    struct Fake {
        keys: BTreeMap<String, BTreeMap<String, Data>>,
        /// Every write and delete fails, as when access is denied.
        denied: bool,
    }

    impl Fake {
        fn check(&self) -> io::Result<()> {
            if self.denied {
                Err(io::ErrorKind::PermissionDenied.into())
            } else {
                Ok(())
            }
        }

        fn value(&self, key: &str, name: &str) -> Option<&Data> {
            self.keys
                .get(&key.to_lowercase())?
                .get(&name.to_lowercase())
        }

        fn put(&mut self, key: &str, name: &str, data: Data) -> io::Result<()> {
            self.check()?;
            self.keys
                .entry(key.to_lowercase())
                .or_default()
                .insert(name.to_lowercase(), data);
            Ok(())
        }
    }

    impl Registry for Fake {
        fn set_str(&mut self, key: &str, name: &str, value: &str) -> io::Result<()> {
            self.put(key, name, Data::Sz(value.to_string()))
        }

        fn set_none(&mut self, key: &str, name: &str) -> io::Result<()> {
            self.put(key, name, Data::None)
        }

        fn get_str(&self, key: &str, name: &str) -> Option<String> {
            match self.value(key, name)? {
                Data::Sz(s) => Some(s.clone()),
                Data::None => None,
            }
        }

        fn delete_value(&mut self, key: &str, name: &str) -> io::Result<()> {
            self.check()?;
            self.keys
                .get_mut(&key.to_lowercase())
                .and_then(|values| values.remove(&name.to_lowercase()))
                .map(|_| ())
                .ok_or_else(|| io::ErrorKind::NotFound.into())
        }

        fn delete_tree(&mut self, key: &str) -> io::Result<()> {
            self.check()?;
            let key = key.to_lowercase();
            let below = format!("{key}\\");
            let before = self.keys.len();
            self.keys.retain(|k, _| *k != key && !k.starts_with(&below));
            if self.keys.len() == before {
                Err(io::ErrorKind::NotFound.into())
            } else {
                Ok(())
            }
        }
    }

    const EXE: &str = r"C:\Program Files\md view\md-view.exe";

    fn sz(s: &str) -> Option<String> {
        Some(s.to_string())
    }

    #[test]
    fn register_writes_progids_defaults_and_verbs_with_quoted_paths() {
        let mut reg = Fake::default();
        let text = register(&mut reg, Path::new(EXE)).unwrap();
        let command = r#""C:\Program Files\md view\md-view.exe" "%1""#;
        let icon = r#""C:\Program Files\md view\md-view.exe",0"#;
        let p = r"Software\Classes\md-view.markdown";
        assert_eq!(reg.get_str(p, ""), sz("Markdown Document"));
        assert_eq!(reg.get_str(p, "FriendlyTypeName"), sz("Markdown Document"));
        assert_eq!(reg.get_str(&format!(r"{p}\DefaultIcon"), ""), sz(icon));
        assert_eq!(
            reg.get_str(&format!(r"{p}\shell\open"), ""),
            sz("View with md-view")
        );
        assert_eq!(
            reg.get_str(&format!(r"{p}\shell\open\command"), ""),
            sz(command)
        );
        let m = r"Software\Classes\md-view.mermaid";
        assert_eq!(reg.get_str(m, ""), sz("Mermaid Diagram"));
        for ext in [".md", ".markdown", ".mdown", ".mkd", ".mkdn", ".mdtext"] {
            let key = format!(r"Software\Classes\{ext}");
            assert_eq!(reg.get_str(&key, ""), sz("md-view.markdown"), "{ext}");
            assert_eq!(
                reg.value(&format!(r"{key}\OpenWithProgids"), "md-view.markdown"),
                Some(&Data::None)
            );
        }
        for ext in [".mmd", ".mermaid"] {
            let key = format!(r"Software\Classes\{ext}");
            assert_eq!(reg.get_str(&key, ""), sz("md-view.mermaid"), "{ext}");
        }
        for ext in [".md", ".mmd", ".png", ".svg", ".svgz", ".avif"] {
            let verb = format!(r"Software\Classes\SystemFileAssociations\{ext}\shell\md-view.open");
            assert_eq!(reg.get_str(&verb, ""), sz("View with md-view"), "{ext}");
            assert_eq!(reg.get_str(&verb, "Icon"), sz(icon));
            assert_eq!(reg.get_str(&format!(r"{verb}\command"), ""), sz(command));
        }
        // Image defaults are deliberately left alone.
        for ext in [".png", ".svg", ".jpg"] {
            assert!(reg
                .keys
                .keys()
                .all(|k| k != &format!(r"software\classes\{ext}")));
        }
        assert!(text.starts_with(
            "Registered md-view for: .markdown, .md, .mdown, .mdtext, .mkd, .mkdn, .mermaid, .mmd\n"
        ));
        assert!(text.contains(&format!("Command: {command}\n")));
        assert!(text.contains("Right-click 'View with md-view' added for: .apng, .avif, .bmp"));
    }

    #[test]
    fn register_twice_changes_nothing() {
        let mut once = Fake::default();
        register(&mut once, Path::new(EXE)).unwrap();
        let mut twice = once.clone();
        register(&mut twice, Path::new(EXE)).unwrap();
        assert_eq!(once, twice);
    }

    #[test]
    fn unregister_removes_everything_and_keeps_what_was_there() {
        let mut reg = Fake::default();
        reg.set_str(r"Software\Classes\.png", "", "pngfile")
            .unwrap();
        reg.set_str(r"Software\Classes\.txt", "", "txtfile")
            .unwrap();
        reg.set_none(r"Software\Classes\.md\OpenWithProgids", "Other.App")
            .unwrap();
        let before = reg.clone();
        register(&mut reg, Path::new(EXE)).unwrap();
        assert_eq!(
            unregister(&mut reg),
            Ok("Removed: md-view.markdown, md-view.mermaid".to_string())
        );
        // Nothing of ours is left, and nothing of anyone else's went.
        let ours = |s: &str| s.to_lowercase().contains("md-view");
        for (key, values) in &reg.keys {
            assert!(!ours(key), "{key}");
            for (name, data) in values {
                assert!(!ours(name), "{key} {name}");
                assert!(!matches!(data, Data::Sz(s) if ours(s)), "{key} {name}");
            }
        }
        for (key, values) in &before.keys {
            assert_eq!(reg.keys.get(key), Some(values), "{key}");
        }
        // A second run finds nothing.
        assert_eq!(
            unregister(&mut reg),
            Ok("Removed: nothing was registered".to_string())
        );
    }

    #[test]
    fn unregister_leaves_a_default_another_app_took_since() {
        let mut reg = Fake::default();
        register(&mut reg, Path::new(EXE)).unwrap();
        reg.set_str(r"Software\Classes\.md", "", "Other.App")
            .unwrap();
        unregister(&mut reg).unwrap();
        assert_eq!(reg.get_str(r"Software\Classes\.md", ""), sz("Other.App"));
        assert_eq!(reg.get_str(r"Software\Classes\.markdown", ""), None);
    }

    #[test]
    fn failures_are_reported_not_ignored() {
        let mut reg = Fake::default();
        register(&mut reg, Path::new(EXE)).unwrap();
        reg.denied = true;
        let err = register(&mut reg, Path::new(EXE)).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        let text = unregister(&mut reg).unwrap_err();
        assert!(text.contains("Could not remove:"), "{text}");
        assert!(
            text.contains(r"Software\Classes\md-view.markdown"),
            "{text}"
        );
    }
}
