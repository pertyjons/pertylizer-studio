//! Every clip on one time axis, with columns for what plays at the same time.
use super::*;
use perty_project::{
    authoring::revision::ProjectSnapshot,
    identity::{PlacementId, TrackId},
    occurrence::{LocalNoteTick, PlacementPass},
    patterns::ClipLength,
    timeline::{LoopMode, PatternPlacement, Placement},
};
use std::ops::Bound;

/// How many passes of one clip are read in one row. Only a pattern that is much shorter
/// than a row has more of them, and the row says so.
pub(super) const PASSES: usize = 16;

pub(super) struct Clip {
    pub id: PlacementId,
    pub pattern: PatternId,
    /// The pattern's name, and the transpose if there is one.
    pub label: String,
    pub start: SongTick,
    /// Where the last pass ends.
    pub end: SongTick,
    pub placed: PatternPlacement,
    pub length: ClipLength,
}

impl Clip {
    /// Where a time in the song is in the pattern, or none where the clip is not heard.
    pub fn local(&self, at: SongTick) -> Option<ClipTick> {
        let pass = at.as_u64().checked_sub(self.start.as_u64())? / self.length.as_u64();
        let binding = self
            .placed
            .clock_binding(self.length, PlacementPass::new(pass));
        let binding = binding.ok()?;
        let local = i128::from(at.as_u64()) - binding.origin().as_i128();
        let inside = local < binding.local_end().get();
        Some(ClipTick::new(u64::try_from(local).ok().filter(|_| inside)?))
    }
}

/// Clips of one track that follow each other, and their voices.
pub(super) struct Group {
    pub track: TrackId,
    pub name: String,
    /// Which of the track's groups this is. Only clips that overlap give a track several.
    pub lane: usize,
    pub voices: usize,
    pub clips: Vec<Clip>,
}

/// One column on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Slot {
    /// The names of the clips.
    Clips(usize),
    Voice(usize, usize),
    Curve(usize, usize),
}

/// A note as one pass of one clip plays it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Occurrence {
    pub placement: PlacementId,
    pub pattern: PatternId,
    pub pass: PlacementPass,
    pub note: NoteId,
    /// Where the note is in its pattern's `Bar`.
    place: usize,
    pub start: SongTick,
    /// No later than the end of the pass.
    pub end: SongTick,
}

/// What the rows in view have, by row, group and voice.
#[derive(Default)]
pub(super) struct Window {
    pub cells: BTreeMap<(usize, usize, usize), Vec<Occurrence>>,
    /// Where the last note of a voice sounds on.
    pub held: BTreeSet<(usize, usize, usize)>,
    /// Where a note sounds on under a later one in its voice.
    pub covered: BTreeSet<(usize, usize, usize)>,
    /// Cells that have more notes than were read.
    pub dense: BTreeSet<(usize, usize, usize)>,
    /// The first pass, other than that of a clip's start, that starts in a row of a group.
    pub passes: BTreeMap<(usize, usize), PlacementPass>,
}

pub(super) struct Source {
    pub bar: Bar,
    pub voices: Voices,
}

pub(super) struct Plan {
    pub snapshot: ProjectSnapshot,
    pub spacing: TickSpan,
    pub groups: Vec<Group>,
    pub slots: Vec<Slot>,
    /// The patterns that are placed, or why their notes cannot be shown.
    pub sources: BTreeMap<PatternId, Result<Source, &'static str>>,
    pub end: SongTick,
    pub curves: Vec<curves::Column>,
}

impl Plan {
    pub fn of(
        snapshot: &ProjectSnapshot,
        spacing: TickSpan,
        draft: Option<&transform::Draft>,
    ) -> Self {
        let data = snapshot.document().data();
        let patterns: BTreeMap<_, _> = data.patterns.iter().map(|p| (p.id, p)).collect();
        let tracks: BTreeSet<_> = (crate::app::arrangement::tracks(snapshot))
            .map(|track| track.id)
            .collect();
        let mut clips: BTreeMap<TrackId, Vec<Clip>> = BTreeMap::new();
        let mut sources = BTreeMap::new();
        for placement in &data.placements {
            let Placement::Pattern(placed) = placement else {
                continue;
            };
            let Some(pattern) = patterns
                .get(&placed.pattern)
                .filter(|_| tracks.contains(&placed.track))
            else {
                continue;
            };
            let Some(end) = end(placed, pattern.length) else {
                continue;
            };
            let transpose = placed.transpose.as_semitones();
            let mut label = pattern.name.clone();
            if transpose != perty_core::units::Semitones::ZERO {
                label.push_str(&format!(" {:+}", transpose.as_f32()));
            }
            sources.entry(placed.pattern).or_insert_with(|| {
                let mut bar = Bar::grid(snapshot, placed.pattern)?;
                if let Some(draft) = draft.filter(|draft| draft.pattern() == placed.pattern) {
                    draft.render(&mut bar, &mut Vec::new());
                }
                let voices = Voices::build(&bar, spacing);
                Ok(Source { bar, voices })
            });
            clips.entry(placed.track).or_default().push(Clip {
                id: placed.id,
                pattern: placed.pattern,
                label,
                start: placed.start,
                end,
                placed: placed.clone(),
                length: pattern.length,
            });
        }
        let mut groups = Vec::new();
        for track in crate::app::arrangement::tracks(snapshot) {
            let first = groups.len();
            let name = crate::app::arrangement::track_name(snapshot, track);
            let empty = |lane| Group {
                track: track.id,
                name: name.clone(),
                lane,
                voices: 1,
                clips: Vec::new(),
            };
            groups.push(empty(0));
            let mut placed = clips.remove(&track.id).unwrap_or_default();
            placed.sort_by_key(|clip| (clip.start, clip.id));
            for clip in placed {
                let voices = sources
                    .get(&clip.pattern)
                    .and_then(|source| source.as_ref().ok())
                    .map_or(1, |source| source.voices.columns.len());
                let free = |group: &Group| group.clips.last().is_none_or(|c| c.end <= clip.start);
                let index = match groups[first..].iter().position(free) {
                    Some(lane) => first + lane,
                    None => {
                        groups.push(empty(groups.len() - first));
                        groups.len() - 1
                    }
                };
                let group = &mut groups[index];
                group.voices = group.voices.max(voices);
                group.clips.push(clip);
            }
        }
        let slots = groups.iter().enumerate().flat_map(|(index, group)| {
            std::iter::once(Slot::Clips(index))
                .chain((0..group.voices).map(move |voice| Slot::Voice(index, voice)))
        });
        let last = groups.iter().flat_map(|group| &group.clips);
        Self {
            snapshot: snapshot.clone(),
            spacing,
            slots: slots.collect(),
            curves: Vec::new(),
            end: last.map(|clip| clip.end).max().unwrap_or(SongTick::new(0)),
            groups,
            sources,
        }
    }

    /// Rows to the end of the last clip, and at least a bar.
    pub fn count(&self) -> usize {
        let end = self.end.as_u64().max(phrase::BAR.as_u64());
        usize::try_from(end.div_ceil(self.spacing.as_u64())).unwrap_or(usize::MAX)
    }

    pub fn tick(&self, row: usize) -> SongTick {
        SongTick::new((row as u64).saturating_mul(self.spacing.as_u64()))
    }

    pub fn row(&self, at: SongTick) -> usize {
        usize::try_from(at.as_u64() / self.spacing.as_u64()).unwrap_or(usize::MAX)
    }

    /// The clips of a group that are heard in a row.
    pub fn clips(&self, group: usize, row: usize) -> impl Iterator<Item = &Clip> {
        let (from, to) = (self.tick(row), self.tick(row + 1));
        let clips = self.groups.get(group).map_or(&[][..], |group| &group.clips);
        let first = clips.partition_point(|clip| clip.end <= from);
        clips[first..]
            .iter()
            .take_while(move |clip| clip.start < to)
    }

    /// The clip that a row is about: the first that starts there, or else the one that goes
    /// on. The names, the cursor and Enter all mean this one.
    pub fn clip(&self, group: usize, row: usize) -> Option<&Clip> {
        let starts = |clip: &&Clip| self.row(clip.start) == row;
        (self.clips(group, row).find(starts)).or_else(|| self.clips(group, row).next())
    }

    /// Why the notes of a clip cannot be shown.
    pub fn problem(&self, clip: &Clip) -> Option<&'static str> {
        self.sources.get(&clip.pattern)?.as_ref().err().copied()
    }

    pub fn note(&self, hit: &Occurrence) -> Option<(&perty_project::notes::Note, Tone)> {
        let bar = &self.sources.get(&hit.pattern)?.as_ref().ok()?.bar;
        let note = bar.note(hit.note).ok()?;
        let (_, tone) = bar.notes.get(hit.place)?;
        Some((note, *tone))
    }

    /// Reads the passes that reach into some rows of some columns, and only those.
    pub fn window(
        &self,
        first: usize,
        rows: usize,
        columns: impl IntoIterator<Item = Slot>,
    ) -> Window {
        let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for slot in columns {
            match slot {
                Slot::Curve(..) => {}
                Slot::Clips(group) => {
                    groups.entry(group).or_default();
                }
                Slot::Voice(group, voice) => groups.entry(group).or_default().push(voice),
            }
        }
        let mut window = Window::default();
        let view = first..first + rows;
        for (index, voices) in groups {
            let Some(group) = self.groups.get(index) else {
                continue;
            };
            let start = (group.clips).partition_point(|clip| clip.end <= self.tick(first));
            for clip in group.clips[start..]
                .iter()
                .take_while(|clip| clip.start < self.tick(view.end))
            {
                if clip.length.as_u64() >= self.spacing.as_u64() {
                    self.read(&mut window, (index, &voices), clip, view.clone());
                    continue;
                }
                // Row by row, so that many short passes in one do not hide the next.
                let last = SongTick::new(clip.end.as_u64().saturating_sub(1));
                let rows = view.start.max(self.row(clip.start))..view.end.min(self.row(last) + 1);
                for row in rows {
                    self.read(&mut window, (index, &voices), clip, row..row + 1);
                }
            }
        }
        window
    }

    fn read(
        &self,
        window: &mut Window,
        (group, voices): (usize, &[usize]),
        clip: &Clip,
        view: std::ops::Range<usize>,
    ) {
        let (from, to) = (self.tick(view.start), self.tick(view.end));
        if clip.end <= from || clip.start >= to {
            return;
        }
        let source = (self.sources.get(&clip.pattern)).and_then(|source| source.as_ref().ok());
        let skipped = from.as_u64().saturating_sub(clip.start.as_u64()) / clip.length.as_u64();
        let most = view.len().saturating_add(PASSES);
        for (count, pass) in (skipped..).map(PlacementPass::new).enumerate() {
            // There is no such pass after the last one.
            let Ok(binding) = clip.placed.clock_binding(clip.length, pass) else {
                return;
            };
            let song = |at: u64| {
                let at = binding.song_tick(LocalNoteTick::new(i128::from(at))).ok()?;
                u64::try_from(at.as_i128()).ok().map(SongTick::new)
            };
            let Some(origin) = song(0).filter(|origin| *origin < to) else {
                return;
            };
            let Ok(length) = u64::try_from(binding.local_end().get()) else {
                return;
            };
            if count >= most {
                let source = source.into_iter();
                let columns = source.flat_map(|source| source.voices.columns.iter().enumerate());
                let used =
                    columns.filter(|(voice, column)| voices.contains(voice) && !column.is_empty());
                let cells = used.map(|(voice, _)| (view.start, group, voice));
                let cells = cells.filter(|cell| window.cells.contains_key(cell));
                window.dense.extend(cells);
                return;
            }
            if pass.get() > 0 && origin >= from {
                window
                    .passes
                    .entry((self.row(origin), group))
                    .or_insert(pass);
            }
            let low = ClipTick::new(from.as_u64().saturating_sub(origin.as_u64()));
            let high = ClipTick::new((to.as_u64() - origin.as_u64()).min(length));
            let Some(source) = source else {
                continue;
            };
            let columns = &source.voices.columns;
            for (voice, column) in
                (voices.iter()).filter_map(|voice| Some((*voice, columns.get(*voice)?)))
            {
                // A note from before the view can still sound in it.
                let begin = source.voices.first_heard(voice, anchor(low, self.spacing));
                for (key, &(note, place)) in column.range(begin..high) {
                    let Some((_, tone)) = source.bar.notes.get(place) else {
                        continue;
                    };
                    let (Some(start), Some(end)) = (
                        song(tone.start.as_u64()).filter(|_| tone.start < high),
                        song(tone.end().as_u64().min(length)),
                    ) else {
                        continue;
                    };
                    let row = self.row(start);
                    if start >= from {
                        let cell = window.cells.entry((row, group, voice)).or_default();
                        cell.push(Occurrence {
                            placement: clip.id,
                            pattern: clip.pattern,
                            pass,
                            note,
                            place,
                            start,
                            end,
                        });
                    }
                    // From the next start in the voice, this note sounds on under others.
                    let next = column
                        .range((Bound::Excluded(key), Bound::Unbounded))
                        .next();
                    let next = next.and_then(|(_, (_, place))| source.bar.notes.get(*place));
                    let next = next.and_then(|(_, tone)| song(tone.start.as_u64()));
                    let held = (row + 1).max(view.start)..view.end;
                    for row in held.take_while(|row| self.tick(*row) < end) {
                        let cell = (row, group, voice);
                        match next.filter(|next| self.row(*next) <= row) {
                            None => window.held.insert(cell),
                            Some(next) if next < end => window.covered.insert(cell),
                            Some(_) => false,
                        };
                    }
                }
            }
        }
    }
}

/// Where the last pass of a clip ends, or none if it has no pass.
fn end(placed: &PatternPlacement, length: ClipLength) -> Option<SongTick> {
    let last = match placed.loop_mode {
        LoopMode::Clip => 0,
        LoopMode::Repeat => {
            let whole = placed
                .length_override
                .map_or(length.as_u64(), TickSpan::as_u64);
            whole.checked_sub(1)?.checked_div(length.as_u64())?
        }
    };
    let binding = placed
        .clock_binding(length, PlacementPass::new(last))
        .ok()?;
    let end = binding.song_tick(binding.local_end()).ok()?;
    u64::try_from(end.as_i128()).ok().map(SongTick::new)
}

#[cfg(test)]
mod tests;
