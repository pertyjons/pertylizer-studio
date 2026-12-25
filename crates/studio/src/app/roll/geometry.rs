//! Conversions between grid cells, notes and painted boxes.
use super::*;

pub(super) fn step(tick: ClipTick) -> f64 {
    tick.as_u64() as f64 / STEP.as_u64() as f64
}

pub(super) fn tone_at(grid: Geometry, at: Point, high: MidiNote, snap: TickSpan) -> Option<Tone> {
    let (_, row) = grid.cell(at)?;
    // Round down to the containing tick. The grid spans at most u32::MAX columns.
    let tick = (grid.column(at.x()) * STEP.as_u64() as f64).floor() as u64;
    Some(Tone {
        start: ClipTick::new(tick / snap.as_u64() * snap.as_u64()),
        pitch: MidiNote::new(high.as_u8().checked_sub(u8::try_from(row).ok()?)?).ok()?,
        length: snap,
        velocity: NoteVelocity::new(UnitValue::MAX),
    })
}

pub(super) fn hit(bar: &Bar, cell: Tone) -> Option<(NoteId, Tone)> {
    bar.notes
        .iter()
        .copied()
        .find(|(_, n)| n.pitch == cell.pitch && n.start <= cell.start && cell.start < n.end())
}

pub(super) fn note_box(
    g: Geometry,
    tone: Tone,
    high: MidiNote,
) -> Result<Rect, pert_ui::GeometryError> {
    let x = g.x(step(tone.start));
    Rect::new(
        x,
        g.y(high.as_u8() - tone.pitch.as_u8()),
        (g.x(step(tone.end())) - x).max(1.),
        g.height,
    )
}
