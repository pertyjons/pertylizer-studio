use super::*;
use perty_core::{Cents, DeviceSampleRate, Gain};
use perty_project::{
    assets::PcmShape,
    authoring::operations::{OneZoneMapDraft, PcmSampleImport, SampleImportMetadata},
};
use std::io::Read;

impl Editor {
    pub(super) fn import_controls(self: &Rc<Self>, ui: &Runtime) -> Vec<Element> {
        let path = ui.signal(String::new());
        vec![
            Label::new("WAV file path").key("path-label"),
            named(
                "WAV file path",
                TextField::new(path.clone()).key("wav-path"),
            ),
            self.button(
                "import-wav",
                "Import WAV",
                "Add the WAV file at this path, with a sample map",
                move |e, _| e.import(wav(std::path::Path::new(&path.get()?))?),
            ),
            self.button(
                "add-tone",
                "Add test tone",
                "Add a one-second 440 Hz tone, with a sample map",
                |e, _| e.import(tone()?),
            ),
        ]
    }
    /// Imports the file and shows the new sample, for commands outside this view.
    pub(in crate::app) fn import_file(
        self: &Rc<Self>,
        ui: &mut Runtime,
        path: &std::path::Path,
    ) -> Result<(), Error> {
        self.import(wav(path)?)?;
        self.refresh(ui)
    }
    pub(super) fn import(&self, op: ProjectOperation) -> Result<(), Error> {
        self.check_draft()?;
        let mut song = self.owner.borrow_mut();
        song.apply(op)?;
        let snap = song.core.snapshot();
        let data = &snap.document().data().sampling;
        self.selection.set(Selection {
            sample: data.samples().last().map(SampleAsset::id),
            map: data.maps().last().map(SampleMap::id),
            zone: None,
            empty_hit: false,
            ..self.selection.get()
        });
        Ok(())
    }
}

pub(super) fn settings(
    defaults: SampleDefaults,
    shape: PcmShape,
) -> Result<SampleZoneSettings, Error> {
    Ok(SampleZoneSettings::new(
        KeyRange::new(MidiNote::new(0)?, MidiNote::new(127)?)?,
        VelocityRange::new(SampleVelocity::MIN, SampleVelocity::MAX)?,
        defaults.root_key().unwrap_or(MidiNote::new(60)?),
        ZoneFineTune::try_from(Cents::new(0.)?)?,
        defaults.crop().unwrap_or(SampleRegion::new(
            SampleFrame::new(0),
            SampleFrame::new(shape.frames().as_u64()),
        )?),
        defaults.loop_region(),
        ZoneGain::try_from(Gain::new(1.)?)?,
    )?)
}

pub(super) fn create(
    pcm: CanonicalAsset,
    name: String,
    origin: SampleOrigin,
    root: MidiNote,
) -> Result<ProjectOperation, Error> {
    let defaults = SampleDefaults::new(Some(root), None, None)?;
    let map = OneZoneMapDraft {
        name: name.clone(),
        selection: ZoneSelection::FirstMatch,
        settings: settings(defaults, pcm.pcm_shape().ok_or("Missing PCM")?)?,
    };
    let metadata = SampleImportMetadata {
        name,
        description: String::new(),
        source: SampleSource::new(origin, None),
        defaults,
    };
    Ok(ProjectOperation::ImportPcmSample(PcmSampleImport::new(
        pcm,
        None,
        metadata,
        Some(map),
    )?))
}

pub(super) fn tone() -> Result<ProjectOperation, Error> {
    let shape = PcmShape::new(
        DeviceSampleRate::DVD_QUALITY.try_into()?,
        1.try_into()?,
        48000.try_into()?,
    );
    let values: Vec<_> = (0..48000_u16)
        .map(|frame| {
            let t = f32::from(frame) / 48000.;
            (std::f32::consts::TAU * 440. * t).sin() * 0.4 * (t * 80.).min(1.) * (1. - t)
        })
        .collect();
    create(
        CanonicalAsset::from_pcm(shape, &values)?,
        "A4 · 440 Hz".into(),
        SampleOrigin::Generated {},
        MidiNote::new(69)?,
    )
}

pub(crate) fn wav(path: &std::path::Path) -> Result<ProjectOperation, Error> {
    const LIMIT: usize = 16 * 1024 * 1024;
    const MAX_PCM_SAMPLES: usize = LIMIT; // 4 * LIMIT bytes of f32
    let name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or("Enter a WAV path")?;
    if !path.is_file() {
        return Err("Select a regular WAV file".into());
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(u64::try_from(LIMIT)? + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > LIMIT {
        return Err("WAV exceeds 16 MiB".into());
    }
    let reader = hound::WavReader::new(std::io::Cursor::new(&bytes))?;
    let spec = reader.spec();
    let sample_rate = DeviceSampleRate::new(spec.sample_rate)?.try_into()?;
    let channels = u32::from(spec.channels).try_into()?;
    let samples = decode_wav_samples(reader, MAX_PCM_SAMPLES)?;
    let channel_count = usize::from(spec.channels);
    if channel_count == 0 || samples.len() % channel_count != 0 {
        return Err("Incomplete WAV frame data".into());
    }
    let frames = u64::try_from(samples.len() / channel_count)?.try_into()?;
    let shape = PcmShape::new(sample_rate, channels, frames);
    let pcm = CanonicalAsset::from_pcm(shape, &samples)?;
    create(
        pcm,
        name.to_owned(),
        SampleOrigin::Imported { path_hint: None },
        MidiNote::new(60)?,
    )
}

fn decode_wav_samples(
    mut reader: hound::WavReader<std::io::Cursor<&Vec<u8>>>,
    max_samples: usize,
) -> Result<Vec<f32>, Error> {
    let spec = reader.spec();
    let mut samples = Vec::new();
    match (spec.sample_format, spec.bits_per_sample) {
        (hound::SampleFormat::Float, 32) => {
            for sample in reader.samples::<f32>() {
                let value = sample?;
                if !value.is_finite() {
                    return Err("WAV contains non-finite float samples".into());
                }
                if samples.len() >= max_samples {
                    return Err("Decoded WAV exceeds PCM budget".into());
                }
                samples.push(value);
            }
        }
        (hound::SampleFormat::Int, bits @ (8 | 16 | 24 | 32)) => {
            let scale = ((1_u64 << (bits - 1)) - 1) as f32;
            for sample in reader.samples::<i32>() {
                let value = (sample? as f32 / scale).clamp(-1.0, 1.0);
                if samples.len() >= max_samples {
                    return Err("Decoded WAV exceeds PCM budget".into());
                }
                samples.push(value);
            }
        }
        (format, bits) => {
            return Err(format!("Unsupported WAV format: {format:?} {bits}-bit").into());
        }
    }
    if samples.is_empty() {
        return Err("WAV contains no samples".into());
    }
    Ok(samples)
}

impl process::Edit {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Crop => "Crop",
            Self::Normalize => "Normalize",
            Self::Trim => "Trim",
            Self::Reverse => "Reverse",
            Self::FadeIn => "Fade in",
            Self::FadeOut => "Fade out",
            Self::Invert => "Invert polarity",
            Self::Mono => "Mono",
            Self::RemoveDc => "Remove DC",
            Self::DeClick => "De-click",
            Self::Left => "Extract left",
            Self::Right => "Extract right",
        }
    }

    pub(super) fn operation(
        self,
        snap: &ProjectSnapshot,
        id: SampleId,
        region: SampleRegion,
    ) -> Result<ProjectOperation, Error> {
        let sample = snap
            .document()
            .data()
            .sampling
            .samples()
            .iter()
            .find(|s| s.id() == id)
            .ok_or("Sample no longer available")?;
        let pcm = self.render(asset(snap, sample)?, region)?;
        create(
            pcm,
            format!("{} · {}", sample.name(), self.label()),
            SampleOrigin::Generated {},
            sample.defaults().root_key().unwrap_or(MidiNote::new(60)?),
        )
    }
}
