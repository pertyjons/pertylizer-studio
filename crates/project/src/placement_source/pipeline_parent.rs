//! Complete frozen 9344f2c0 method. Name/visibility/import/call adapters only;
//! occurrence diagnostic representation uses the new checked capture helper.
use super::*;
impl ProjectSnapshot {
    pub(crate) fn prepare_placement_source_parent(
        &self,
        request: PlacementSourceRequest,
        limits: NoteTransformLimits,
        clock_capacity: NoteClockSegmentCount,
    ) -> Result<PreparedPlacementSource, PlacementSourceError> {
        let binding = self
            .document()
            .placement_clock_binding(request.placement, request.placement_pass)?;
        let required = binding.song_tick(binding.local_end())?;
        if i128::from(request.stop.as_u64()) < required.as_i128() {
            return Err(PlacementSourceError::StopBeforeEnd {
                stop: request.stop,
                required,
            });
        }
        let start = LocalNoteTick::new(0);
        let window = GeneratorWindow::new(start, binding.local_end())?;
        let stop =
            LocalNoteTick::new(i128::from(request.stop.as_u64()) - binding.origin().as_i128());
        let intervals = self.document().prepare_note_intervals_in_domain_parent(
            NoteIntervalRequest {
                placement: request.placement,
                placement_pass: request.placement_pass,
                transport_pass: request.transport_pass,
                generator_window: window,
                scope: NoteIntervalScope::new(
                    NoteOnsetSelection::new(start, binding.local_end())?,
                    stop,
                )?,
            },
            limits,
            clock_capacity,
            Some(window),
        )?;
        Ok(PreparedPlacementSource {
            capture: self.clone(),
            request,
            intervals,
        })
    }
}
