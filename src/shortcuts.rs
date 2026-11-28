//! Keyboard shortcut definitions and matching.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    ZoomIn,
    ZoomOut,
    ZoomReset,
    Find,
    Refresh,
    ToggleStyle,
    ToggleSidebar,
    Back,
    Forward,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shortcut {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub key: KeyCode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyCode {
    Char(char),
    F5,
    Plus,
    Minus,
    Zero,
}

pub fn match_shortcut(ctrl: bool, _shift: bool, _alt: bool, key: KeyCode) -> Option<Action> {
    match (ctrl, key) {
        (true, KeyCode::Char('f' | 'F')) => Some(Action::Find),
        (true, KeyCode::Char('d' | 'D')) => Some(Action::ToggleStyle),
        (true, KeyCode::Char('b' | 'B')) => Some(Action::ToggleSidebar),
        (true, KeyCode::Char('=' | '+') | KeyCode::Plus) => Some(Action::ZoomIn),
        (true, KeyCode::Char('-') | KeyCode::Minus) => Some(Action::ZoomOut),
        (true, KeyCode::Char('0') | KeyCode::Zero) => Some(Action::ZoomReset),
        (false, KeyCode::F5) => Some(Action::Refresh),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_shortcut_matching() {
        assert_eq!(
            match_shortcut(true, false, false, KeyCode::Char('f')),
            Some(Action::Find)
        );
        assert_eq!(
            match_shortcut(true, false, false, KeyCode::Char('d')),
            Some(Action::ToggleStyle)
        );
        assert_eq!(
            match_shortcut(false, false, false, KeyCode::F5),
            Some(Action::Refresh)
        );
        assert_eq!(
            match_shortcut(true, false, false, KeyCode::Zero),
            Some(Action::ZoomReset)
        );
        assert_eq!(
            match_shortcut(false, false, false, KeyCode::Char('f')),
            None
        );
    }
}
