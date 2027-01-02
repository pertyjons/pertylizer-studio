//! Reads the lane on screen, and what lies behind it, from the document.
use super::*;
use perty_project::document::Track;

impl Editor {
    /// Where the song is on this sheet.
    pub(super) fn heard(&self, now: SongTick, reference: Option<PlacementId>) -> Option<TickSpan> {
        let Some(Inputs {
            subject: Subject::Pattern(id),
            ..
        }) = self.inputs
        else {
            return Some(TickSpan::new(now.as_u64()));
        };
        let snapshot = self.curves.snapshot();
        crate::app::phrase::playing(snapshot.document().data(), id?, now, reference)
            .map(|at| TickSpan::new(at.as_u64()))
    }

    pub(super) fn read_lane(&mut self, inputs: &Inputs) -> Result<(), RuntimeError> {
        self.clips.clear();
        self.color = None;
        self.plot = self
            .plot(inputs)
            .unwrap_or_else(|error| Err(error.to_string()));
        Ok(())
    }

    /// The lane, or else what to do to get one.
    fn plot(&mut self, inputs: &Inputs) -> Result<Result<Plot, String>, Error> {
        let snapshot = self.curves.snapshot();
        self.bars = match inputs.subject {
            Subject::Arrangement { .. } | Subject::Project => {
                snapshot.document().data().transport.bars()
            }
            Subject::Pattern(_) => SongBars::default(),
        };
        let (nothing, empty) = match inputs.subject {
            Subject::Project => ("Project", "Add a lane for the master or a return"),
            Subject::Arrangement { .. } => (
                "Select a track or a clip",
                "Add a lane to automate this track",
            ),
            Subject::Pattern(_) => ("Select a pattern", "Add a lane to automate this pattern"),
        };
        let Some(shown) = Curves::shown(&snapshot, inputs.subject, inputs.lane) else {
            return Ok(Err(nothing.to_owned()));
        };
        let data = snapshot.document().data();
        let last = (shown.lanes.iter())
            .filter_map(|lane| lane.points.last())
            .map(|point| point.at.as_u64())
            .max()
            .unwrap_or_default();
        let unit = self.sheet.unit.as_u64();
        match shown.owner {
            Owner::Track(_) | Owner::Project => {
                let track = match shown.owner {
                    Owner::Track(id) => Some(id),
                    _ => None,
                };
                let end = self.read_clips(data, track);
                // As long as the timeline above, which leaves room after the last clip.
                self.columns = u32::try_from(end.max(last).div_ceil(unit))
                    .unwrap_or(u32::MAX)
                    .saturating_add(12)
                    .max(16);
                self.end = TickSpan::new(u64::from(self.columns) * unit);
            }
            Owner::Pattern(id) => {
                let pattern = (data.patterns.iter())
                    .find(|pattern| pattern.id == id)
                    .ok_or("Pattern removed")?;
                self.end = TickSpan::new(pattern.length.as_u64());
                // Points can lie after the end, where they are not heard.
                let columns = self.end.as_u64().max(last).div_ceil(unit);
                self.columns = u32::try_from(columns).unwrap_or(u32::MAX).max(1);
                // Mark the part that plays only where there is another part.
                if last > self.end.as_u64() {
                    self.clips.push((0., self.sheet.column(self.end)));
                }
            }
        }
        let Some(lane) = shown.lane() else {
            return Ok(Err(empty.to_owned()));
        };
        let sections = self.curves.sections(&snapshot, shown.owner)?;
        Ok(Ok(Plot {
            owner: shown.owner,
            scale: targets::scale(&snapshot, shown.owner, &sections, lane)?,
            name: targets::name(&snapshot, shown.owner, &sections, &lane.target),
            lane: lane.clone(),
        }))
    }

    /// Marks the track's clips, and gives the end of the last clip in the song.
    fn read_clips(&mut self, data: &ProjectCandidate, id: Option<TrackId>) -> u64 {
        let mut end = 0;
        for placement in &data.placements {
            let Placement::Pattern(clip) = placement else {
                continue;
            };
            let pattern = data.patterns.iter().find(|p| p.id == clip.pattern);
            let Some(length) = clip
                .length_override
                .map(TickSpan::as_u64)
                .or_else(|| pattern.map(|pattern| pattern.length.as_u64()))
            else {
                continue;
            };
            let stop = clip.start.as_u64().saturating_add(length);
            end = end.max(stop);
            if Some(clip.track) == id {
                self.clips.push((
                    self.sheet.column(TickSpan::new(clip.start.as_u64())),
                    self.sheet.column(TickSpan::new(stop)),
                ));
            }
        }
        if let Some(Track::Instrument(track)) =
            data.tracks.iter().find(|track| Some(track.id()) == id)
        {
            let [r, g, b, _] = track.metadata.color.as_rgba();
            self.color = Some(Color::from_srgb8(r, g, b, 255));
        }
        end
    }
}
