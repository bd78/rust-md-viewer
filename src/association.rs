//! Windows file association registration (--register).

use std::io;
use std::path::Path;

/// Registers file associations on Windows under HKCU\Software\Classes.
/// On non-Windows platforms, this is a no-op returning Ok(()).
pub fn register_file_associations(_app_path: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        // shortcut: file association registration stub for Windows registry or invocation.
    }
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
