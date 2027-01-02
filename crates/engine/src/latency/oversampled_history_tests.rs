use super::*;
use crate::oversampling::InstrumentRate;
use crate::quantities::{Gain, Milliseconds, NormalizedValue, Seconds};
use crate::tuning::PreparedTuning;
use crate::voice::{GrainSource, GrainSourceKind, GrainWindow, GranularOscSettings, PlayDirection};

#[test]
fn guarded_history_bytes_uses_effective_oversampled_rate_and_decimator_history() {
    let settings = GranularOscSettings {
        source: GrainSourceKind::Waveform(GrainSource::Sine),
        grain_size: Milliseconds::new(20.0).unwrap(),
        density: NormalizedValue::new(0.5).unwrap(),
        position: NormalizedValue::new(0.5).unwrap(),
        pos_spread: NormalizedValue::ZERO,
        pitch_spread: NormalizedValue::ZERO,
        pan_spread: NormalizedValue::ZERO,
        window: GrainWindow::Hann,
        level: Gain::UNITY,
        freeze: false,
        glide_time: Seconds::ZERO,
        pitch_tracking: true,
        direction: PlayDirection::Forward,
        scan_rate: Gain::UNITY,
    };
    let build = |rate: InstrumentRate| {
        GraphIr::builder()
            .instrument_scope(
                crate::ir::ExecutionScope::Voice,
                PreparedTuning::equal_temperament().unwrap(),
                Seconds::ZERO,
                rate,
            )
            .node(
                NodeId::new(1),
                IrNodeKind::GranularOsc { settings },
                crate::ir::ExecutionScope::Voice,
            )
            .node(
                NodeId::new(2),
                IrNodeKind::Output,
                crate::ir::ExecutionScope::Global,
            )
            .connect(
                (NodeId::new(1), crate::ir::PortId::FIRST),
                (NodeId::new(2), crate::ir::PortId::FIRST),
                SignalDomain::Audio,
            )
            .build()
            .unwrap()
    };
    let rate = SampleRate::new(24_000.0).unwrap();
    let base_ir = build(InstrumentRate::Base);
    let double_ir = build(InstrumentRate::Double);
    let base_bytes = guarded_history_bytes(&base_ir, rate, 4, 0);
    let double_bytes = guarded_history_bytes(&double_ir, rate, 4, 0);
    let expected_base = crate::node::history_bytes(IrNodeKind::GranularOsc { settings }, rate) * 4;
    // GranularOsc declares three mono output ports (out, out_l, out_r); at Double (2x),
    // voice-to-global conversion adds 95 decimator history frames per output channel.
    let decimator_bytes = (InstrumentRate::Double.history() as u64) * 3 * size_of::<f32>() as u64;
    let expected_double = crate::node::history_bytes(
        IrNodeKind::GranularOsc { settings },
        SampleRate::new(48_000.0).unwrap(),
    ) * 4
        + decimator_bytes;
    assert_eq!(base_bytes, expected_base);
    assert_eq!(double_bytes, expected_double);
    assert_eq!(double_bytes, double_ir.history_bytes(rate, 4));
    assert!(decimator_bytes > 0);
    assert!(double_bytes > base_bytes);
}
