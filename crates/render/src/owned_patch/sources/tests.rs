use super::*;
use crate::tests::owned_patch_cases::{capture, fixture, limits, profile, requests};
use perty_engine::tempo::projection::IntervalProjectionDisposition;
use perty_project::transport::TempoBpm;

#[test]
fn omitted_collapsed_and_effect_metadata_is_reported() {
    use perty_core::midi::MidiNote;
    use perty_project::{
        authoring::AllocationAuthority, graph::GraphNode, identity::NodeId, notes::TickSpan,
        sampling::KeyRange,
    };
    for case in 0..5 {
        let (mut data, assets) = fixture();
        match case {
            0 => {
                data.instruments[0].performance.key_range =
                    KeyRange::new(MidiNote::new(0).unwrap(), MidiNote::new(60).unwrap()).unwrap()
            }
            1 => {
                data.patterns[0].notes[0].pitch = MidiNote::new(127).unwrap();
                data.instruments[0].performance.transpose =
                    serde_json::from_value(serde_json::json!(1.0)).unwrap();
            }
            2 => data.patterns[0].notes[0].duration = Some(TickSpan::new(0)),
            3 => data.transport.default_tempo = TempoBpm::try_from(1_000_000_000.0).unwrap(),
            4 => {
                let authority = AllocationAuthority::open(data.allocation.clone());
                let mut batch = authority.begin();
                for master in [false, true] {
                    let id: NodeId = batch.allocate().unwrap();
                    let node = GraphNode {
                        id,
                        description: "Dormant effect metadata witness".into(),
                        definition: serde_json::from_str(
                            r#"{"distortion":{"mode":"SoftClip","drive":0.9,"tone":0.6,"mix":1.0,"bit_depth":16.0}}"#,
                        ).unwrap(),
                    };
                    let (graph, order) = if master {
                        (&mut data.master.effects, &mut data.master.effect_order)
                    } else {
                        let channel = &mut data.instruments[0].channel;
                        (&mut channel.inserts, &mut channel.insert_order)
                    };
                    graph.nodes.push(node);
                    order.push(id);
                }
                let mut inert = data.instruments[0].patch.graph.nodes[1].clone();
                inert.id = batch.allocate().unwrap();
                data.instruments[0].patch.graph.nodes.push(inert);
                data.allocation = batch.candidate_snapshot(&authority).unwrap();
            }
            _ => unreachable!(),
        }
        let snapshot = capture(data, assets);
        let selected = requests(&snapshot);
        for policy in [MixPolicy::FloatHeadroom, MixPolicy::V1Saturation] {
            let new = sources::compile(&snapshot, &selected, profile(), limits(), policy).unwrap();
            let dispositions = new.notes().projection().dispositions();
            match case {
                0 => assert!(dispositions.iter().any(|d| matches!(d, IntervalProjectionDisposition::Omitted(n) if n.voice_filter() == Some(VoiceFilter::KeyRange)))),
                1 => assert!(dispositions.iter().any(|d| matches!(d, IntervalProjectionDisposition::Omitted(n) if n.voice_filter() == Some(VoiceFilter::InstanceTranspose)))),
                2 => assert!(dispositions.iter().any(|d| matches!(d, IntervalProjectionDisposition::Omitted(n) if matches!(n.source(), perty_project::note_intervals::NoteIntervalDisposition::Suppressed(_))))),
                3 => assert!(dispositions.iter().any(|d| matches!(d, IntervalProjectionDisposition::Collapsed(_)))),
                4 => {
                    assert_eq!(new.dispositions().iter().filter(|d| matches!(d, Disposition::DormantEffectField { .. })).count(), 2);
                    assert!(new.dispositions().iter().any(|d| matches!(d, Disposition::InertNode(_))));
                }
                _ => unreachable!(),
            }
        }
    }
}
