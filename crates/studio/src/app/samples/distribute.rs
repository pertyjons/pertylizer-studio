//! Reassign existing zones without changing their order or velocity layers.
use super::*;
use perty_project::authoring::operations::AtomicEdit;

#[derive(Clone, Copy)]
pub(super) enum Layout {
    Roots,
    Pads(MidiNote),
}

impl Layout {
    pub(super) fn edit(self, snap: &ProjectSnapshot, id: SampleMapId) -> Result<AtomicEdit, Error> {
        let map = snap
            .document()
            .data()
            .sampling
            .maps()
            .iter()
            .find(|m| m.id() == id)
            .ok_or("Missing sample map")?;
        let view = SampleMapEditor::default().view(snap, id)?;
        let mut roots: Vec<_> = map
            .zones()
            .iter()
            .map(|z| z.settings().root_key().as_u8())
            .collect();
        roots.sort_unstable();
        roots.dedup();
        let mut edits = Vec::new();
        for (i, z) in map.zones().iter().enumerate() {
            let s = z.settings();
            let (keys, root) = match self {
                Self::Pads(first) => {
                    let pitch = pad(first, i)?;
                    (KeyRange::new(pitch, pitch)?, pitch)
                }
                Self::Roots => {
                    let key = s.root_key().as_u8();
                    let index = roots.partition_point(|&r| r < key);
                    // The lower root wins ties. Equal roots share their entire range.
                    let low = roots[..index].last().map_or(0, |r| r.midpoint(key) + 1);
                    let high = roots.get(index + 1).map_or(127, |r| key.midpoint(*r));
                    (
                        KeyRange::new(MidiNote::new(low)?, MidiNote::new(high)?)?,
                        s.root_key(),
                    )
                }
            };
            if keys == s.keys() && root == s.root_key() {
                continue;
            }
            let settings = SampleZoneSettings::new(
                keys,
                s.velocities(),
                root,
                s.fine_tune(),
                s.region(),
                s.loop_region(),
                s.gain(),
            )?;
            let intent = view.intent(SampleMapAction::SetZone {
                zone: z.id(),
                sample: z.sample(),
                settings,
            })?;
            edits.push(ProjectOperation::EditSampleMap {
                map: id,
                action: intent.action(),
            });
        }
        if edits.is_empty() {
            return Err("Zones already match this layout".into());
        }
        Ok(AtomicEdit::new(edits))
    }
}

impl Editor {
    pub(super) fn distribute_controls(
        self: &Rc<Self>,
        rows: &mut Vec<Element>,
        id: SampleMapId,
        note: Signal<String>,
    ) {
        rows.push(self.button(
            "map-roots",
            "Spread by root key",
            "Assign every MIDI key to the nearest saved root, retaining velocity layers",
            move |e, snap| {
                e.check_draft()?;
                e.owner
                    .borrow_mut()
                    .apply_all(Layout::Roots.edit(snap, id)?)
            },
        ));
        rows.push(self.button("map-pads","One key per zone","Set keys and roots in list order starting at the audition key, retaining velocity ranges",move |e,snap|{
            e.check_draft()?;
            let first=MidiNote::new(note.get()?.parse()?)?;
            e.owner.borrow_mut().apply_all(Layout::Pads(first).edit(snap,id)?)
        }));
    }
}

/// Replace the selected zone with one-shot transient slices in a single undo step.
pub(super) fn slice(
    snap: &ProjectSnapshot,
    id: SampleMapId,
    target: SampleZoneId,
    first: MidiNote,
) -> Result<AtomicEdit, Error> {
    let regions = transient_regions(snap, id, target)?;
    slice_regions(snap, id, target, first, regions)
}

/// Replace the selected zone with evenly spaced beat-grid slices at the project tempo.
pub(super) fn slice_beat_grid(
    snap: &ProjectSnapshot,
    id: SampleMapId,
    target: SampleZoneId,
    first: MidiNote,
    division: process::beat_grid::BeatDivision,
) -> Result<AtomicEdit, Error> {
    let regions = beat_grid_regions(snap, id, target, division)?;
    slice_regions(snap, id, target, first, regions)
}

pub(super) fn transient_regions(
    snap: &ProjectSnapshot,
    id: SampleMapId,
    target: SampleZoneId,
) -> Result<Vec<SampleRegion>, Error> {
    let view = SampleMapEditor::default().view(snap, id)?;
    let zone = view
        .rows()
        .find(|z| z.id() == target)
        .ok_or("Missing zone")?;
    let pcm = asset(snap, view.sample(zone.sample())?)?;
    process::transient::slices(pcm, zone.settings().region())
}

pub(super) fn beat_grid_regions(
    snap: &ProjectSnapshot,
    id: SampleMapId,
    target: SampleZoneId,
    division: process::beat_grid::BeatDivision,
) -> Result<Vec<SampleRegion>, Error> {
    let view = SampleMapEditor::default().view(snap, id)?;
    let zone = view
        .rows()
        .find(|z| z.id() == target)
        .ok_or("Missing zone")?;
    let pcm = asset(snap, view.sample(zone.sample())?)?;
    let bpm = snap.document().data().transport.default_tempo.as_f64();
    process::beat_grid::slices(pcm, zone.settings().region(), bpm, division)
}

/// Verify that the zone and underlying PCM asset captured by a slice draft have not changed.
pub(super) fn verify_slice_target(
    snap: &ProjectSnapshot,
    id: SampleMapId,
    expected_zone: SampleZone,
    expected_pcm: perty_project::assets::AssetId,
) -> Result<(), Error> {
    let view = SampleMapEditor::default().view(snap, id)?;
    let current = view
        .rows()
        .find(|z| z.id() == expected_zone.id())
        .ok_or("Zone was removed since marker editing began")?;
    if *current != expected_zone {
        return Err("Zone changed since marker editing began · reopen markers from the map".into());
    }
    let pcm = view.sample(current.sample())?.pcm();
    if pcm != expected_pcm {
        return Err("Sample audio changed since marker editing began".into());
    }
    Ok(())
}

/// Replace `target` with ordinary one-shot `SampleZone`s for `regions` in one undo step.
pub(super) fn slice_regions(
    snap: &ProjectSnapshot,
    id: SampleMapId,
    target: SampleZoneId,
    first: MidiNote,
    regions: Vec<SampleRegion>,
) -> Result<AtomicEdit, Error> {
    if regions.len() < 2 {
        return Err("At least two slices are required to split a zone".into());
    }
    let view = SampleMapEditor::default().view(snap, id)?;
    let zone = view
        .rows()
        .find(|z| z.id() == target)
        .ok_or("Missing zone")?;
    let sample = zone.sample();
    let s = zone.settings();
    let mut edits = Vec::with_capacity(regions.len());
    for (i, region) in regions.into_iter().enumerate() {
        let pitch = pad(first, i)?;
        let settings = SampleZoneSettings::new(
            KeyRange::new(pitch, pitch)?,
            s.velocities(),
            pitch,
            s.fine_tune(),
            region,
            None,
            s.gain(),
        )?;
        if view
            .rows()
            .any(|z| z.id() != target && fields::overlaps(settings, z.settings()))
        {
            return Err(format!(
                "Key {} overlaps another zone · choose a free range",
                pitch.as_u8()
            )
            .into());
        }
        let action = if i == 0 {
            SampleMapAction::SetZone {
                zone: target,
                sample,
                settings,
            }
        } else {
            SampleMapAction::Append { sample, settings }
        };
        edits.push(ProjectOperation::EditSampleMap {
            map: id,
            action: view.intent(action)?.action(),
        });
    }
    Ok(AtomicEdit::new(edits))
}

fn pad(first: MidiNote, i: usize) -> Result<MidiNote, Error> {
    let key = usize::from(first.as_u8()) + i;
    if key > 127 {
        return Err("Zones exceed MIDI key 127 · choose a lower audition key".into());
    }
    Ok(MidiNote::new(u8::try_from(key)?)?)
}
