# References

## DSP & Audio Programming

- [Awesome Audio DSP](https://github.com/BillyDM/awesome-audio-dsp) — Curated list of audio DSP and plugin development
  resources, including tutorials, libraries, and tools for learning and building audio software.
- [Music-DSP Source Code Archive](https://www.musicdsp.org/en/latest/index.html) — Community-driven collection of DSP
  algorithms and code snippets for music applications. Covers filters, effects, synthesis, and analysis. The
  [`bdejong/musicdsp`](https://github.com/bdejong/musicdsp) GitHub mirror holds the entries listed below.

## SID (MOS 6581/8580) emulation

References used for the SID oscillator. Fidelity was measured against **reSID**; the combined-waveform and
DAC-nonlinearity models follow **reSIDfp**'s parametric resistor-network approach — but the coefficients are
independently derived from circuit analysis, with **no emulator tables copied** (license isolation).

- [reSID](https://github.com/daglem/reSID) — Dag Lem's cycle-accurate MOS 6581/8580 emulator. The fidelity reference the
  module was A/B-measured against (24-bit accumulator, LFSR noise, combined-waveform bus behaviour, jitter-free
  clock-domain conversion).
- [reSIDfp / libsidplayfp](https://github.com/libsidplayfp/libsidplayfp) — Floating-point reSID successor. Source of the
  parametric R-2R DAC-nonlinearity and combined-waveform ("option C") modelling approach reproduced here from first
  principles.
- [VICE — the Versatile Commodore Emulator](https://vice-emu.sourceforge.io/) — Reference C64 emulator suite that
  bundles
  reSID; the baseline for chip behaviour and the golden A/B measurement path.

## Filters & EQ

- [Audio EQ Cookbook (RBJ)](https://www.w3.org/TR/audio-eq-cookbook/) — Robert Bristow-Johnson's biquad coefficient
  formulas. Source of the peaking EQ coefficients. The low and high shelves are first-order bilinear shelves instead.

## Voice & formant synthesis

- **FOF / CHANT — Xavier Rodet, IRCAM (1984).** *Fonction d'Onde Formantique* (formant-wave-function) granular
  synthesis:
  each formant is a short enveloped grain re-triggered once per F0. The model behind the FOF module.
- **Kelly–Lochbaum vocal-tract waveguide — Kelly & Lochbaum (1962).** 1-D scattering-junction waveguide where reflection
  coefficients follow the cross-sectional area profile. Backs the vocal tract module.
  Reference
  lineage also draws on [Pink Trombone (Neil Thapen)](https://dood.al/pinktrombone/) and Voc (Paul Batchelor).
- [PADsynth — Paul Nasca (ZynAddSubFX)](https://zynaddsubfx.sourceforge.io/doc/PADsynth/PADsynth.htm) — Wavetable
  synthesis by inverse-FFT of a per-harmonic bandwidth-spread spectrum. Behind the PADsynth module (also
  mirrored as Music-DSP entry `Synthesis/213`). Each harmonic is about 2.4 times wider here than in Nasca's formula
  for the same bandwidth, and is not divided by its width, so wide upper harmonics are louder.

## Tuning & microtonality

- [Scala scale file format (Huygens-Fokker / Manuel Op de Coul)](https://www.huygens-fokker.org/scala/scl_format.html) —
  The `.scl` scale and `.kbm` keyboard-mapping formats. A project can keep the text of both as the origin of a tuning.
  Nothing here reads the text: no importer is built.

## Classic named techniques (cited by name)

Well-known methods reproduced from their standard descriptions:

- **Karplus–Strong** plucked-string physical modelling.
- **Moog** transistor-ladder filter (4-pole, 24 dB/oct).
- **Voss–McCartney** pink-noise generator.
- **Bode frequency shifter** — Hilbert-transform all-pass pair + single-sideband modulation.
- **Feedback Delay Network (FDN)** with a Hadamard mixing matrix, in the Shimmer reverb. The Reverb module is two
  cross-coupled delay lines.
- **Weierstrass function** fractal additive synthesis.

## Algorithm implementations from the Music-DSP archive

The modules were first written from these entries of the
[Music-DSP archive](https://github.com/bdejong/musicdsp/blob/master/source/) (path relative to `…/source/`), in the
earlier Pertylizer application. These still follow their entry:

| Technique | Archive entry |
|---|---|
| MinBLEP band-limited step | `Synthesis/112-waveform-generator-using-minbleps` |
| DSF (super-set of BLIT) | `Synthesis/140-dsf-super-set-of-blit` |
| Rössler & Lorenz oscillators, scaled to the size of the attractor | `Synthesis/184-rossler-and-lorenz-oscillators` |
| PADsynth method | `Synthesis/213-padsynth-synthesys-method` |
| "Weird synthesis" | `Synthesis/11-weird-synthesis` |
| Karlsen fast ladder | `Filters/240-karlsen-fast-ladder` |
| 4th-order Linkwitz–Riley | `Filters/266-4th-order-linkwitz-riley-filters` |
| Simple tilt equalizer, with a linear tilt law | `Filters/267-simple-tilt-equalizer` |
| Stereo-field rotation matrix | `Effects/255-stereo-field-rotation-via-transformation-matrix` |
| Early-echo image-mirror technique | `Effects/74-early-echo-s-with-image-mirror-technique` |
| LPC (autocorrelation / Levinson–Durbin) | `Analysis/137-lpc-analysis-autocorrelation-levinson-durbin-recursion` |
| Goertzel tone detection | `Analysis/107-tone-detection-with-goertzel` |
| Rational tanh approximation | `Other/238-rational-tanh-approximation` |

These have the same purpose as their entry, but another method:

| Module | Archive entry | What the code does |
|---|---|---|
| Smooth random LFO | `Synthesis/269-smooth-random-lfo-generator` | Interpolates between one random value per cycle with a cosine. The entry is a sine whose rate and level are random. |
| Drift generator | `Synthesis/183-drift-generator` | Slews towards a new random target every cycle. The entry walks at random through a sine table. |
| AM formantic synthesis | `Synthesis/224-am-formantic-synthesis` | Carriers sit at the frequencies of the formants, times the carrier ratio. The entry uses harmonics of the note. |
| Formant filter | `Filters/110-formant-filter` | Three band-pass filters in parallel. The entry is one tenth-order all-pole filter. |
| Variable-hardness clipping | `Effects/104-variable-hardness-clipping-function` | `atan(k x) / atan(k)`, from the comments of the entry. |
| Univibe | `Effects/277-univox-univibe-emulator` | Four all-pass stages and one LFO. The entry models the lamp, the photocells and the circuit. |
| Dynamic convolution | `Effects/207-dynamic-convolution` | Blends three responses by the level of a block. The entry picks a response for each sample. |
| Beat detector | `Analysis/200-beat-detector-class` | An envelope with a threshold and a hold. The low-pass filter at 150 Hz is left out, so it hears every frequency. |
| Noise shaping | `Other/99-noise-shaping-class` | First-order shaping of the error of rounding to 24 bits, with no added noise. |
