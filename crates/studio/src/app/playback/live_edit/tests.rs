//! Which edits are live, and how the lane delivers them.
mod order;
use super::*;
use perty_core::units::{DeviceSampleRate, Gain, Semitones};
use perty_project::identity::NodeId;
use perty_render::owned_patch::jobs::audition::Audition;

/// Changes the trim of an instrument, which is a live edit.
fn trim(song: &mut crate::song::Song, gain: f32) -> Result<(), crate::document::Error> {
    use perty_project::authoring::operations::{ProjectOperation, RoutingEdit};
    let instrument = song.core.snapshot().document().data().instruments[0].id;
    let trim = perty_project::values::LinearGain::try_from(Gain::new(gain)?)?;
    song.apply(ProjectOperation::Routing(RoutingEdit::SetInstanceTrim {
        instrument,
        trim,
    }))?;
    Ok(())
}

#[test]
fn only_consecutive_edits_on_the_playing_instrument_qualify() -> Result<(), crate::document::Error>
{
    let mut song = crate::song::Song::connection_lab()?;
    let instrument = InstrumentId::try_from(23)?;
    let before = song.core.snapshot();
    trim(&mut song, 0.5)?;
    let middle = song.core.snapshot();
    trim(&mut song, 0.25)?;
    let after = song.core.snapshot();
    assert!(classify(&before, &after, Scope::Instrument(instrument)).is_none());
    assert!(
        classify(
            &before,
            &middle,
            Scope::Instrument(InstrumentId::try_from(24)?)
        )
        .is_none()
    );
    let first = classify(&before, &middle, Scope::Instrument(instrument))
        .ok_or("first trim")?
        .pop()
        .ok_or("empty")?;
    let last = classify(&middle, &after, Scope::Instrument(instrument))
        .ok_or("second trim")?
        .pop()
        .ok_or("empty")?;
    let lane = Lane::default();
    let first = lane.publish(first)?;
    let last = lane.publish(last)?;
    {
        let pending = lane.pending.lock().map_err(lane_error)?;
        assert_eq!(pending.entries.len(), 1);
        assert_eq!(pending.entries[0].edit.revision, after.revision());
    }
    assert!(lane.acknowledge(first)?);
    assert!(!lane.acknowledge(last)?);
    assert_eq!(
        lane.take_receipt()?.ok_or("receipt")?.edit.revision,
        after.revision()
    );
    assert!(lane.take_receipt()?.is_none());
    Ok(())
}

/// The settings of a module reach the plan as new settings, alone or beside a live edit.
#[test]
fn a_changed_setting_is_no_live_edit() -> Result<(), crate::document::Error> {
    let mut song = crate::song::Song::connection_lab()?;
    let instrument = InstrumentId::try_from(23)?;
    for (node, path, value) in [
        (43, "/cutoff", "900"),
        (44, "/release", "0.1"),
        (42, "/waveform", "\"Square\""),
    ] {
        let before = song.core.snapshot();
        let node = NodeId::try_from(node)?;
        song.write_field_json(before.revision().expected(), node, path, value)?;
        let after = song.core.snapshot();
        for scope in [Scope::Instrument(instrument), Scope::Arrangement] {
            assert!(classify(&before, &after, scope).is_none(), "{path}");
        }
    }
    Ok(())
}

#[test]
fn batch_confirms_both_filters_and_acknowledges_by_revision() -> Result<(), crate::document::Error>
{
    use perty_core::midi::MidiNote;
    use perty_render::owned_patch::jobs::audition::LiveControls;
    let mut song = crate::song::Song::of(serde_json::from_value(
        crate::audition_tests::two_filters()?,
    )?)?;
    let instrument = InstrumentId::try_from(23)?;
    let mut plan = Audition::prepare(
        &song.core.snapshot(),
        instrument,
        MidiNote::new(69)?,
        DeviceSampleRate::DVD_QUALITY,
        LiveControls::On,
    )?;
    plan.press()?;
    let lane = Lane::default();
    for (id, value) in [(43, 800.0), (55, 900.0), (43, 700.0)] {
        trim(&mut song, value / 1_000.0)?;
        lane.publish(Edit {
            phase: Phase::Committed,
            revision: song.core.snapshot().revision(),
            target: LiveParameterTarget::node_field(NodeId::try_from(id)?, "/cutoff"),
            value: ParameterValue::new(value)?,
        })?;
    }
    let mut batch = Vec::new();
    let sounding = plan.settings_revision();
    Lane::submit(
        lane.take()?,
        sounding,
        |edit| plan.set_parameter(&edit.target, edit.value, edit.dial()),
        &mut batch,
    )?;
    assert_eq!(batch.len(), 2);
    plan.render(&mut [0.; super::super::device::BLOCK * 2])?;
    let newest = applied(|t| plan.applied_parameter(t), &batch)?
        .latest
        .ok_or("missing receipt")?;
    assert!(lane.acknowledge(newest)?);
    assert_eq!(
        lane.take_receipt()?.ok_or("no receipt")?.edit.revision,
        song.core.snapshot().revision()
    );
    for (publication, version) in batch {
        assert_eq!(
            plan.applied_parameter(&publication.edit.target),
            Some(version)
        );
    }
    plan.interrupt()?;
    Ok(())
}

#[test]
fn rejects_added_pcm_assets() -> Result<(), crate::document::Error> {
    use perty_project::{
        assets::{
            CanonicalAsset, PcmShape, SourceChannelCount, SourceFrameCount, SourceSampleRate,
        },
        authoring::operations::{PcmSampleImport, ProjectOperation, SampleImportMetadata},
        sampling::{SampleDefaults, SampleOrigin, SampleSource},
    };
    let mut song = crate::song::Song::connection_lab()?;
    let before = song.core.snapshot();
    let shape = PcmShape::new(
        SourceSampleRate::try_from(DeviceSampleRate::DVD_QUALITY)?,
        SourceChannelCount::try_from(1)?,
        SourceFrameCount::try_from(8)?,
    );
    let sample = PcmSampleImport::new(
        CanonicalAsset::from_pcm(shape, &[0.25; 8])?,
        None,
        SampleImportMetadata {
            name: "Preview sample".into(),
            description: String::new(),
            defaults: SampleDefaults::new(None, None, None)?,
            source: SampleSource::new(SampleOrigin::Imported { path_hint: None }, None),
        },
        None,
    )?;
    song.apply(ProjectOperation::ImportPcmSample(sample))?;
    let after = song.core.snapshot();
    assert_eq!(
        after.assets().iter().count(),
        before.assets().iter().count() + 1
    );
    assert!(
        classify(
            &before,
            &after,
            Scope::Instrument(InstrumentId::try_from(23)?)
        )
        .is_none()
    );
    assert!(classify(&before, &after, Scope::Arrangement).is_none());
    Ok(())
}

#[test]
fn submit_arrangement_ignores_a_refused_restore_and_clears_override()
-> Result<(), crate::document::Error> {
    let mut song = crate::app::arrangement::lab()?;
    let track = song.core.snapshot().document().data().tracks[0].id();
    let pattern = song.core.snapshot().document().data().patterns[0].id;
    let filter = song.core.snapshot().document().data().instruments[0]
        .patch
        .graph
        .nodes
        .iter()
        .find(|n| matches!(n.definition, NodeDefinition::Filter(_)))
        .map(|n| n.id)
        .ok_or("missing filter")?;
    song.apply(
        perty_project::authoring::operations::ProjectOperation::PlaceClip(
            perty_project::authoring::operations::PlaceClip {
                source: perty_project::authoring::operations::ClipSource::Pattern {
                    pattern,
                    transpose: perty_project::values::Transpose::try_from(Semitones::ZERO)?,
                    gain: perty_project::values::LinearGain::try_from(Gain::UNITY)?,
                },
                track: perty_project::authoring::operations::TrackTarget::Existing(track),
                start: perty_project::automation::SongTick::new(0),
                length_override: None,
                loop_mode: perty_project::timeline::LoopMode::Clip,
                node_bindings: Vec::new(),
            },
        ),
    )?;
    let snap = song.core.snapshot();
    let mut playback = ArrangementPlayback::prepare(&snap, DeviceSampleRate::DVD_QUALITY)?;
    let lane = Lane::default();
    let target = LiveParameterTarget::node_field(filter, "/cutoff");
    let mut overrides = BTreeMap::new();
    let mut in_flight = Vec::new();
    // Valid preview populates preview_overrides.
    lane.publish(Edit {
        phase: Phase::Preview,
        revision: snap.revision(),
        target: target.clone(),
        value: ParameterValue::new(5_000.0)?,
    })?;
    assert!(
        lane.submit_arrangement(&mut playback, &snap, &mut overrides, &mut in_flight)?
            .rejected_commit
            .is_none()
    );
    assert_eq!(overrides.get(&target).map(|v| v.as_f32()), Some(5_000.0));
    assert_eq!(in_flight.len(), 1);
    // A restore to a refused value clears preview_overrides without erroring playback.
    lane.publish(Edit {
        phase: Phase::Restored,
        revision: snap.revision(),
        target: target.clone(),
        value: ParameterValue::new(-1.0)?,
    })?;
    let restore_outcome =
        lane.submit_arrangement(&mut playback, &snap, &mut overrides, &mut in_flight)?;
    assert!(restore_outcome.rejected_commit.is_none());
    assert!(restore_outcome.dismissed_preview);
    assert!(!overrides.contains_key(&target));
    // Explicit clear_override also clears a cached preview override.
    lane.publish(Edit {
        phase: Phase::Preview,
        revision: snap.revision(),
        target: target.clone(),
        value: ParameterValue::new(4_000.0)?,
    })?;
    assert!(
        lane.submit_arrangement(&mut playback, &snap, &mut overrides, &mut in_flight)?
            .rejected_commit
            .is_none()
    );
    assert!(overrides.contains_key(&target));
    lane.clear_override(target.clone())?;
    assert!(
        lane.submit_arrangement(&mut playback, &snap, &mut overrides, &mut in_flight)?
            .rejected_commit
            .is_none()
    );
    assert!(!overrides.contains_key(&target));
    // A preview for an unavailable/removed target must not be cached in preview_overrides.
    let missing_target = LiveParameterTarget::node_field(NodeId::try_from(999_999)?, "/cutoff");
    lane.publish(Edit {
        phase: Phase::Preview,
        revision: snap.revision(),
        target: missing_target.clone(),
        value: ParameterValue::new(1_500.0)?,
    })?;
    let missing_outcome =
        lane.submit_arrangement(&mut playback, &snap, &mut overrides, &mut in_flight)?;
    assert!(missing_outcome.rejected_commit.is_none());
    assert!(missing_outcome.dismissed_preview);
    assert!(!overrides.contains_key(&missing_target));
    // A rejected Committed edit reports its revision so the UI desynchronizes and recompiles.
    lane.publish(Edit {
        phase: Phase::Committed,
        revision: snap.revision(),
        target: target.clone(),
        value: ParameterValue::new(-1.0)?,
    })?;
    assert_eq!(
        lane.submit_arrangement(&mut playback, &snap, &mut overrides, &mut in_flight)?
            .rejected_commit,
        Some(snap.revision())
    );
    // Cancelling a gesture on top of a commit names an older revision. The refusal
    // still names the commit, or the project would count as playing.
    let changed = crate::app::mixer::returns::draft(&snap, Some(("reverb", "Room")));
    song.apply(changed.map_err(crate::document::app_error)?)?;
    let newer = song.core.snapshot().revision();
    assert!(newer.ordinal() > snap.revision().ordinal());
    for (phase, revision) in [
        (Phase::Committed, newer),
        (Phase::Preview, newer),
        (Phase::Restored, snap.revision()),
    ] {
        lane.publish(Edit {
            phase,
            revision,
            target: target.clone(),
            value: ParameterValue::new(-1.0)?,
        })?;
    }
    let outcome = lane.submit_arrangement(&mut playback, &snap, &mut overrides, &mut in_flight)?;
    assert_eq!(outcome.rejected_commit, Some(newer));
    // A gesture that cannot be restored is dropped, but not the commit under it.
    for phase in [Phase::Committed, Phase::Preview] {
        lane.publish(Edit {
            phase,
            revision: newer,
            target: target.clone(),
            value: ParameterValue::new(900.0)?,
        })?;
    }
    lane.clear_override(target.clone())?;
    let outcome = lane.submit_arrangement(&mut playback, &snap, &mut overrides, &mut in_flight)?;
    assert_eq!(outcome.rejected_commit, Some(newer));
    let outcome = lane.submit_arrangement(&mut playback, &snap, &mut overrides, &mut in_flight)?;
    assert_eq!(outcome.rejected_commit, None);
    playback.stop()?;
    Ok(())
}

/// A write of it reaches the plan as new settings, but the dial is heard before that.
#[test]
fn a_setting_without_a_live_edit_can_be_dragged_and_put_back() -> Result<(), crate::document::Error>
{
    let mut song = crate::app::arrangement_lab()?;
    let effect = Some(("eq", "EQ"));
    let draft = crate::app::mixer::returns::draft(&song.core.snapshot(), effect)?;
    song.apply(draft)?;
    let before = song.core.snapshot();
    let node = before.document().data().returns[0].effects.effects[0]
        .node
        .id;
    song.write_field_json(before.revision().expected(), node, "/bands/2/gain", "3.5")?;
    let after = song.core.snapshot();
    assert!(classify(&before, &after, Scope::Arrangement).is_none());
    song.dial_preview = Some(std::rc::Rc::new(|_, _, _| {}));
    let (_, target) = song.patch_preview(node, "/bands/2/gain").ok_or("preview")?;
    assert_eq!(
        read_target_value(&after, &target).map(ParameterValue::as_f32),
        Some(3.5)
    );
    Ok(())
}

/// A switch that sources move is restored as the others are after a preview.
#[test]
fn a_switch_has_a_value_to_restore() -> Result<(), crate::document::Error> {
    use perty_project::authoring::operations::{GraphTarget, NodeDraft, ProjectOperation};
    for kind in ["spectral_blur", "granular_fx"] {
        let mut song = crate::song::Song::connection_lab()?;
        let master = song.core.snapshot().document().data().master.effects.id;
        song.apply(ProjectOperation::AddNode {
            graph: GraphTarget::Existing(master),
            draft: NodeDraft {
                description: String::new(),
                factory: crate::app::patch::canvas::creation::factory(kind, None)?,
            },
        })?;
        let data = song.core.snapshot();
        let node = &data
            .document()
            .data()
            .master
            .effects
            .effects
            .last()
            .ok_or("node")?
            .node;
        let target = LiveParameterTarget::node_field(node.id, "/freeze");
        for (written, expected) in [("true", 1.0), ("false", 0.0)] {
            let before = song.core.snapshot();
            let revision = before.revision();
            if field_value(&before, node.id, "/freeze").map(|(value, _)| value) != Some(expected) {
                song.write_field_json(revision.expected(), node.id, "/freeze", written)?;
            }
            let value = read_target_value(&song.core.snapshot(), &target);
            assert_eq!(value.map(ParameterValue::as_f32), Some(expected), "{kind}");
        }
    }
    Ok(())
}
