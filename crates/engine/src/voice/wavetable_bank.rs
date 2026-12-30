use super::{LENGTH, SAMPLES, WAVES, WavetableSelect};

pub(crate) fn prepare(bank: WavetableSelect, samples: &mut [f32]) -> bool {
    if samples.len() != SAMPLES {
        return false;
    }
    for (wave, table) in samples.as_chunks_mut::<LENGTH>().0.iter_mut().enumerate() {
        let position = wave as f32 / (WAVES - 1) as f32;
        for (index, sample) in table.iter_mut().enumerate() {
            let phase = index as f32 / LENGTH as f32;
            let angle = std::f32::consts::TAU * phase;
            let sine = angle.sin();
            *sample = match bank {
                WavetableSelect::Basic => match wave {
                    0 => sine,
                    1 => 1.0 - 4.0 * (phase - 0.5).abs(),
                    2 => 2.0 * phase - 1.0,
                    3 => {
                        if phase < 0.5 {
                            2.0 * phase
                        } else {
                            -1.0
                        }
                    }
                    _ => {
                        if phase < 0.5 {
                            1.0
                        } else {
                            -1.0
                        }
                    }
                },
                WavetableSelect::Pwm => {
                    if phase < 0.5 - 0.45 * position {
                        1.0
                    } else {
                        -1.0
                    }
                }
                WavetableSelect::Harmonics => {
                    let count = [1, 4, 8, 16, 32][wave];
                    let mut sum = 0.0;
                    for partial in 1..=count {
                        sum += (angle * partial as f32).sin() / partial as f32;
                    }
                    sum
                }
                WavetableSelect::Formant => {
                    let (first, second) =
                        [(4.0, 7.0), (3.0, 10.0), (2.0, 13.0), (3.0, 5.0), (2.0, 4.0)][wave];
                    0.4 * sine + 0.35 * (first * angle).sin() + 0.25 * (second * angle).sin()
                }
                WavetableSelect::Digital => {
                    (angle + (angle * (2.0 + wave as f32)).sin() * (1.0 + position)).sin()
                }
                WavetableSelect::Warm => {
                    (sine + position * (2.0 * angle).sin() * 0.35 + (3.0 * angle).sin() * 0.15)
                        .tanh()
                }
            };
        }
        let peak = table.iter().copied().map(f32::abs).fold(1.0_f32, f32::max);
        for sample in table {
            *sample /= peak;
        }
    }
    true
}
