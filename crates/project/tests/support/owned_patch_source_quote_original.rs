//! Complete frozen 9344f2c0 method. Name/visibility/import/call adapters only;
//! occurrence diagnostic representation uses the new checked capture helper.
use super::*;
impl SourceAssemblyStorageQuote {
    pub(in super::super) fn for_binding_parent(
        snapshot: &ProjectSnapshot,
        binding: &Binding<'_>,
        requests: &[PlacementSourceRequest],
        limits: &NativeLimits,
        timing: TimingSiteStorageQuote,
        ownership: VoiceOwnership,
    ) -> Result<Self> {
        require_no_stealing(binding.instance)?;
        let data = snapshot.document().data();
        let shape = ownership.producer_shape(VoiceCount::measured(
            binding.instance.performance.max_voices.as_u32(),
        ));
        let dispositions = 1usize
            .checked_add(1)
            .and_then(|n| n.checked_add(binding.instance.channel.inserts.nodes.len()))
            .and_then(|n| n.checked_add(data.master.effects.nodes.len()))
            .and_then(|n| n.checked_add(binding.instance.patch.graph.nodes.len()))
            .and_then(|n| n.checked_add(requests.len()))
            .and_then(|n| n.checked_add(1))
            .and_then(|n| n.checked_add(timing.global_entries().get()))
            .ok_or(SourceStorageError::Layout("dispositions"))?;
        let contexts = SourceStorageEntries::new(requests.len());
        let inputs = SourceStorageEntries::new(limits.source.material.get());
        let dispositions = SourceStorageEntries::new(dispositions);
        let changes = SourceStorageEntries::new(data.transport.tempo_changes.len());
        let own = add(
            add(
                bytes::<PlacementSourceContext>(contexts, "contexts")?,
                bytes::<IntervalProjectionInput<NativeIntent>>(inputs, "inputs")?,
            )?,
            add(
                bytes::<Disposition>(dispositions, "dispositions")?,
                bytes::<TempoChange>(changes, "tempo changes")?,
            )?,
        )?;
        let map = TempoMapStorageQuote::for_change_ticks(
            data.transport
                .tempo_changes
                .iter()
                .map(|c| MusicalTick::new(c.at.as_u64())),
        )
        .map_err(SourceStorageError::from)?;
        let downstream =
            ProjectionInputCount::new(inputs.get().min(limits.projection.inputs.get()));
        let projection = IntervalProjectionStorageQuote::for_capacity::<NativeIntent>(downstream)
            .map_err(SourceStorageError::from)?;
        let notes = ProjectedNoteStorageQuote::for_capacity_with_producers::<NativeIntent>(
            downstream,
            shape.ranges(),
            shape.compiled(),
            StealingPolicy::None,
        )
        .map_err(SourceStorageError::from)?;
        let mut construction = own;
        for backing in [
            map.construction_backing_bound().get(),
            timing.backing_bytes()?.as_u64(),
            projection.construction_backing_bound().get(),
            notes.construction_backing_bound().get(),
        ] {
            construction = add(construction, RuntimeBytes::new(backing))?;
        }
        let mut retained = add(
            bytes::<PlacementSourceContext>(contexts, "contexts")?,
            bytes::<Disposition>(dispositions, "dispositions")?,
        )?;
        for backing in [
            map.retained_backing_bound().get(),
            projection.retained_backing_bound().get(),
            notes.retained_additional_backing_bound().get(),
        ] {
            retained = add(retained, RuntimeBytes::new(backing))?;
        }
        Ok(Self {
            contexts,
            inputs,
            dispositions,
            changes,
            own,
            construction,
            retained,
            shape,
            stealing: StealingPolicy::None,
            automation: automation::AutomationStorageQuote::EMPTY,
        })
    }
}
