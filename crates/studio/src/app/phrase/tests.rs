use super::beat;

/// A ruler of two bars reads like the positions in Note List and the inspectors.
#[test]
fn the_ruler_counts_bars_beats_and_sixteenths() {
    let labels = |width| -> Vec<String> {
        [0, 1, 4, 12, 16, 21]
            .map(|column| beat(column, width))
            .into()
    };
    assert_eq!(labels(60.), ["1", "1.1.2", "1.2", "1.4", "2", "2.2.2"]);
    // Narrow columns only name the beats.
    assert_eq!(labels(20.), ["1", "", "1.2", "1.4", "2", ""]);
}
