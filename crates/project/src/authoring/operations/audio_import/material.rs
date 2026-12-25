//! One native record builder for bounded counting and ordinary publication.
use super::*;
use crate::{
    assets::AssetId,
    document::{ChannelStrip, InstrumentInstance, PatchDefinition},
    graph::{GraphDefinition, GraphEndpoint, GraphNode, SamplerDefinition},
    identity::{SampleId, SampleMapId, SampleZoneId},
    notes::Note,
    patterns::Pattern,
    sampling::{SampleAsset, SampleMap, SampleZone, SamplingData},
};
pub(super) const OUTPUT_PORT: &str = "out";

#[derive(Clone, Copy)]
pub(super) struct MaterialIds {
    pub sample: SampleId,
    pub map: SampleMapId,
    pub zone: SampleZoneId,
    pub instrument: InstrumentId,
    patch: PatchId,
    channel: ChannelId,
    graph: GraphId,
    node: NodeId,
    inserts: GraphId,
    pattern: PatternId,
    note: NoteId,
    placement: PlacementId,
}
impl MaterialIds {
    pub(super) fn allocate(batch: &mut AllocationBatch) -> Result<Self, EditError> {
        Ok(Self {
            sample: batch.allocate()?,
            map: batch.allocate()?,
            zone: batch.allocate()?,
            instrument: batch.allocate()?,
            patch: batch.allocate()?,
            channel: batch.allocate()?,
            graph: batch.allocate()?,
            node: batch.allocate()?,
            inserts: batch.allocate()?,
            pattern: batch.allocate()?,
            note: batch.allocate()?,
            placement: batch.allocate()?,
        })
    }
    pub(super) fn counting() -> Result<Self, RecordedAudioMaterialError> {
        use crate::identity::PersistentId;
        fn id<I: PersistentId>(offset: u64) -> Result<I, RecordedAudioMaterialError> {
            I::try_from(u64::MAX - offset).map_err(|_| RecordedAudioMaterialError::Arithmetic)
        }
        Ok(Self {
            sample: id(0)?,
            map: id(1)?,
            zone: id(2)?,
            instrument: id(3)?,
            patch: id(4)?,
            channel: id(5)?,
            graph: id(6)?,
            node: id(7)?,
            inserts: id(8)?,
            pattern: id(9)?,
            note: id(10)?,
            placement: id(11)?,
        })
    }
    pub(super) fn created(self) -> [EntityIdentity; 12] {
        [
            EntityIdentity::of(self.sample),
            EntityIdentity::of(self.map),
            EntityIdentity::of(self.zone),
            EntityIdentity::of(self.node),
            EntityIdentity::of(self.graph),
            EntityIdentity::of(self.inserts),
            EntityIdentity::of(self.instrument),
            EntityIdentity::of(self.patch),
            EntityIdentity::of(self.channel),
            EntityIdentity::of(self.note),
            EntityIdentity::of(self.pattern),
            EntityIdentity::of(self.placement),
        ]
    }
    pub(super) fn edited(self) -> [EditedEntity; 12] {
        [
            EditedEntity::Sample(self.sample),
            EditedEntity::SampleMap(self.map),
            EditedEntity::SampleZone(self.zone),
            EditedEntity::Node(self.node),
            EditedEntity::Graph(self.graph),
            EditedEntity::Graph(self.inserts),
            EditedEntity::Instrument(self.instrument),
            EditedEntity::Patch(self.patch),
            EditedEntity::Channel(self.channel),
            EditedEntity::Note(self.note),
            EditedEntity::Pattern(self.pattern),
            EditedEntity::Placement(self.placement),
        ]
    }
}

pub(super) struct NativeMaterial {
    pub sample: SampleAsset,
    pub map: SampleMap,
    pub instrument: InstrumentInstance,
    pub pattern: Pattern,
    pub placement: Placement,
}
impl NativeMaterial {
    pub(super) fn build(
        pcm: AssetId,
        draft: RecordedAudioDraft,
        ids: MaterialIds,
    ) -> Result<Self, RecordedAudioMaterialError> {
        let RecordedAudioDraft {
            sample,
            map,
            sampler,
            trigger,
            track,
            mode: _,
        } = draft;
        trigger
            .start
            .as_u64()
            .checked_add(trigger.length.as_u64())
            .ok_or(RecordedAudioMaterialError::Definition(
                "recorded audio trigger end overflows",
            ))?;
        let root = map.settings.root_key();
        let sample = SampleAsset::new(
            ids.sample,
            sample.name,
            sample.description,
            pcm,
            sample.defaults,
            SampleSource::new(SampleOrigin::Recorded {}, None),
        );
        let map = SampleMap::new(
            ids.map,
            map.name,
            map.selection,
            budget::one(SampleZone::new(ids.zone, ids.sample, map.settings))?,
        )
        .map_err(|_| RecordedAudioMaterialError::Definition("invalid recorded sample map"))?;
        let instrument = Self::instrument(sampler, ids)?;
        let note = Note {
            id: ids.note,
            start: ClipTick::new(0),
            duration: Some(TickSpan::new(trigger.length.as_u64())),
            pitch: root,
            velocity: trigger.velocity,
            legato: false,
            glide: None,
            expression: None,
            ornament: None,
            note_graph: None,
        };
        let pattern = Pattern {
            id: ids.pattern,
            name: trigger.name,
            description: trigger.description,
            length: trigger.length,
            notes: budget::one(note)?,
            note_order: budget::one(ids.note)?,
            node_slots: vec![],
            automation: vec![],
            note_graph: None,
        };
        let placement = Placement::Pattern(PatternPlacement {
            id: ids.placement,
            pattern: ids.pattern,
            track,
            start: trigger.start,
            length_override: None,
            loop_mode: LoopMode::Clip,
            transpose: Transpose::try_from(perty_core::Semitones::ZERO)
                .map_err(|_| RecordedAudioMaterialError::Definition("invalid neutral transpose"))?,
            gain: LinearGain::try_from(perty_core::Gain::UNITY)
                .map_err(|_| RecordedAudioMaterialError::Definition("invalid neutral gain"))?,
            node_bindings: vec![],
        });
        Ok(Self {
            sample,
            map,
            instrument,
            pattern,
            placement,
        })
    }
    fn instrument(
        sampler: RecordedSamplerDraft,
        ids: MaterialIds,
    ) -> Result<InstrumentInstance, RecordedAudioMaterialError> {
        let RecordedSamplerDraft {
            name,
            description,
            category,
            color,
            performance,
            trim,
            patch,
            patch_trim,
            node_description,
            parameters,
            channel,
        } = sampler;
        let SamplerParameters {
            pitch_tracking,
            level,
            play_mode,
            direction,
            velocity_sensitivity,
            fine_tune,
            start_offset,
        } = parameters;
        let node = GraphNode {
            id: ids.node,
            description: node_description,
            definition: NodeDefinition::Sampler(SamplerDefinition {
                map: ids.map,
                pitch_tracking,
                level,
                play_mode,
                direction,
                velocity_sensitivity,
                fine_tune,
                start_offset,
            }),
        };
        let graph = GraphDefinition {
            id: ids.graph,
            nodes: budget::one(node)?,
            edges: vec![],
            output: Some(GraphEndpoint {
                node: ids.node,
                port: PortKey::try_from(budget::copy_text(OUTPUT_PORT)?).map_err(|_| {
                    RecordedAudioMaterialError::Definition("invalid sampler output port")
                })?,
            }),
        };
        Ok(InstrumentInstance {
            id: ids.instrument,
            name,
            description,
            category,
            color,
            performance,
            trim,
            patch: PatchDefinition {
                id: ids.patch,
                metadata: patch,
                graph,
                output_trim: patch_trim,
            },
            channel: ChannelStrip {
                id: ids.channel,
                mix: channel,
                inserts: GraphDefinition {
                    id: ids.inserts,
                    nodes: vec![],
                    edges: vec![],
                    output: None,
                },
                insert_order: vec![],
            },
        })
    }
    pub(super) fn append(self, candidate: &mut ProjectCandidate) -> Result<(), EditError> {
        let mut samples = candidate.sampling.samples().to_vec();
        let mut maps = candidate.sampling.maps().to_vec();
        samples.push(self.sample);
        maps.push(self.map);
        candidate.sampling = SamplingData::new(samples, maps)
            .map_err(|_| EditError::Invalid("invalid sampling edit"))?;
        candidate.instruments.push(self.instrument);
        candidate.patterns.push(self.pattern);
        candidate.placements.push(self.placement);
        Ok(())
    }
}
