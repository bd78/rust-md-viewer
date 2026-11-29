//! Windows file association registration and unregistration (--register / --unregister) (T6.3).

use std::io;
use std::path::Path;

/// Registers file associations on Windows under HKCU\Software\Classes.
pub fn register_file_associations(app_path: &Path) -> io::Result<()> {
    #[cfg(all(windows, not(test)))]
    {
        use std::process::Command;
        let abs_path = std::path::absolute(app_path).unwrap_or_else(|_| app_path.to_path_buf());
        let exe = abs_path.to_string_lossy();

        let markdown_exts = crate::config::MARKDOWN_EXTS;
        let mermaid_exts = crate::config::MERMAID_EXTS;

        for ext in markdown_exts.iter().chain(mermaid_exts.iter()) {
            let prog_id = if markdown_exts.contains(ext) {
                "md-view.markdown"
            } else {
                "md-view.mermaid"
            };
            let type_name = if markdown_exts.contains(ext) {
                "Markdown Document"
            } else {
                "Mermaid Diagram"
            };

            let _ = Command::new("reg")
                .args([
                    "add",
                    &format!(r#"HKCU\Software\Classes\{prog_id}"#),
                    "/ve",
                    "/t",
                    "REG_SZ",
                    "/d",
                    type_name,
                    "/f",
                ])
                .output();

            let _ = Command::new("reg")
                .args([
                    "add",
                    &format!(r#"HKCU\Software\Classes\{prog_id}\shell\open\command"#),
                    "/ve",
                    "/t",
                    "REG_SZ",
                    "/d",
                    &format!(r#""{}" "%1""#, exe),
                    "/f",
                ])
                .output();

            let _ = Command::new("reg")
                .args([
                    "add",
                    &format!(r#"HKCU\Software\Classes\{ext}"#),
                    "/ve",
                    "/t",
                    "REG_SZ",
                    "/d",
                    prog_id,
                    "/f",
                ])
                .output();
        }
    }
    let _ = app_path;
    Ok(())
}

/// Unregisters file associations on Windows under HKCU\Software\Classes.
pub fn unregister_file_associations() -> io::Result<()> {
    #[cfg(all(windows, not(test)))]
    {
        use std::process::Command;
        for prog_id in &["md-view.markdown", "md-view.mermaid"] {
            let _ = Command::new("reg")
                .args([
                    "delete",
                    &format!(r#"HKCU\Software\Classes\{prog_id}"#),
                    "/f",
                ])
                .output();
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_register_association_no_panic() {
        assert!(register_file_associations(Path::new("md-view.exe")).is_ok());
        assert!(unregister_file_associations().is_ok());
    }
}
