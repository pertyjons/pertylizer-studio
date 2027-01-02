use super::*;

#[test]
fn a_meter_is_typed_as_beats_and_their_length() -> Result<(), Error> {
    for (text, shown) in [("7/8", "7/8"), (" 3 / 4 ", "3/4"), ("64/64", "64/64")] {
        assert_eq!(label(parse(text)?), shown);
    }
    for text in [
        "", "4", "0/4", "4/0", "4/3", "65/4", "4/128", "-3/4", "3/4/4",
    ] {
        assert!(parse(text).is_err(), "{text}");
    }
    for (beats, unit) in COMMON {
        parse(&format!("{beats}/{unit}"))?;
    }
    Ok(())
}
