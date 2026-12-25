//! Minus and plus by the character on the key, wherever the layout puts it.
use pert_ui::{CommandKey, CommandKeyInput, KeyCode, KeyTransition};

/// What a key press means to an editor that steps values or zooms.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PlusMinus {
    /// The key types minus, plus or equals. Contains the key an editor expects.
    Step(KeyCode),
    /// The key sits where a US keyboard has minus or equals, but types something else.
    Misplaced,
    /// Any other key, or one without a known character.
    Other,
}

impl PlusMinus {
    /// Ctrl can hide the character, so with `primary` the key's own character also counts.
    pub fn read(input: CommandKeyInput, transition: KeyTransition, primary: bool) -> Self {
        if !matches!(transition, KeyTransition::Pressed | KeyTransition::Repeated) {
            return Self::Other;
        }
        let typed = [input.logical, input.base];
        let own = match input.logical {
            // Shift+6 on a French keyboard types 6, although the key has a minus.
            Some(CommandKey::Character(_)) if !primary => None,
            _ => input.base,
        };
        for key in [input.logical, own].into_iter().flatten() {
            match key {
                CommandKey::Character('-') => return Self::Step(KeyCode::Minus),
                CommandKey::Character('+' | '=') => return Self::Step(KeyCode::Equal),
                _ => {}
            }
        }
        let known = input.composing
            || typed
                .iter()
                .any(|key| matches!(key, Some(CommandKey::Character(_))));
        if known && matches!(input.physical, KeyCode::Minus | KeyCode::Equal) {
            Self::Misplaced
        } else {
            Self::Other
        }
    }
}

#[cfg(test)]
mod tests;
