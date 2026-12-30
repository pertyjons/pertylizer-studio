//! How messages read as one line.
use super::*;

#[test]
fn links_are_listed_between_the_words() -> Result<(), Error> {
    let track = Place::Track(TrackId::try_from(1)?);
    let message = Message::warning("Used by")
        .link("Saw", track)
        .link("Bass", track)
        .text("Remove them first");
    assert_eq!(message, "Used by Saw, Bass Remove them first");
    Ok(())
}

#[test]
fn an_empty_text_clears_the_line() {
    assert!(Message::info("").is_empty());
    assert!(Message::outcome(Ok::<(), &str>(())).is_empty());
    assert_eq!(Message::outcome(Err::<(), _>("No")).level(), Level::Error);
}
