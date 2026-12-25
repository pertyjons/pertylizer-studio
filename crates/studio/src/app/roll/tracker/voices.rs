//! Allocates notes to Tracker voice columns.
use super::*;

#[derive(Default)]
pub(super) struct Voices {
    pub(super) columns: Vec<BTreeMap<ClipTick, (NoteId, usize)>>,
    pub(super) attacks: BTreeMap<ClipTick, Vec<usize>>,
}

impl Voices {
    pub(super) fn build(bar: &Bar, spacing: TickSpan) -> Self {
        let hints: BTreeMap<_, _> = bar
            .source
            .document()
            .data()
            .editor
            .note_lanes
            .iter()
            .map(|h| (h.note, usize::from(h.lane.as_u8())))
            .collect();
        let mut voices = Self::default();
        // Reserve non-conflicting explicit intervals first, then fill their gaps.
        // Two attacks in one display row take distinct columns even if disjoint.
        let mut ends: Vec<BTreeMap<ClipTick, ClipTick>> = Vec::new();
        let mut pending = Vec::new();
        for (index, &(id, tone)) in bar.notes.iter().enumerate() {
            let at = anchor(tone.start, spacing);
            if let Some(&v) = hints.get(&id) {
                if v >= ends.len() {
                    ends.resize_with(v + 1, BTreeMap::new);
                }
                if ends[v]
                    .last_key_value()
                    .is_none_or(|(&start, &end)| start < at && end <= tone.start)
                {
                    ends[v].insert(at, tone.end());
                    voices.insert(v, at, id, index);
                    continue;
                }
            }
            pending.push((id, tone, index));
        }
        for (id, tone, index) in pending {
            let at = anchor(tone.start, spacing);
            let v = ends
                .iter()
                .position(|lane| {
                    lane.range(..=at)
                        .next_back()
                        .is_none_or(|(&start, &end)| start < at && end <= tone.start)
                        && lane
                            .range(at..)
                            .next()
                            .is_none_or(|(&next, _)| tone.end() <= next)
                })
                .unwrap_or(ends.len());
            if v == ends.len() {
                ends.push(BTreeMap::new());
            }
            ends[v].insert(at, tone.end());
            voices.insert(v, at, id, index);
        }
        for (voice, lane) in voices.columns.iter().enumerate() {
            for at in lane.keys() {
                voices.attacks.entry(*at).or_default().push(voice);
            }
        }
        voices
    }
    pub(super) fn insert(&mut self, voice: usize, at: ClipTick, id: NoteId, index: usize) {
        if self.columns.len() <= voice {
            self.columns.resize_with(voice + 1, BTreeMap::new);
        }
        self.columns[voice].insert(at, (id, index));
    }
    pub(super) fn locate(
        &self,
        bar: &Bar,
        id: NoteId,
        spacing: TickSpan,
    ) -> Option<(ClipTick, usize)> {
        let at = anchor(bar.note(id).ok()?.start, spacing);
        Some((
            at,
            self.columns
                .iter()
                .position(|lane| lane.get(&at).is_some_and(|(key, _)| *key == id))?,
        ))
    }
}
