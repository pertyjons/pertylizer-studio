//! The rhythm of the euclidean sequencer. Runs on the audio thread.
use super::EuclideanSettings;

/// A group of steps: its bits, the first step lowest, and its length.
type Group = (u64, usize);

/// `count` of the newer group, and then the older one.
fn joined(newer: Group, count: usize, older: Group) -> Group {
    let (mut bits, mut length) = (0, 0);
    for index in 0..=count {
        let (group, steps) = if index < count { newer } else { older };
        bits |= group << length;
        length += steps;
    }
    (bits, length)
}

/// The steps with a pulse, as evenly spread as whole steps allow (Björklund).
pub(crate) fn euclidean_pattern(settings: EuclideanSettings) -> [bool; 32] {
    let steps = settings.steps.as_usize().clamp(1, 32);
    let pulses = settings.pulses.as_usize().min(steps);
    let rotation = settings.rotation.as_usize() % steps;
    let (mut older, mut newer): (Group, Group) = ((1, 1), (0, 1));
    let (mut groups, mut rest) = (steps - pulses, pulses);
    while rest > 1 {
        (older, newer) = (newer, joined(newer, groups / rest, older));
        (groups, rest) = (rest, groups % rest);
    }
    let last = if rest == 0 { (0, 0) } else { older };
    let (bits, _) = joined(newer, groups, last);
    std::array::from_fn(|step| {
        step < steps && (bits >> ((step + steps - rotation) % steps)) & 1 == 1
    })
}
