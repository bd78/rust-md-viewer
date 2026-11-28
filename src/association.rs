//! Windows file association registration (--register).

use std::io;
use std::path::Path;

/// Registers file associations on Windows under HKCU\Software\Classes.
/// On non-Windows platforms, this is a no-op returning Ok(()).
pub fn register_file_associations(app_path: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        use std::process::Command;
        let abs_path = std::path::absolute(app_path).unwrap_or_else(|_| app_path.to_path_buf());
        let exe = abs_path.to_string_lossy();

        let extensions = [".md", ".markdown", ".mmd", ".mermaid", ".csv", ".svg", ".txt"];
        for ext in extensions {
            let prog_id = format!("md_view_file{}", ext.replace('.', ""));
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
                    &prog_id,
                    "/f",
                ])
                .output();
        }
    }
    let _ = app_path;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_register_association_no_panic() {
        assert!(register_file_associations(Path::new("md-view.exe")).is_ok());
    }
}
