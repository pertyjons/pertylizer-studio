use super::*;

#[test]
fn shared_names_give_every_choice_its_number() -> Result<(), Box<dyn std::error::Error>> {
    let [a, b, c] = [
        InstrumentId::try_from(23)?,
        InstrumentId::try_from(25)?,
        InstrumentId::try_from(31)?,
    ];
    for (names, expected) in [
        (["Bass", "Lead", "Kick"], ["Bass", "Lead", "Kick"]),
        // The second name looks like the number that the first one gets.
        (
            ["Bass", "23 · Bass", "Bass"],
            ["23 · Bass", "25 · 23 · Bass", "31 · Bass"],
        ),
    ] {
        let named = [a, b, c].into_iter().zip(names.map(str::to_owned));
        let expected = [a, b, c].into_iter().zip(expected);
        let expected: Vec<_> = expected
            .map(|(id, label)| Choice::new(Some(id), label))
            .collect();
        assert!(choices(&named.collect()) == expected);
    }
    Ok(())
}
