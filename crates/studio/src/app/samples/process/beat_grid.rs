//! Beat-grid slice boundary calculation and editable manual slice markers.
use super::{CanonicalAsset, Error, SampleFrame, SampleRegion};

/// Maximum interior slice boundaries (128 slices, matching `transient::slices`).
pub(in crate::app::samples) const MAX_MARKERS: usize = 127;

/// Musical grid division used to slice a sample region at the project's tempo.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::app::samples) enum BeatDivision {
    Bar,
    Half,
    #[default]
    Quarter,
    Eighth,
    Sixteenth,
    EighthTriplet,
    SixteenthTriplet,
}

impl BeatDivision {
    pub(in crate::app::samples) const ALL: [Self; 7] = [
        Self::Bar,
        Self::Half,
        Self::Quarter,
        Self::Eighth,
        Self::Sixteenth,
        Self::EighthTriplet,
        Self::SixteenthTriplet,
    ];

    pub(in crate::app::samples) const fn label(self) -> &'static str {
        match self {
            Self::Bar => "1/1",
            Self::Half => "1/2",
            Self::Quarter => "1/4",
            Self::Eighth => "1/8",
            Self::Sixteenth => "1/16",
            Self::EighthTriplet => "1/8T",
            Self::SixteenthTriplet => "1/16T",
        }
    }

    /// Number of quarter-note beats per slice.
    pub(in crate::app::samples) const fn beats_per_slice(self) -> f64 {
        match self {
            Self::Bar => 4.0,
            Self::Half => 2.0,
            Self::Quarter => 1.0,
            Self::Eighth => 0.5,
            Self::Sixteenth => 0.25,
            Self::EighthTriplet => 1.0 / 3.0,
            Self::SixteenthTriplet => 1.0 / 6.0,
        }
    }
}

/// Partition `region` along evenly spaced beat-grid boundaries at `bpm`.
pub(in crate::app::samples) fn slices(
    pcm: &CanonicalAsset,
    region: SampleRegion,
    bpm: f64,
    division: BeatDivision,
) -> Result<Vec<SampleRegion>, Error> {
    if !bpm.is_finite() || bpm <= 0.0 {
        return Err("Tempo must be a positive finite BPM".into());
    }
    let shape = pcm.pcm_shape().ok_or("Missing PCM")?;
    let rate = shape.rate().as_device_rate().as_f64();
    let frames_per_slice = rate * (60.0 / bpm) * division.beats_per_slice();
    if !frames_per_slice.is_finite() || frames_per_slice < 1.0 {
        return Err("Grid slice is shorter than one audio frame".into());
    }

    let start = region.start().as_u64();
    let end = region.end().as_u64();
    // Absorb tiny rounding remainders (<= 2% of a division, at least 2 frames) into the
    // final beat slice so files rounded up by a few frames never get a sliver slice.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let min_tail = (frames_per_slice * 0.02).round().max(2.0) as u64;
    let mut regions = Vec::new();
    let mut prev = start;
    let mut step = 1_u64;
    loop {
        let offset = (step as f64 * frames_per_slice).round();
        if !offset.is_finite() || offset < 0.0 {
            return Err("Grid slice offset overflowed".into());
        }
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let boundary = start.saturating_add(offset as u64);
        if boundary >= end || end.saturating_sub(boundary) <= min_tail {
            break;
        }
        if boundary > prev {
            if regions.len() >= MAX_MARKERS {
                return Err(
                    "More than 128 slices · choose a wider division or shorten the zone".into(),
                );
            }
            regions.push(SampleRegion::new(
                SampleFrame::new(prev),
                SampleFrame::new(boundary),
            )?);
            prev = boundary;
        }
        step = step.saturating_add(1);
    }
    if regions.is_empty() {
        return Err("Zone is shorter than one grid division · choose a finer division".into());
    }
    regions.push(SampleRegion::new(SampleFrame::new(prev), region.end())?);
    Ok(regions)
}

/// Editable interior slice markers inside a fixed source `SampleRegion`.
///
/// Boundaries stay strictly ordered inside `(region.start(), region.end())`
/// with at most [`MAX_MARKERS`] interior points (128 resulting slices).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app::samples) struct SliceMarkers {
    region: SampleRegion,
    boundaries: Vec<SampleFrame>,
}

impl SliceMarkers {
    /// Extract interior boundaries from a contiguous slice partition of `region`.
    pub(in crate::app::samples) fn from_regions(
        region: SampleRegion,
        regions: &[SampleRegion],
    ) -> Result<Self, Error> {
        if regions.len() < 2 {
            return Err("At least two slices are needed to edit markers".into());
        }
        if regions.len() - 1 > MAX_MARKERS {
            return Err("More than 128 slices · reduce slice count first".into());
        }
        let mut boundaries = Vec::with_capacity(regions.len() - 1);
        let mut prev = region.start();
        for (i, slice) in regions.iter().enumerate() {
            if slice.start() != prev {
                return Err("Slice regions must be contiguous".into());
            }
            if i + 1 < regions.len() {
                if slice.end() <= prev || slice.end() >= region.end() {
                    return Err("Slice boundary must stay strictly inside the zone".into());
                }
                boundaries.push(slice.end());
            } else if slice.end() != region.end() {
                return Err("Last slice must end at the zone end".into());
            }
            prev = slice.end();
        }
        Ok(Self { region, boundaries })
    }

    pub(in crate::app::samples) fn boundaries(&self) -> &[SampleFrame] {
        &self.boundaries
    }

    pub(in crate::app::samples) fn slice_count(&self) -> usize {
        self.boundaries.len() + 1
    }

    /// Convert current markers back into contiguous `SampleRegion`s ready to commit as `SampleZone`s.
    pub(in crate::app::samples) fn regions(&self) -> Result<Vec<SampleRegion>, Error> {
        let mut out = Vec::with_capacity(self.boundaries.len() + 1);
        let mut prev = self.region.start();
        for &boundary in &self.boundaries {
            out.push(SampleRegion::new(prev, boundary)?);
            prev = boundary;
        }
        out.push(SampleRegion::new(prev, self.region.end())?);
        Ok(out)
    }

    /// Move interior boundary `index` to `target`, clamping strictly between its left and right neighbors.
    pub(in crate::app::samples) fn move_boundary(
        &mut self,
        index: usize,
        target: SampleFrame,
    ) -> Result<SampleFrame, Error> {
        if index >= self.boundaries.len() {
            return Err("Missing slice marker".into());
        }
        let left = if index == 0 {
            self.region.start().as_u64()
        } else {
            self.boundaries[index - 1].as_u64()
        };
        let right = if index + 1 == self.boundaries.len() {
            self.region.end().as_u64()
        } else {
            self.boundaries[index + 1].as_u64()
        };
        let min = left.saturating_add(1);
        let max = right.saturating_sub(1);
        if min > max {
            return Err("Adjacent markers leave no room to move".into());
        }
        let clamped = SampleFrame::new(target.as_u64().clamp(min, max));
        self.boundaries[index] = clamped;
        Ok(clamped)
    }

    /// Shift interior boundary `index` by signed `delta` frames, clamping between neighbors.
    pub(in crate::app::samples) fn nudge_boundary(
        &mut self,
        index: usize,
        delta: i64,
    ) -> Result<SampleFrame, Error> {
        let current = self
            .boundaries
            .get(index)
            .ok_or("Missing slice marker")?
            .as_u64();
        let next = if delta >= 0 {
            current.saturating_add(delta.unsigned_abs())
        } else {
            current.saturating_sub(delta.unsigned_abs())
        };
        self.move_boundary(index, SampleFrame::new(next))
    }

    /// Insert a new interior boundary at `frame` in sorted order.
    pub(in crate::app::samples) fn add_boundary(
        &mut self,
        frame: SampleFrame,
    ) -> Result<usize, Error> {
        if self.boundaries.len() >= MAX_MARKERS {
            return Err("Cannot exceed 128 slices".into());
        }
        if frame <= self.region.start() || frame >= self.region.end() {
            return Err("Marker must lie strictly inside the zone".into());
        }
        match self.boundaries.binary_search(&frame) {
            Ok(_) => Err("A slice marker already exists at that frame".into()),
            Err(pos) => {
                self.boundaries.insert(pos, frame);
                Ok(pos)
            }
        }
    }

    /// Remove interior boundary `index`.
    pub(in crate::app::samples) fn remove_boundary(&mut self, index: usize) -> Result<(), Error> {
        if index >= self.boundaries.len() {
            return Err("Missing slice marker".into());
        }
        let _ = self.boundaries.remove(index);
        Ok(())
    }

    /// Insert a new marker at the midpoint of the longest current slice.
    pub(in crate::app::samples) fn split_longest(&mut self) -> Result<usize, Error> {
        let mut best: Option<(u64, u64)> = None;
        let mut prev = self.region.start().as_u64();
        for next in self
            .boundaries
            .iter()
            .map(|f| f.as_u64())
            .chain(std::iter::once(self.region.end().as_u64()))
        {
            let span = next.saturating_sub(prev);
            if span >= 2 && best.is_none_or(|(best_span, _)| span > best_span) {
                best = Some((span, prev + span / 2));
            }
            prev = next;
        }
        let (_, mid) = best.ok_or("No slice is wide enough to split")?;
        self.add_boundary(SampleFrame::new(mid))
    }
}
