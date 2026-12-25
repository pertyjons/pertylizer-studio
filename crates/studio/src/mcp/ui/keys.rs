//! Names of physical keys and the characters they type on a US keyboard.
use pert_ui::{CommandKey, KeyCode, Modifiers};

/// The key's code, and its characters without and with Shift.
type Row = (&'static str, KeyCode, Option<(char, char)>);

#[rustfmt::skip]
const NAMED: &[Row] = &[
    ("Digit0", KeyCode::Digit0, Some(('0', ')'))), ("Digit1", KeyCode::Digit1, Some(('1', '!'))),
    ("Digit2", KeyCode::Digit2, Some(('2', '@'))), ("Digit3", KeyCode::Digit3, Some(('3', '#'))),
    ("Digit4", KeyCode::Digit4, Some(('4', '$'))), ("Digit5", KeyCode::Digit5, Some(('5', '%'))),
    ("Digit6", KeyCode::Digit6, Some(('6', '^'))), ("Digit7", KeyCode::Digit7, Some(('7', '&'))),
    ("Digit8", KeyCode::Digit8, Some(('8', '*'))), ("Digit9", KeyCode::Digit9, Some(('9', '('))),
    ("Minus", KeyCode::Minus, Some(('-', '_'))), ("Equal", KeyCode::Equal, Some(('=', '+'))),
    ("BracketLeft", KeyCode::BracketLeft, Some(('[', '{'))),
    ("BracketRight", KeyCode::BracketRight, Some((']', '}'))),
    ("Backslash", KeyCode::Backslash, Some(('\\', '|'))),
    ("IntlBackslash", KeyCode::IntlBackslash, Some(('<', '>'))),
    ("Semicolon", KeyCode::Semicolon, Some((';', ':'))), ("Quote", KeyCode::Quote, Some(('\'', '"'))),
    ("Backquote", KeyCode::Backquote, Some(('`', '~'))), ("Comma", KeyCode::Comma, Some((',', '<'))),
    ("Period", KeyCode::Period, Some(('.', '>'))), ("Slash", KeyCode::Slash, Some(('/', '?'))),
    ("F1", KeyCode::F1, None), ("F2", KeyCode::F2, None), ("F3", KeyCode::F3, None),
    ("F4", KeyCode::F4, None), ("F5", KeyCode::F5, None), ("F6", KeyCode::F6, None),
    ("F7", KeyCode::F7, None), ("F8", KeyCode::F8, None), ("F9", KeyCode::F9, None),
    ("F10", KeyCode::F10, None), ("F11", KeyCode::F11, None), ("F12", KeyCode::F12, None),
    ("Escape", KeyCode::Escape, None), ("Enter", KeyCode::Enter, None), ("Tab", KeyCode::Tab, None),
    ("Space", KeyCode::Space, None), ("Backspace", KeyCode::Backspace, None),
    ("Delete", KeyCode::Delete, None), ("Insert", KeyCode::Insert, None),
    ("Home", KeyCode::Home, None), ("End", KeyCode::End, None),
    ("PageUp", KeyCode::PageUp, None), ("PageDown", KeyCode::PageDown, None),
    ("ArrowLeft", KeyCode::ArrowLeft, None), ("ArrowRight", KeyCode::ArrowRight, None),
    ("ArrowUp", KeyCode::ArrowUp, None), ("ArrowDown", KeyCode::ArrowDown, None),
    ("ShiftLeft", KeyCode::ShiftLeft, None), ("ShiftRight", KeyCode::ShiftRight, None),
    ("ControlLeft", KeyCode::ControlLeft, None), ("ControlRight", KeyCode::ControlRight, None),
    ("AltLeft", KeyCode::AltLeft, None), ("AltRight", KeyCode::AltRight, None),
    ("ContextMenu", KeyCode::ContextMenu, None),
];

const LETTERS: [KeyCode; 26] = {
    use KeyCode::*;
    [
        KeyA, KeyB, KeyC, KeyD, KeyE, KeyF, KeyG, KeyH, KeyI, KeyJ, KeyK, KeyL, KeyM, KeyN, KeyO,
        KeyP, KeyQ, KeyR, KeyS, KeyT, KeyU, KeyV, KeyW, KeyX, KeyY, KeyZ,
    ]
};

/// A physical key with what it types.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Key {
    pub code: KeyCode,
    chars: Option<(char, char)>,
}

impl Key {
    pub(super) fn parse(name: &str) -> Option<Self> {
        if let Some(letter) = name.strip_prefix("Key") {
            let mut chars = letter.chars();
            let (Some(upper @ 'A'..='Z'), None) = (chars.next(), chars.next()) else {
                return None;
            };
            let index = usize::try_from(u32::from(upper) - u32::from('A')).ok()?;
            return Some(Self {
                code: *LETTERS.get(index)?,
                chars: Some((upper.to_ascii_lowercase(), upper)),
            });
        }
        NAMED
            .iter()
            .find(|(known, _, _)| *known == name)
            .map(|&(_, code, chars)| Self { code, chars })
    }

    /// The key's identity without and with the held modifiers.
    pub(super) fn identity(
        self,
        base: Option<char>,
        logical: Option<char>,
        held: Modifiers,
    ) -> (CommandKey, CommandKey) {
        let named = CommandKey::Named(self.code);
        let plain = base.or(self.chars.map(|(plain, _)| plain));
        let shifted = logical.or_else(|| match (base, self.chars) {
            // An unknown layout gives no shifted character but a letter's.
            (Some(base), _) if held.shift => base.to_uppercase().next(),
            (Some(base), _) => Some(base),
            (None, Some((_, upper))) if held.shift => Some(upper),
            (None, chars) => chars.map(|(plain, _)| plain),
        });
        (
            plain.map_or(named, CommandKey::Character),
            shifted.map_or(named, CommandKey::Character),
        )
    }
}

/// The modifiers that a set of held keys amounts to.
pub(super) fn modifiers(held: impl IntoIterator<Item = KeyCode>) -> Modifiers {
    let mut all = Modifiers::default();
    for code in held {
        match code {
            KeyCode::ShiftLeft | KeyCode::ShiftRight => all.shift = true,
            KeyCode::ControlLeft | KeyCode::ControlRight => all.control = true,
            KeyCode::AltLeft | KeyCode::AltRight => all.alt = true,
            _ => {}
        }
    }
    all
}
