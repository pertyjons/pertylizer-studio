use super::*;
use pert_ui::KeyAction;

fn read(physical: KeyCode, typed: char) -> PlusMinus {
    let input = CommandKeyInput::new(physical, KeyAction::Press, CommandKey::Character(typed));
    PlusMinus::read(input, KeyTransition::Pressed, false)
}

#[test]
fn the_character_decides_on_us_and_swedish_layouts() {
    let (lower, raise) = (
        PlusMinus::Step(KeyCode::Minus),
        PlusMinus::Step(KeyCode::Equal),
    );
    assert_eq!(read(KeyCode::Minus, '-'), lower);
    assert_eq!(read(KeyCode::Equal, '='), raise);
    // Swedish: plus is right of zero, minus is left of the right Shift.
    assert_eq!(read(KeyCode::Minus, '+'), raise);
    assert_eq!(read(KeyCode::Slash, '-'), lower);
    assert_eq!(read(KeyCode::KeyZ, 'z'), PlusMinus::Other);
    assert_eq!(read(KeyCode::Slash, '/'), PlusMinus::Other);
}

#[test]
fn a_dead_key_in_the_us_place_does_nothing() {
    let mut input =
        CommandKeyInput::new(KeyCode::Equal, KeyAction::Press, CommandKey::Character('a'));
    input.base = None;
    input.logical = None;
    input.composing = true;
    assert_eq!(
        PlusMinus::read(input, KeyTransition::Pressed, false),
        PlusMinus::Misplaced
    );
    // Without a known character, the position is all there is.
    input.composing = false;
    assert_eq!(
        PlusMinus::read(input, KeyTransition::Pressed, false),
        PlusMinus::Other
    );
    assert_eq!(
        PlusMinus::read(input, KeyTransition::Released, false),
        PlusMinus::Other
    );
}

#[test]
fn shift_types_a_digit_on_a_key_that_has_a_minus() {
    let mut input = CommandKeyInput::new(
        KeyCode::Digit6,
        KeyAction::Press,
        CommandKey::Character('-'),
    );
    input.logical = Some(CommandKey::Character('6'));
    let read = |primary| PlusMinus::read(input, KeyTransition::Pressed, primary);
    assert_eq!(read(false), PlusMinus::Other);
    assert_eq!(read(true), PlusMinus::Step(KeyCode::Minus));
}
