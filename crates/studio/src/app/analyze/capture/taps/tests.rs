use super::*;
use perty_core::midi::MidiNote;
use perty_engine::plan::VoiceInstanceIndex;
use perty_project::{
    authoring::operations::{
        GraphTarget, InstrumentEdit, InstrumentProperty, NativeNodeFactory, NodeDraft,
        ProjectOperation,
    },
    document::Oversampling,
    graph::NodeDefinition,
};
use perty_render::owned_patch::jobs::audition::CutoffControls;

#[test]
fn fixed_slots_share_no_aliases_and_preserve_the_device_clock() -> Result<(), Error> {
    for (mode, factor) in [
        (Oversampling::One, 1),
        (Oversampling::Two, 2),
        (Oversampling::Four, 4),
    ] {
        let mut song = crate::song::Song::connection_lab().map_err(crate::document::app_error)?;
        let mut cable = song.case.take().ok_or("cable")?.cable;
        song.connect(cable.clone())
            .map_err(crate::document::app_error)?;
        let instrument = song.core.snapshot().document().data().instruments[0].id;
        song.apply(ProjectOperation::Instrument(InstrumentEdit::SetProperty {
            instrument,
            property: InstrumentProperty::Oversampling(mode),
        }))
        .map_err(crate::document::app_error)?;
        let rate = DeviceSampleRate::DVD_QUALITY;
        let prepare =
            |s| Audition::prepare(s, instrument, MidiNote::A4, rate, CutoffControls::Available);
        let before = song.core.snapshot();
        let mut plain = prepare(&before)?;
        let settings = serde_json::from_value(serde_json::json!({
            "gain":1.0, "time_scale":0.02, "trigger_level":0.5, "initially_frozen":false
        }))?;
        song.apply(ProjectOperation::AddNode {
            graph: GraphTarget::Existing(cable.graph),
            draft: NodeDraft {
                description: String::new(),
                factory: NativeNodeFactory::SignalMonitor(settings),
            },
        })
        .map_err(crate::document::app_error)?;
        let node = song.core.snapshot().document().data().instruments[0]
            .patch
            .graph
            .nodes
            .iter()
            .find(|n| matches!(n.definition, NodeDefinition::SignalMonitor(_)))
            .ok_or("monitor")?
            .id;
        cable.to.node = node;
        cable.to.port = "in".to_owned().try_into()?;
        song.connect(cable).map_err(crate::document::app_error)?;
        let snapshot = song.core.snapshot();
        let mut measured = prepare(&snapshot)?;
        let input = Input {
            arming: Arming::default(),
            pending: Arc::default(),
            enabled: Arc::new(AtomicBool::new(true)),
            thread: Arc::default(),
        };
        let instance = VoiceInstanceIndex::FIRST;
        let monitor = ObservationTarget::VoiceObserverNode { node, instance };
        let (tx, _rx) = mpsc::sync_channel(1);
        input.arming.select(&tx, &input.enabled, monitor.clone())?;
        assert!(
            input
                .arming
                .select(
                    &tx,
                    &input.enabled,
                    ObservationTarget::InstrumentVoiceOutput {
                        instrument,
                        instance
                    }
                )
                .is_err()
        );
        let mut clock = input
            .key(
                &mut measured,
                rate,
                snapshot.document().data().instruments[0].channel.id,
                MidiNote::A4,
                true,
                "Fixture".into(),
            )
            .ok_or("reader")?;
        let mut feed = input.pending.lock().unwrap().take().ok_or("feed")??;
        assert_eq!(feed.target, monitor);
        let output = ObservationTarget::InstrumentVoiceOutput {
            instrument,
            instance,
        };
        let sources = feed.sources();
        let slots = sources
            .iter()
            .map(|s| measured.observation().resolve(&s.target).unwrap().index())
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(slots.len(), sources.len());
        assert!(sources.iter().any(|s| s.target == monitor));
        assert!(sources.iter().any(|s| s.target == output));
        feed.select(monitor.clone())?;
        measured.press()?;
        plain.press()?;
        for next in [monitor.clone(), output] {
            feed.select(next.clone())?;
            assert!(feed.clip(false).is_none());
            assert_eq!(feed.hub.active_slot_count(), 1);
            for _ in 0..8 {
                let mut a = [0.; 512];
                let mut b = [0.; 512];
                plain.render(&mut a)?;
                measured.render(&mut b)?;
                assert_eq!(a.map(f32::to_bits), b.map(f32::to_bits));
                clock.advance(FrameCount::new(256), FrameCount::ZERO, false);
                assert!(!feed.poll());
            }
            let clip = feed.clip(false).ok_or("empty tap")?;
            assert_eq!(clip.rate.as_u32(), 48000 * factor);
            assert_eq!(clip.missed, FrameCount::ZERO);
            assert_eq!(clip.source.as_ref().unwrap().target, next);
            assert_eq!(
                clip.mono,
                matches!(next, ObservationTarget::VoiceObserverNode { .. })
            );
            if clip.mono {
                assert!(clip.samples.iter().all(|[l, r]| l == r));
                assert_eq!(clip.channel(Channel::Side), Channel::Mid);
            }
            assert!(clip.samples.iter().flatten().any(|x| x.abs() > 1e-6));
            clock.advance(FrameCount::ZERO, FrameCount::new(128), false);
            assert_eq!(
                clip.samples.len() - feed.clip(false).ok_or("lag")?.samples.len(),
                128 * usize::try_from(factor)?
            );
            clock.advance(FrameCount::ZERO, FrameCount::ZERO, false);
        }
        assert_eq!(snapshot.revision(), song.core.snapshot().revision());
        let selected = feed.target.clone();
        feed.request(ObservationTarget::VoiceObserverNode {
            node,
            instance: VoiceInstanceIndex::new(999),
        });
        assert!(feed.lost.is_some());
        assert_eq!(feed.hub.active_slot_count(), 0);
        assert!(feed.clip(false).is_none());
        feed.select(selected)?;
        assert_eq!(feed.hub.active_slot_count(), 1);
        let previous = feed.selection.as_ref().ok_or("selection")?;
        let (again, _rx2) = mpsc::sync_channel(1);
        input
            .arming
            .select(&again, &input.enabled, monitor.clone())?;
        input.arming.clear_if_current(previous, Choice::Automatic);
        input.arming.changed(&snapshot, &snapshot);
        assert!(matches!(input.arming.current(), Choice::Selected(_)));
        input.arming.changed(&snapshot, &before);
        assert!(matches!(input.arming.current(), Choice::Rewired(_)));
        measured.interrupt()?;
        plain.interrupt()?;
    }
    Ok(())
}
