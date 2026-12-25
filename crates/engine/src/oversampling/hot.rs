//! Rate-dependent kernel indexing and polyphase audio conversion.
use super::InstrumentRate;

impl InstrumentRate {
    pub const fn factor(self) -> usize {
        match self {
            Self::Base => 1,
            Self::Double => 2,
            Self::Quadruple => 4,
        }
    }

    pub(crate) const fn multiplier(self) -> u16 {
        match self {
            Self::Base => 1,
            Self::Double => 2,
            Self::Quadruple => 4,
        }
    }
    pub(crate) const fn quantum(self) -> usize {
        self.factor() * crate::time::QUANTUM_FRAMES as usize
    }
    pub(crate) fn ramp(self, ramps: &[f32], index: usize) -> &[f32] {
        let q = self.quantum();
        let start = index.saturating_mul(q);
        ramps.get(start..start.saturating_add(q)).unwrap_or(&[])
    }
}

// Kaiser-windowed ideal halfbands (beta 11). The center is 0.5. Even
// offsets from the center are zero. Positive odd-offset taps are mirrored
// and normalized to a sum of 0.25 before rounding each coefficient to f32.
const INNER: [f32; 24] = [
    f32::from_bits(0x3ea2_9691),
    f32::from_bits(0xbdd4_b3af),
    f32::from_bits(0x3d75_b20a),
    f32::from_bits(0xbd25_b3b2),
    f32::from_bits(0x3cee_a51c),
    f32::from_bits(0xbcb1_3091),
    f32::from_bits(0x3c85_4915),
    f32::from_bits(0xbc49_0e50),
    f32::from_bits(0x3c17_0184),
    f32::from_bits(0xbbe0_bcf6),
    f32::from_bits(0x3ba5_043a),
    f32::from_bits(0xbb6e_3fde),
    f32::from_bits(0x3b28_8190),
    f32::from_bits(0xbae8_af29),
    f32::from_bits(0x3a9c_338d),
    f32::from_bits(0xba4a_f2da),
    f32::from_bits(0x39fd_b236),
    f32::from_bits(0xb997_686b),
    f32::from_bits(0x392a_c66f),
    f32::from_bits(0xb8b3_4042),
    f32::from_bits(0x382a_d74d),
    f32::from_bits(0xb78d_5cd2),
    f32::from_bits(0x36b7_4d53),
    f32::from_bits(0xb579_6eee),
];
const OUTER: [f32; 7] = [
    f32::from_bits(0x3e9d_fd01),
    f32::from_bits(0xbda3_c270),
    f32::from_bits(0x3ce9_2558),
    f32::from_bits(0xbc10_1b07),
    f32::from_bits(0x3b00_44ff),
    f32::from_bits(0xb976_e6e5),
    f32::from_bits(0x3661_72ed),
];

impl InstrumentRate {
    pub(crate) const fn history(self) -> usize {
        match self {
            Self::Base => 0,
            Self::Double => 95,
            Self::Quadruple => 122,
        }
    }
}

fn past<const N: usize>(ring: &[f32; N], next: usize, delay: usize) -> f32 {
    ring[(next + N - 1 - delay) % N]
}

/// Apply a symmetric halfband after appending two samples. The retained phase is the second.
fn pair<const N: usize>(
    ring: &mut [f32; N],
    next: &mut usize,
    a: f32,
    b: f32,
    taps: &[f32],
) -> f32 {
    for value in [a, b] {
        ring[*next] = value;
        *next = (*next + 1) % N;
    }
    let mid = N / 2;
    let mut out = 0.5 * past(ring, *next, mid);
    for (index, coefficient) in taps.iter().enumerate() {
        let distance = 2 * index + 1;
        out +=
            coefficient * (past(ring, *next, mid - distance) + past(ring, *next, mid + distance));
    }
    out
}

/// The channel's sample history belongs to the renderer. Only the two write positions
/// live on the node. Stereo channels start and finish a block at identical positions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DecimatorPosition {
    inner: usize,
    outer: usize,
}

impl DecimatorPosition {
    fn double(&mut self, inner: &mut [f32; 95], input: [f32; 2]) -> f32 {
        pair(inner, &mut self.inner, input[0], input[1], &INNER)
    }

    fn quadruple(&mut self, inner: &mut [f32; 95], outer: &mut [f32; 27], input: [f32; 4]) -> f32 {
        let a = pair(outer, &mut self.outer, input[0], input[1], &OUTER);
        let b = pair(outer, &mut self.outer, input[2], input[3], &OUTER);
        self.double(inner, [a, b])
    }
}

/// Downsample interleaved audio into the compiler's separate base-rate output region.
pub(crate) fn render(
    rate: InstrumentRate,
    position: &mut DecimatorPosition,
    history: &mut [f32],
    channels: usize,
    input: &[f32],
    output: &mut [f32],
) {
    let count = rate.history();
    if channels == 0 || count == 0 {
        return;
    }
    let initial = *position;
    for (channel, ring) in history.chunks_exact_mut(count).take(channels).enumerate() {
        let mut current = initial;
        let (inner, outer) = ring.split_at_mut(95);
        let Ok(inner) = <&mut [f32; 95]>::try_from(inner) else {
            return;
        };
        for (frame, out) in input
            .chunks_exact(rate.factor() * channels)
            .zip(output.chunks_exact_mut(channels))
        {
            out[channel] = match rate {
                InstrumentRate::Base => return,
                InstrumentRate::Double => {
                    current.double(inner, [frame[channel], frame[channels + channel]])
                }
                InstrumentRate::Quadruple => {
                    let Ok(outer) = (&mut *outer).try_into() else {
                        return;
                    };
                    current.quadruple(
                        inner,
                        outer,
                        [
                            frame[channel],
                            frame[channels + channel],
                            frame[2 * channels + channel],
                            frame[3 * channels + channel],
                        ],
                    )
                }
            };
        }
        *position = current;
    }
}
