//! Checked arpeggiator octave ranges.
use super::*;

fn octave_config(
    mode: &str,
    rate: Value,
    raw: u8,
    velocity: perty_project::note_grid::ArpVelocity,
) -> perty_project::note_grid::NoteGridConfig {
    use perty_project::note_grid::{ArpOctaves, NoteGridConfig};
    let mut config = arp_config(mode, rate);
    let NoteGridConfig::Arpeggiator(ref mut arp) = config else {
        panic!()
    };
    arp.octaves = ArpOctaves::try_from(raw).unwrap();
    arp.velocity = velocity;
    config
}

#[test]
fn valid_octaves_execute_and_round_trip_in_all_modes() {
    use perty_project::note_grid::{ArpVelocity, NoteGridConfig};
    for mode in [
        "up",
        "down",
        "up_down",
        "down_up",
        "as_played",
        "random",
        "chord",
        "custom",
    ] {
        for raw in 1_u8..=4 {
            let (document, assets, placement) = arp_fixture(vec![octave_config(
                mode,
                json!({"ticks":10}),
                raw,
                ArpVelocity::AsPlayed,
            )]);
            let rendered = arpeggiate(&document, placement, 0, 240).unwrap();
            let bytes = serde_json::to_vec(&document).unwrap();
            let reloaded = serde_json::from_slice::<ProjectCandidate>(&bytes)
                .unwrap()
                .validate(&assets)
                .unwrap();
            assert_eq!(document, reloaded);
            let NoteGridConfig::Arpeggiator(ref arp) =
                reloaded.data().note_graphs[0].nodes[0].config
            else {
                panic!()
            };
            assert_eq!(arp.octaves.get(), raw);
            assert_eq!(arpeggiate(&reloaded, placement, 0, 240).unwrap(), rendered);
        }
    }
}
