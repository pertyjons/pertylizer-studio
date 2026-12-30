//! The instruments that a project graph contains.
use super::*;

/// A borrowed, validated request set. Iteration uses stable canonical IDs, not
/// document order or the order in which callers happened to collect requests.
#[derive(Clone, Copy)]
pub(in super::super) struct ProjectBindings<'a> {
    pub(super) snapshot: &'a ProjectSnapshot,
    pub(super) requests: &'a [PlacementSourceRequest],
}

pub(in super::super) fn requested_instance(
    snapshot: &ProjectSnapshot,
    request: &PlacementSourceRequest,
) -> Result<InstrumentId> {
    let placed = source_placement(snapshot, request)?;
    let track = snapshot
        .document()
        .data()
        .tracks
        .iter()
        .find_map(|track| match track {
            Track::Instrument(track) if track.id == placed.track => Some(track),
            _ => None,
        })
        .ok_or_else(|| unsupported(placed.id, "instrument track binding"))?;
    track
        .instrument
        .ok_or_else(|| unsupported(track.id, "unbound instrument"))
}

/// The instrument that a clip plays, if the clip can play at all.
pub(in super::super) fn checked_request(
    snapshot: &ProjectSnapshot,
    request: &PlacementSourceRequest,
) -> Result<InstrumentId> {
    let check = || {
        let placed = source_placement(snapshot, request)?;
        if placed.transpose.as_semitones().as_f32().abs() > 127.0 {
            return Err(unsupported(
                placed.id,
                "transpose outside supported keyboard-offset domain",
            ));
        }
        requested_instance(snapshot, request)
    };
    check().map_err(|fault: Fault| fault.in_part(Part::Clip(request.placement())))
}

impl<'a> ProjectBindings<'a> {
    pub(in super::super) fn prepare(
        snapshot: &'a ProjectSnapshot,
        requests: &'a [PlacementSourceRequest],
        limits: &NativeLimits,
    ) -> Result<Self> {
        if requests.len() > limits.passes.get() {
            return Err(Fault::Passes {
                required: SourcePassCount::new(requests.len()),
                limit: limits.passes,
            });
        }
        let first = requests.first();
        if first.is_none() {
            let data = snapshot.document().data();
            if !data.instruments.is_empty() || !data.placements.is_empty() {
                return Err(Fault::Project {
                    namespace: data.allocation.namespace(),
                    field: "empty note source request",
                });
            }
        }
        for request in requests {
            if first.is_some_and(|first| request.stop() != first.stop()) {
                return Err(unsupported(
                    request.placement(),
                    "program stop disagreement",
                ));
            }
            let _ = checked_request(snapshot, request)?;
        }
        let value = Self { snapshot, requests };
        for binding in value.iter() {
            let _ = binding?;
        }
        Ok(value)
    }
    pub(in super::super) fn iter(self) -> BindingIter<'a> {
        BindingIter {
            input: self,
            after: None,
            done: false,
        }
    }
}

pub(in super::super) struct BindingIter<'a> {
    pub(super) input: ProjectBindings<'a>,
    pub(super) after: Option<InstrumentId>,
    pub(super) done: bool,
}

impl<'a> Iterator for BindingIter<'a> {
    type Item = Result<Binding<'a>>;
    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }
        let next = (|| {
            let mut selected = None;
            for request in self.input.requests {
                let id = requested_instance(self.input.snapshot, request)?;
                if self.after.is_none_or(|after| id > after) && selected.is_none_or(|old| id < old)
                {
                    selected = Some(id);
                }
            }
            selected
                .map(|id| bind_instance(self.input.snapshot, id))
                .transpose()
        })();
        match next {
            Ok(Some(binding)) => {
                self.after = Some(binding.instance.id);
                Some(Ok(binding))
            }
            Ok(None) => {
                self.done = true;
                None
            }
            Err(error) => {
                self.done = true;
                Some(Err(error))
            }
        }
    }
}
