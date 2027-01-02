use super::*;
use perty_project::{
    authoring::operations::{AutomationEdit, AutomationLaneDraft},
    automation::AutomationCurve,
    sampling::UnitValue,
    timeline::{ClipPoint, MixParameter, RelativeTarget},
};

fn draft(pattern: PatternId, target: RelativeTarget, values: &[(u64, f32)]) -> AutomationLaneDraft {
    AutomationLaneDraft::Pattern {
        pattern,
        target,
        points: values
            .iter()
            .map(|&(at, v)| ClipPoint {
                at: ClipTick::new(at),
                value: UnitValue::try_from(v).unwrap(),
                curve: AutomationCurve::Step,
            })
            .collect(),
    }
}
fn start(target: RelativeTarget, values: &[(u64, f32)]) -> (ApplicationCore, PatternLoopPlayback) {
    let (mut service, pattern, instrument) = open_subtractive_service(120.0, 960);
    assert_eq!(
        service
            .execute(
                service.snapshot().revision().expected(),
                AtomicEdit::new(vec![
                    ProjectOperation::AddNote {
                        pattern: PatternTarget::Existing(pattern),
                        draft: note_draft(0, 930, 60, 0.8)
                    },
                    ProjectOperation::Automation(AutomationEdit::Create(draft(
                        pattern, target, values
                    ))),
                ])
            )
            .unwrap()
            .effect(),
        OperationEffect::Complete
    );
    let player = PatternLoopPlayback::prepare_pattern(
        &service.snapshot(),
        pattern,
        instrument,
        DeviceSampleRate::new(48000).unwrap(),
    )
    .unwrap();
    assert!(player.parameter_warnings().is_empty());
    (service, player)
}
#[test]
fn loop_follows_mix_points_across_wraps_and_irregular_buffers() {
    for (target, off, on) in [
        (
            RelativeTarget::ThisTrackPerformanceMix(MixParameter::Volume),
            0.,
            1.,
        ),
        (
            RelativeTarget::ThisSourceChannelMix(MixParameter::Mute),
            1.,
            0.,
        ),
        (RelativeTarget::ThisSourcePatchTrim, 0., 0.5),
        (RelativeTarget::ThisSourceInstanceTrim, 0., 0.5),
    ] {
        let (_, mut player) = start(target.clone(), &[(0, off), (240, on)]);
        let len = usize::try_from(player.clock().loop_frames().as_u64()).unwrap();
        let mut audio = vec![0.; len * 4];
        for block in audio.chunks_mut(254) {
            let result = player.render(block).unwrap();
            assert!(result.event_diagnostics.is_empty());
        }
        for pass in audio.chunks_exact(len * 2) {
            assert!(peak_abs(&pass[len / 4..len / 3]) < 0.00001, "{target:?}");
            assert!(peak_abs(&pass[len..len * 3 / 2]) > 0.00001, "{target:?}");
        }
    }
}

fn peak(player: &mut PatternLoopPlayback) -> f32 {
    let mut buffer = [0.; 4096];
    assert!(
        player
            .render(&mut buffer)
            .unwrap()
            .event_diagnostics
            .is_empty()
    );
    peak_abs(&buffer[2048..])
}

#[test]
fn edit_in_place_and_held_channel_dial() {
    use perty_render::owned_patch::jobs::{Dial, LiveParameterTarget, ParameterValue};
    let target = RelativeTarget::ThisSourceChannelMix(MixParameter::Volume);
    let (mut service, mut player) = start(target.clone(), &[(0, 1.)]);
    assert!(peak(&mut player) > 0.00001);
    let before = service.snapshot();
    let data = before.document().data();
    let pattern = &data.patterns[0];
    let position = player.clock().producer_position().unwrap();
    let op = AutomationEdit::Update {
        lane: pattern.automation[0].id,
        draft: draft(pattern.id, target, &[(0, 0.)]),
    };
    assert_eq!(
        service
            .execute(
                before.revision().expected(),
                AtomicEdit::single(ProjectOperation::Automation(op))
            )
            .unwrap()
            .effect(),
        OperationEffect::Complete
    );
    let report = player
        .apply_snapshot_update(&before, &service.snapshot())
        .unwrap();
    assert_eq!(report.outcome, PatternUpdateOutcome::AppliedMidPass);
    assert_eq!(player.clock().producer_position().unwrap(), position);
    assert!(peak(&mut player) < 0.00001);
    let dial = LiveParameterTarget::ChannelMix {
        channel: data.instruments[0].channel.id,
        parameter: MixParameter::Volume,
    };
    let value = ParameterValue::new(1.).unwrap();
    let _version = player.set_parameter(&dial, value, Dial::Held).unwrap();
    assert!(peak(&mut player) > 0.00001);
    let _version = player.set_parameter(&dial, value, Dial::LetGo).unwrap();
    assert!(peak(&mut player) < 0.00001);
}

#[test]
fn seeking_back_before_the_first_point_restores_the_original_volume() {
    let (_, mut player) = start(
        RelativeTarget::ThisTrackPerformanceMix(MixParameter::Volume),
        &[(240, 0.)],
    );
    assert!(peak(&mut player) > 0.00001);
    player.seek(ClipTick::new(480)).unwrap();
    assert!(peak(&mut player) < 0.00001);
    player.seek(ClipTick::new(0)).unwrap();
    assert!(peak(&mut player) > 0.00001);
}
