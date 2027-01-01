//! Direct binaural path and six room reflections, using the admitted voice history.
use super::SpatialPannerSettings;
use crate::controller::BipolarValue;
use crate::dsp::{BufferIndex, FilterState, OnePoleSmooth};
use crate::quantities::{NormalizedValue, SampleRate, Seconds};

/// Local length in meters for room geometry.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Default)]
struct Meters(f32);

impl Meters {
    #[inline]
    const fn new(value: f32) -> Self {
        Self(value)
    }

    #[inline]
    const fn as_f32(self) -> f32 {
        self.0
    }

    #[inline]
    fn max(self, other: Self) -> Self {
        Self(self.0.max(other.0))
    }
}

/// Local speed in meters per second.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Default)]
struct MetersPerSecond(f32);

impl MetersPerSecond {
    #[inline]
    const fn new(value: f32) -> Self {
        Self(value)
    }

    #[inline]
    const fn as_f32(self) -> f32 {
        self.0
    }
}

/// Local fractional sample offset for interpolated binaural / early-reflection taps.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Default)]
struct SampleOffset(f32);

impl SampleOffset {
    #[inline]
    const fn new(value: f32) -> Self {
        Self(value)
    }

    #[inline]
    const fn as_f32(self) -> f32 {
        self.0
    }
}

/// Local 3D position in meters.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct Position3([Meters; 3]);

impl Position3 {
    #[inline]
    fn as_f32(self) -> [f32; 3] {
        [self.0[0].as_f32(), self.0[1].as_f32(), self.0[2].as_f32()]
    }
}

impl From<[f32; 3]> for Position3 {
    #[inline]
    fn from(value: [f32; 3]) -> Self {
        Self([
            Meters::new(value[0]),
            Meters::new(value[1]),
            Meters::new(value[2]),
        ])
    }
}

/// Direct-path ITD delay line length (>= 1.33 ms at 192 kHz, exceeding max ~0.5 ms head ITD).
const DIRECT_LEN: usize = 256;
/// Early-reflection delay line length.
const REFLECTION_LEN: usize = 16384;
pub(crate) const HISTORY: usize = REFLECTION_LEN + DIRECT_LEN;
const ROOM_LENGTH_M: f32 = 12.0;
const ROOM_WIDTH_M: f32 = 9.0;
const ROOM_HEIGHT_M: f32 = 4.0;

/// Room centre (listener position).
const CENTER_X_M: f32 = ROOM_LENGTH_M * 0.5;
const CENTER_Y_M: f32 = ROOM_WIDTH_M * 0.5;
const CENTER_Z_M: f32 = ROOM_HEIGHT_M * 0.5;

/// Half-extent the bipolar `x`/`y`/`z` params map onto (leaves a 0.5 m margin
/// so a full-scale offset never lands the source exactly on a wall).
const X_SPAN_M: f32 = CENTER_X_M - 0.5;
const Y_SPAN_M: f32 = CENTER_Y_M - 0.5;
const Z_SPAN_M: f32 = CENTER_Z_M - 0.5;

/// Speed of sound at ~20 °C.
const SPEED_OF_SOUND: MetersPerSecond = MetersPerSecond::new(343.0);

const MAX_EARLY_TAPS: usize = 6;

/// Maximum delay in seconds for ISM calculations.
const MAX_DELAY_SECONDS: f32 = 1.0;

/// Maximum per-tap jitter in seconds for diffusion.
const MAX_JITTER_SECONDS: f32 = 0.003;

/// Time constant for smoothing per-tap delay + gains (~5 ms), matching the
/// direct-path spatializer so both halves glide at the same rate on movement.
fn smooth_seconds() -> Seconds {
    Seconds::new(0.005).unwrap_or(Seconds::ZERO)
}

/// Deterministic jitter pattern per tap (scaled by diffusion).
const JITTER_PATTERN: [f32; MAX_EARLY_TAPS] = [-0.9, 0.7, -0.4, 1.0, -0.6, 0.3];

/// Minimum distance (meters) to prevent infinite gain when source and
/// listener collapse to the same position as a mirror.
const MIN_DISTANCE: Meters = Meters::new(0.1);

/// A single early reflection tap with per-wall delay, stereo gain, and
/// frequency-dependent absorption filters (LP for HF, HP for LF).
///
/// `target_*` are recomputed per block by [`EarlyReflections::update_geometry`];
/// the `*_smooth` one-poles glide the actually-applied values toward them each
/// sample so a moving source does not step at block boundaries.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct EarlyTap {
    /// Target fractional delay in samples for this reflection.
    target_delay: SampleOffset,
    /// Target left-channel gain (distance attenuation, absorption, and pan).
    target_gain_left: f32,
    /// Target right-channel gain.
    target_gain_right: f32,
    /// One-pole lowpass coefficient for high-frequency damping (0..1).
    lp_coeff: NormalizedValue,
    /// One-pole highpass coefficient for low-frequency absorption.
    hp_coeff: NormalizedValue,
    /// Per-sample smoother for the fractional read delay (also yields a natural
    /// Doppler on movement).
    delay_smooth: OnePoleSmooth,
    /// Per-sample smoother for the left-channel gain (kills block zipper).
    gain_left_smooth: OnePoleSmooth,
    /// Per-sample smoother for the right-channel gain.
    gain_right_smooth: OnePoleSmooth,
    /// Filter state for the one-pole lowpass.
    lp_state: FilterState,
    /// Filter state for the one-pole highpass.
    hp_state: FilterState,
}

impl EarlyTap {
    /// A silent tap: unit read delay, zero gain, smoothers pre-seeded to match.
    fn silent() -> Self {
        let mut delay_smooth = OnePoleSmooth::new(smooth_seconds(), SampleRate::DVD_QUALITY);
        delay_smooth.set(1.0);
        Self {
            target_delay: SampleOffset::new(1.0),
            target_gain_left: 0.0,
            target_gain_right: 0.0,
            lp_coeff: NormalizedValue::saturating(0.3),
            hp_coeff: NormalizedValue::saturating(0.997),
            delay_smooth,
            // OnePoleSmooth defaults to state 0.0, matching the zero gains.
            gain_left_smooth: OnePoleSmooth::new(smooth_seconds(), SampleRate::DVD_QUALITY),
            gain_right_smooth: OnePoleSmooth::new(smooth_seconds(), SampleRate::DVD_QUALITY),
            lp_state: FilterState::ZERO,
            hp_state: FilterState::ZERO,
        }
    }
}

const MAX_SHADOW: f32 = 0.6;

/// Build a gain smoother initialised at unity (centred, no attenuation).
fn unity_gain_smoother() -> OnePoleSmooth {
    let mut s = OnePoleSmooth::new(smooth_seconds(), SampleRate::DVD_QUALITY);
    s.set(1.0);
    s
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpatialPannerState {
    taps: [EarlyTap; 6],
    /// What the targets were derived from.
    derived: Option<(SpatialPannerSettings, SampleRate, [f32; 4])>,
    reflection_write: BufferIndex,
    direct_write: BufferIndex,
    er_level_smooth: OnePoleSmooth,
    direct_level_smooth: OnePoleSmooth,
    /// Target ITD in samples (per ear), approached by the smoothers below.
    target_itd_left: SampleOffset,
    target_itd_right: SampleOffset,
    /// Target ILD gains (per ear), approached by the smoothers below.
    target_gain_left: f32,
    target_gain_right: f32,
    /// Target head-shadow LP coefficients (per ear).
    target_shadow_left: f32,
    target_shadow_right: f32,
    /// Per-sample smoothers that approach the targets.
    itd_left_smooth: OnePoleSmooth,
    itd_right_smooth: OnePoleSmooth,
    gain_left_smooth: OnePoleSmooth,
    gain_right_smooth: OnePoleSmooth,
    shadow_left_smooth: OnePoleSmooth,
    shadow_right_smooth: OnePoleSmooth,
    /// One-pole filter state for the left-ear head shadow.
    shadow_state_left: FilterState,
    /// One-pole filter state for the right-ear head shadow.
    shadow_state_right: FilterState,
}

impl Default for SpatialPannerState {
    fn default() -> Self {
        let mut er_level_smooth = OnePoleSmooth::default();
        er_level_smooth.set(0.4);
        Self {
            taps: [EarlyTap::silent(); 6],
            derived: None,
            reflection_write: BufferIndex::ZERO,
            direct_write: BufferIndex::ZERO,
            er_level_smooth,
            direct_level_smooth: unity_gain_smoother(),
            target_itd_left: SampleOffset::new(0.0),
            target_itd_right: SampleOffset::new(0.0),
            itd_left_smooth: OnePoleSmooth::new(smooth_seconds(), SampleRate::DVD_QUALITY),
            itd_right_smooth: OnePoleSmooth::new(smooth_seconds(), SampleRate::DVD_QUALITY),
            target_gain_left: 1.0,
            target_gain_right: 1.0,
            target_shadow_left: 0.0,
            target_shadow_right: 0.0,
            gain_left_smooth: unity_gain_smoother(),
            gain_right_smooth: unity_gain_smoother(),
            shadow_left_smooth: OnePoleSmooth::new(smooth_seconds(), SampleRate::DVD_QUALITY),
            shadow_right_smooth: OnePoleSmooth::new(smooth_seconds(), SampleRate::DVD_QUALITY),
            shadow_state_left: FilterState::ZERO,
            shadow_state_right: FilterState::ZERO,
        }
    }
}
impl SpatialPannerState {
    pub(crate) fn update(
        &mut self,
        settings: SpatialPannerSettings,
        sample_rate: SampleRate,
        cv: [f32; 4],
    ) {
        let wanted = Some((settings, sample_rate, cv));
        if self.derived == wanted {
            return;
        }
        let snap = self.derived.is_none();
        self.derived = wanted;
        if snap {
            self.er_level_smooth.set_time(smooth_seconds(), sample_rate);
            self.direct_level_smooth
                .set_time(smooth_seconds(), sample_rate);
            self.itd_left_smooth.set_time(smooth_seconds(), sample_rate);
            self.itd_right_smooth
                .set_time(smooth_seconds(), sample_rate);
            self.gain_left_smooth
                .set_time(smooth_seconds(), sample_rate);
            self.gain_right_smooth
                .set_time(smooth_seconds(), sample_rate);
            self.shadow_left_smooth
                .set_time(smooth_seconds(), sample_rate);
            self.shadow_right_smooth
                .set_time(smooth_seconds(), sample_rate);
            for tap in &mut self.taps {
                tap.delay_smooth.set_time(smooth_seconds(), sample_rate);
                tap.gain_left_smooth.set_time(smooth_seconds(), sample_rate);
                tap.gain_right_smooth
                    .set_time(smooth_seconds(), sample_rate);
            }
        }
        let distance = (settings.distance.as_f32() + cv[3]).clamp(0.0, 1.0);
        let ex = (settings.x.as_f32() + cv[0]).clamp(-1.0, 1.0) * distance;
        let ey = (settings.y.as_f32() + cv[1]).clamp(-1.0, 1.0) * distance;
        let ez = (settings.z.as_f32() + cv[2]).clamp(-1.0, 1.0) * distance;
        let sx = CENTER_X_M + ex * X_SPAN_M;
        let sy = CENTER_Y_M + ey * Y_SPAN_M;
        let sz = CENTER_Z_M + ez * Z_SPAN_M;
        let source_pos = Position3::from([sx, sy, sz]);
        let listener_pos = Position3::from([CENTER_X_M, CENTER_Y_M, CENTER_Z_M]);

        let absorption_low = settings.absorption;
        let absorption_mid = settings.absorption;
        let absorption_high = settings.absorption;
        let air_absorption = settings.air_absorption;
        let diffusion = settings.diffusion;
        let speed_of_sound = SPEED_OF_SOUND;
        let [sx, sy, sz] = source_pos.as_f32();
        let [lx, ly, lz] = listener_pos.as_f32();

        // Mirror source positions for each of the six walls.
        // Room spans (0,0,0) to (length, width, height).
        let room_length_f = ROOM_LENGTH_M;
        let room_width_f = ROOM_WIDTH_M;
        let room_height_f = ROOM_HEIGHT_M;
        let mirrors: [[f32; 3]; MAX_EARLY_TAPS] = [
            [2.0 * room_length_f - sx, sy, sz], // +x wall
            [-sx, sy, sz],                      // -x wall
            [sx, 2.0 * room_width_f - sy, sz],  // +y wall
            [sx, -sy, sz],                      // -y wall
            [sx, sy, 2.0 * room_height_f - sz], // +z wall
            [sx, sy, -sz],                      // -z wall
        ];

        // Mid-weighted average for overall reflection energy.
        let weighted_avg = absorption_low.as_f32() * 0.2
            + absorption_mid.as_f32() * 0.5
            + absorption_high.as_f32() * 0.3;

        let max_delay = SampleOffset::new(MAX_DELAY_SECONDS * sample_rate.as_f32());
        let reflection_coeff = NormalizedValue::saturating(1.0 - weighted_avg.clamp(0.0, 0.99));
        let jitter_max = SampleOffset::new(MAX_JITTER_SECONDS * sample_rate.as_f32());

        // Hertz-dependent damping: sqrt() mapping for perceptual spread,
        // scaled relative to 48 kHz so wall/air absorption cutoffs stay constant across sample rates.
        let sr_scale = 48_000.0 / sample_rate.as_f32().max(1.0);
        let abs_high_eff = absorption_high.as_f32().sqrt();
        let abs_low_eff = absorption_low.as_f32().sqrt();
        let lp_damping_48k = (0.15 + abs_high_eff * 0.75).clamp(0.0, 0.999);
        let hp_damping = NormalizedValue::saturating(
            (0.997 - abs_low_eff * 0.40)
                .clamp(0.0, 0.999)
                .powf(sr_scale),
        );

        for i in 0..MAX_EARLY_TAPS {
            let [mx, my, mz] = mirrors[i];
            let dx = lx - mx;
            let dy = ly - my;
            let dz = lz - mz;
            let distance = Meters::new((dx * dx + dy * dy + dz * dz).sqrt()).max(MIN_DISTANCE);

            let jitter = JITTER_PATTERN[i] * diffusion.as_f32() * jitter_max.as_f32();
            let delay =
                (distance.as_f32() / speed_of_sound.as_f32()) * sample_rate.as_f32() + jitter;
            let delay_clamped = delay.max(1.0).min(max_delay.as_f32());

            let total_gain = ((1.0 / distance.as_f32()) * reflection_coeff.as_f32()).min(2.0);

            // Pan based on X-axis offset between mirror source and listener.
            let mut pan = if room_length_f > 0.0 {
                BipolarValue::saturating((mx - lx) / room_length_f)
            } else {
                BipolarValue::CENTER
            };
            // Diffusion reduces directional cues.
            pan = BipolarValue::saturating(pan.as_f32() * (1.0 - diffusion.as_f32() * 0.6));

            // Boost LP damping proportional to air_absorption and tap distance.
            let air_lp_boost = air_absorption.as_f32() * (distance.as_f32() / 20.0).min(1.0) * 0.3;
            let tap_lp = NormalizedValue::saturating(
                (lp_damping_48k + air_lp_boost)
                    .clamp(0.0, 0.999)
                    .powf(sr_scale),
            );

            let tap = &mut self.taps[i];
            tap.target_delay = SampleOffset::new(delay_clamped);
            tap.target_gain_left = (1.0 - pan.as_f32()) * 0.5 * total_gain;
            tap.target_gain_right = (1.0 + pan.as_f32()) * 0.5 * total_gain;
            tap.lp_coeff = tap_lp;
            tap.hp_coeff = hp_damping;
            // Filter states are preserved across updates for smooth transitions.
            // First update after a reset: snap so note-on lands at the right
            // geometry; afterwards the per-sample smoothers glide.
            if snap {
                tap.delay_smooth.set(tap.target_delay.as_f32());
                tap.gain_left_smooth.set(tap.target_gain_left);
                tap.gain_right_smooth.set(tap.target_gain_right);
            }
        }
        let dx = sx - lx;
        let dy = sy - ly;

        // Azimuth angle: 0 = directly ahead (positive y), positive = right.
        let angle = dx.atan2(dy);

        // --- ITD --- path-length difference around the head.
        let itd_seconds = 0.17 / speed_of_sound.as_f32() * angle.sin();
        // Positive angle (source right): left ear is farther, gets more delay.
        self.target_itd_left = SampleOffset::new(itd_seconds.max(0.0) * sample_rate.as_f32());
        self.target_itd_right = SampleOffset::new((-itd_seconds).max(0.0) * sample_rate.as_f32());

        // Lateral component: -1 (hard left) .. +1 (hard right), and 0 both
        // straight ahead AND straight behind. Driving the ILD pan and the head
        // shadow from it keeps them continuous through the median plane.
        let lateral = angle.sin();

        // --- ILD --- equal-power panning from the lateral component.
        self.target_gain_left = (1.0 - lateral * 0.5).sqrt();
        self.target_gain_right = (1.0 + lateral * 0.5).sqrt();

        // --- Head shadow --- HF attenuation on the far ear, scaled by the
        // lateral component so it vanishes at the median plane. The previous
        // `0.3 + 0.5·|angle|/π` amount was nonzero there (0.3 ahead, 0.8 behind),
        // so the shadowed ear swapped a strong filter *discontinuously* each time
        // the source crossed front/back centre — an audible boundary. Scaling by
        // `|lateral|` sends both ears to 0 at the crossing, so the swap is smooth.
        let shadow_amount = (MAX_SHADOW * lateral.abs()).powf(sr_scale);
        if lateral >= 0.0 {
            // Source to the right: the left (far) ear is shadowed.
            self.target_shadow_left = shadow_amount;
            self.target_shadow_right = 0.0;
        } else {
            self.target_shadow_left = 0.0;
            self.target_shadow_right = shadow_amount;
        }
        // Snap every level, pan, and head-shadow smoother on cold start / RESET so initial
        // audio lands at the authored geometry without leaking ER/direct levels or gliding
        // from default values.
        if snap {
            self.er_level_smooth.set(settings.er_level.as_f32());
            self.direct_level_smooth.set(settings.direct_level.as_f32());
            self.itd_left_smooth.set(self.target_itd_left.as_f32());
            self.itd_right_smooth.set(self.target_itd_right.as_f32());
            self.gain_left_smooth.set(self.target_gain_left);
            self.gain_right_smooth.set(self.target_gain_right);
            self.shadow_left_smooth.set(self.target_shadow_left);
            self.shadow_right_smooth.set(self.target_shadow_right);
        }
    }

    pub(crate) fn process(
        &mut self,
        input: f32,
        memory: &mut [f32],
        settings: SpatialPannerSettings,
    ) -> (f32, f32) {
        let (direct, reflections) = memory.split_at_mut(DIRECT_LEN);
        direct[self.direct_write.as_usize()] = input;
        self.direct_write = self.direct_write.advance(DIRECT_LEN);
        reflections[self.reflection_write.as_usize()] = input;
        self.reflection_write = self.reflection_write.advance(reflections.len());
        let gain_left = self.gain_left_smooth.process(self.target_gain_left);
        let gain_right = self.gain_right_smooth.process(self.target_gain_right);
        let shadow_left = self.shadow_left_smooth.process(self.target_shadow_left);
        let shadow_right = self.shadow_right_smooth.process(self.target_shadow_right);

        let itd_left = self.itd_left_smooth.process(self.target_itd_left.as_f32());
        let itd_right = (self.itd_right_smooth).process(self.target_itd_right.as_f32());

        let max_itd = (DIRECT_LEN - 1) as f32;
        let left_raw = self
            .direct_write
            .read_interpolated_newest(direct, itd_left.min(max_itd));
        let right_raw = self
            .direct_write
            .read_interpolated_newest(direct, itd_right.min(max_itd));
        let left_filtered = self.shadow_state_left.one_pole(left_raw, shadow_left);
        let right_filtered = self.shadow_state_right.one_pole(right_raw, shadow_right);

        let mut left = 0.0_f32;
        let mut right = 0.0_f32;

        for tap in &mut self.taps {
            let delay = tap.delay_smooth.process(tap.target_delay.as_f32());
            let gain_left = tap.gain_left_smooth.process(tap.target_gain_left);
            let gain_right = tap.gain_right_smooth.process(tap.target_gain_right);

            let raw = self
                .reflection_write
                .read_interpolated(reflections, delay.clamp(0.0, 16383.0));
            // LP removes highs (material HF absorption); HP removes lows (LF absorption).
            let lp_out = tap.lp_state.one_pole(raw, tap.lp_coeff.as_f32());
            let filtered = tap.hp_state.one_pole_hp(lp_out, tap.hp_coeff.as_f32());
            left += gain_left * filtered;
            right += gain_right * filtered;
        }

        let er = self.er_level_smooth.process(settings.er_level.as_f32());
        let direct = self
            .direct_level_smooth
            .process(settings.direct_level.as_f32());
        (
            direct * (gain_left * left_filtered) + er * left,
            direct * (gain_right * right_filtered) + er * right,
        )
    }
}
