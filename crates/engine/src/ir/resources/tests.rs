use super::*;
#[test]
fn island_label_keeps_the_original_saturated_position_meaning() {
    assert_eq!(NoteIsland::for_position(17).as_u32(), 17);
    assert_eq!(NoteIsland::for_position(usize::MAX).as_u32(), u32::MAX);
}
