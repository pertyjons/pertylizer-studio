use super::*;
#[test]
fn tracker_notation() -> Result<(), crate::document::Error> {
    assert_eq!(pitch_name(MidiNote::new(78)?), "F#5");
    assert_eq!(pitch_name(MidiNote::new(81)?), "A-5");
    assert_eq!(pitch_name(MidiNote::new(1)?), "C#-1");
    assert_eq!(number(108, true, 2), "6C");
    assert_eq!(number(173, true, 4), "00AD");
    assert_eq!(number(173, false, 4), "0173");
    Ok(())
}
