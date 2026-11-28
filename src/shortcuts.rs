//! Keyboard shortcut definitions and matching.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    ZoomIn,
    ZoomOut,
    ZoomReset,
    Find,
    Refresh,
    ToggleStyle,
    SetStyle(usize),
    SetFont(usize),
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
        (true, KeyCode::Char('1')) => Some(Action::SetStyle(0)),
        (true, KeyCode::Char('2')) => Some(Action::SetStyle(1)),
        (true, KeyCode::Char('3')) => Some(Action::SetStyle(2)),
        (true, KeyCode::Char('4')) => Some(Action::SetStyle(3)),
        (true, KeyCode::Char('5')) => Some(Action::SetFont(0)),
        (true, KeyCode::Char('6')) => Some(Action::SetFont(1)),
        (true, KeyCode::Char('7')) => Some(Action::SetFont(2)),
        (true, KeyCode::Char('8')) => Some(Action::SetFont(3)),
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
            match_shortcut(true, false, false, KeyCode::Char('1')),
            Some(Action::SetStyle(0))
        );
        assert_eq!(
            match_shortcut(true, false, false, KeyCode::Char('5')),
            Some(Action::SetFont(0))
        );
        assert_eq!(
            match_shortcut(false, false, false, KeyCode::F5),
            Some(Action::Refresh)
        );
    }
}
