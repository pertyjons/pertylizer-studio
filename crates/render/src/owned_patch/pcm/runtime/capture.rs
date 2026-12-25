//! Actual finite software PCM sources under the managed serial owner.
use super::*;
use perty_engine::{
    host::{ConnectionGeneration, OutputFormat, audio_input::InputFrame, session::PlaybackState},
    quantities::RecordCount,
    recording::pcm::{
        PcmCaptureRequest, PcmCaptureStatus, PcmCaptureStorageQuote, PcmProjectionInput,
        PcmProjectionStorageInput, PreparedPcmCapture,
    },
    tempo::{MusicalTick, projection::ProjectionInterval},
    time::FrameCount,
};
use perty_project::{
    assets::{
        CanonicalAsset, CanonicalAssetLease, CanonicalPcmStorageQuote, PcmShape,
        SourceChannelCount, SourceFrameCount, SourceSampleRate,
    },
    authoring::{
        compilation::{CompilationSequence, ConfirmationView},
        revision::ProjectRevision,
    },
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub(crate) struct NativeTakeId(u64);
#[derive(Clone, Copy)]
#[must_use]
pub(super) struct NativeTakeSequence(u64);
impl NativeTakeSequence {
    pub(super) const ZERO: Self = Self(0);
    fn next(self) -> std::result::Result<NativeTakeId, BackendError> {
        self.0
            .checked_add(1)
            .map(NativeTakeId)
            .ok_or(BackendError::State("native take identity exhausted"))
    }
}
pub(crate) struct NativePcmInput {
    pub(super) samples: Vec<f32>,
    pub(super) rate: SourceSampleRate,
    pub(super) layout: perty_engine::quantities::ChannelLayout,
    /// Explicit source selection trim, relative to the actual compiled interval.
    pub(super) trim_start: FrameCount,
    pub(super) trim_end: FrameCount,
}
pub(crate) enum NativeArmInput {
    Pcm(NativePcmInput),
    /// A denial-only request while the real note-source path is still pending.
    NotesUnavailable,
}
pub(crate) enum NativeCaptureInput {
    Stop,
}

pub(crate) struct NativePcmArm {
    input: NativePcmInput,
    request: PcmCaptureRequest,
    interval: ProjectionInterval,
    selection: SourceInterval,
    binding: family::NativeBinding,
    session: RuntimeSessionId,
    sequence: CompilationSequence,
    revision: ProjectRevision,
    clock: SampleTime,
    charge: RecordingBytes,
}
impl NativePcmArm {
    pub(super) const fn charge(&self) -> RecordingBytes {
        self.charge
    }
}
pub(super) struct NativePcmSlot {
    id: NativeTakeId,
    raw: Option<PreparedPcmCapture>,
    source: ProjectSnapshot,
    confirmation: ConfirmationView,
    binding: family::NativeBinding,
    generation: ConnectionGeneration,
    request: PcmCaptureRequest,
    rate: SourceSampleRate,
    selection: SourceInterval,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NativePcmQuality {
    status: PcmCaptureStatus,
    pub(super) generation: ConnectionGeneration,
    pub(super) frames: FrameCount,
    descriptors: NativeDescriptorCount,
    tentative: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
struct NativeDescriptorCount(usize);
pub(crate) struct NativeSourceReservation<'a> {
    _backend: &'a mut NativeBackend,
}

pub(crate) struct NativePcmEvidence {
    source: ProjectSnapshot,
    confirmation: ConfirmationView,
    pcm: CanonicalAssetLease,
    selection: SourceInterval,
    mapping: RecordedPcmMapping,
    format: PcmShape,
    retained: RecordingBytes,
}
impl RecordedPcmEvidence for NativePcmEvidence {
    fn source_snapshot(&self) -> &ProjectSnapshot {
        &self.source
    }
    fn confirmation(&self) -> &ConfirmationView {
        &self.confirmation
    }
    fn pcm(&self) -> &CanonicalAssetLease {
        &self.pcm
    }
    fn source_selection(&self) -> SourceInterval {
        self.selection
    }
    fn mapping(&self) -> &RecordedPcmMapping {
        &self.mapping
    }
    fn format(&self) -> PcmShape {
        self.format
    }
    fn retained_bytes(&self) -> std::result::Result<RecordingBytes, RecordingError> {
        Ok(self.retained)
    }
}
fn overflow() -> BackendError {
    BackendError::State("native source storage arithmetic overflow")
}
fn pcm_error(error: perty_engine::recording::pcm::PcmCaptureError) -> BackendError {
    use perty_engine::recording::{CaptureError, pcm::PcmCaptureError as E};
    let message = match error {
        E::Storage(CaptureError::ByteBudget { .. }) => {
            "native PCM exceeds the shared Core custody byte limit"
        }
        E::Storage(CaptureError::ResultsFull) => {
            "native PCM shared Core result entitlements are full"
        }
        E::Storage(CaptureError::MissingConfiguration) => {
            "native PCM capture settings are incomplete"
        }
        E::Storage(CaptureError::LayoutOverflow) => "native PCM storage layout is unrepresentable",
        E::Storage(CaptureError::Allocation) => "native PCM storage allocation failed",
        E::Storage(_) => "native PCM Core capture reservation contract refused",
        E::SourceShape => "native PCM source values or geometry are invalid",
        E::Rate => "native PCM source rate differs from the actual native session",
        E::Range => "native PCM source or capture interval is unrepresentable",
        E::FrameBudget => "native PCM source or selected frames exceed the Core frame limit",
        E::DescriptorBudget => "native PCM descriptors cannot cover the selected source quanta",
        E::IdentityExhausted => "native PCM source identity exhausted",
        E::Foreign => "native PCM belongs to another actual session family",
        E::Binding => "native PCM plan or epoch differs from the installed native pair",
        E::Retained => "native PCM attachment is already retained",
        E::MissedStart => "native PCM source start is behind the actual render clock",
        E::Closed => "native PCM actual session is closed or changing plans",
        E::ConfigurationChanged => "native PCM custody settings changed with retained takes",
        E::Custody => "native PCM shared custody accounting is unavailable",
        E::MissingProjection => "native PCM has no retained original musical map",
        E::ProjectionRate => "native PCM original map and source rates differ",
        E::Projection(_) => "native PCM original map cannot project the selected interval",
        E::Incomplete => "native PCM source is not complete",
        E::Chain => "native PCM retained descriptor chain is invalid",
    };
    BackendError::State(message)
}
fn snapshot_bytes(source: &ProjectSnapshot) -> std::result::Result<u64, BackendError> {
    source
        .retained_storage_bytes()
        .map(|n| n.as_u64())
        .map_err(|_| overflow())
}
fn sum(values: &[u64]) -> std::result::Result<u64, BackendError> {
    values
        .iter()
        .try_fold(0u64, |n, value| n.checked_add(*value).ok_or_else(overflow))
}
fn evidence_quote(
    source: &ProjectSnapshot,
    shape: PcmShape,
    construction: bool,
) -> std::result::Result<RecordingBytes, BackendError> {
    let pcm = CanonicalPcmStorageQuote::for_shape(shape).map_err(|_| overflow())?;
    Ok(RecordingBytes::new(sum(&[
        u64::try_from(size_of::<NativePcmEvidence>()).map_err(|_| overflow())?,
        snapshot_bytes(source)?,
        ConfirmationView::backing_bytes()?.as_u64(),
        if construction {
            pcm.construction_bytes()
        } else {
            pcm.retained_bytes()
        }
        .as_u64(),
    ])?))
}
impl NativeBackend {
    pub(super) fn prepare_pcm_arm(
        &self,
        context: &RecordingIntent<NativePcmEvidence>,
        current: &ApplicationRead,
        input: NativeArmInput,
    ) -> std::result::Result<NativePcmArm, BackendError> {
        let view = self.source_confirmation(current)?;
        let (RecordingIntent::Audio(context), NativeArmInput::Pcm(input)) = (context, input) else {
            return Err(BackendError::State(
                "native note source integration is incomplete",
            ));
        };
        if self.sources.iter().all(Option::is_some) {
            return Err(BackendError::State("native source registry is full"));
        }
        let family = self
            .session
            .as_ref()
            .ok_or(BackendError::State("native source has no actual family"))?;
        let core = family
            .core
            .as_ref()
            .ok_or(BackendError::State("native source has no actual pair"))?;
        if core.audio.pcm_capture().is_some() {
            return Err(BackendError::State(
                "actual native PCM attachment is still retained",
            ));
        }
        let program = family
            .program
            .as_ref()
            .and_then(|p| p.outcome().as_ref().ok())
            .ok_or(BackendError::State(
                "native source has no compiled original map",
            ))?;
        let map = program.notes().projection().tempo_map();
        let PlaybackState::Playing(anchor) = core.audio.state() else {
            return Err(BackendError::State(
                "native PCM requires an actual Playing anchor",
            ));
        };
        if program.snapshot().document().data().transport
            != current.snapshot().document().data().transport
        {
            return Err(BackendError::State(
                "editing transport differs from the actual compiled PCM source",
            ));
        }
        let selection = context.source();
        let interval = ProjectionInterval::new(
            MusicalTick::new(selection.start().as_u64()),
            MusicalTick::new(selection.end().as_u64()),
        )
        .map_err(|_| overflow())?;
        let source_at = anchor
            .time_of(map.position_of(interval.start()).map_err(|_| overflow())?)
            .ok_or_else(overflow)?;
        let source_end = anchor
            .time_of(map.position_of(interval.end()).map_err(|_| overflow())?)
            .ok_or_else(overflow)?;
        let start = source_at
            .checked_add(input.trim_start)
            .map_err(|_| overflow())?;
        let end = source_end
            .as_u64()
            .checked_sub(input.trim_end.as_u64())
            .map(SampleTime::new)
            .ok_or_else(overflow)?;
        let rate = perty_engine::quantities::SampleRate::new(input.rate.as_device_rate().as_f32())
            .map_err(|_| overflow())?;
        let channels = input.layout.channels();
        if rate != core.control.plan().sample_rate()
            || input.samples.is_empty()
            || !input.samples.len().is_multiple_of(channels)
            || input.samples.iter().any(|n| !n.is_finite())
            || source_at < core.audio.clock()
            || start >= end
        {
            return Err(BackendError::State(
                "native PCM input format, values or future source interval is invalid",
            ));
        }
        let original_frames =
            FrameCount::new(u64::try_from(input.samples.len() / channels).map_err(|_| overflow())?);
        if source_at
            .checked_add(original_frames)
            .map_err(|_| overflow())?
            < end
        {
            return Err(BackendError::State(
                "native original PCM does not cover the selected source interval",
            ));
        }
        let descriptors = ((end.as_u64() - 1) / u64::from(perty_engine::time::QUANTUM_FRAMES))
            .checked_sub(start.as_u64() / u64::from(perty_engine::time::QUANTUM_FRAMES))
            .and_then(|n| n.checked_add(1))
            .ok_or_else(overflow)?;
        let request = PcmCaptureRequest {
            format: OutputFormat {
                rate,
                layout: input.layout,
            },
            source_first: InputFrame::new(0),
            source_at,
            start,
            end,
            anchor,
            descriptors: RecordCount::limit(u32::try_from(descriptors).map_err(|_| overflow())?)
                .map_err(|_| overflow())?,
        };
        let quote = PcmCaptureStorageQuote::for_frames(
            request,
            original_frames,
            Some(PcmProjectionStorageInput::new(map, interval)),
            self.capture_limits,
        )
        .map_err(pcm_error)?;
        let input_bytes = input
            .samples
            .capacity()
            .checked_mul(size_of::<f32>())
            .and_then(|n| u64::try_from(n).ok())
            .ok_or_else(overflow)?;
        let charge = RecordingBytes::new(sum(&[
            quote.construction_backing_bound().get(),
            input_bytes,
            snapshot_bytes(program.snapshot())?,
            ConfirmationView::backing_bytes()?.as_u64(),
            u64::try_from(size_of::<NativePcmArm>()).map_err(|_| overflow())?,
        ])?);
        let binding = self
            .status
            .confirmed
            .as_ref()
            .ok_or(BackendError::State(
                "native source lost its active confirmation",
            ))?
            .binding;
        let _next = self.last_take.next()?;
        Ok(NativePcmArm {
            input,
            request,
            interval,
            selection,
            binding,
            session: view.session(),
            sequence: view.sequence(),
            revision: view.revision(),
            clock: core.audio.clock(),
            charge,
        })
    }
    pub(super) fn install_pcm_arm(
        &mut self,
        arm: NativePcmArm,
    ) -> std::result::Result<NativeTakeId, BackendError> {
        let confirmed = self.status.confirmed.as_ref().ok_or(BackendError::State(
            "native source lost its active confirmation",
        ))?;
        let view = confirmed.view();
        let family = self
            .session
            .as_ref()
            .ok_or(BackendError::State("native source lost its actual family"))?;
        if !self.status.qualified
            || self.status.ending
            || self.status.ended
            || self.status.fault.is_some()
            || self.status.confirmation_failed
            || self.pending.is_some()
            || self.activation_diagnostics.is_some()
            || !family.source_matches(confirmed)
            || view.session() != arm.session
            || view.sequence() != arm.sequence
            || view.revision() != arm.revision
            || confirmed.binding != arm.binding
            || !view.is_charged_to(&self.storage)
            || family.core.as_ref().is_none_or(|core| {
                core.audio.clock() != arm.clock || core.audio.pcm_capture().is_some()
            })
        {
            return Err(BackendError::State(
                "prepared native source no longer matches original qualified work and pair",
            ));
        }
        let index = self
            .sources
            .iter()
            .position(Option::is_none)
            .ok_or(BackendError::State("native source registry is full"))?;
        let id = self.last_take.next()?;
        // RecordingOwner has reserved the complete prospective row now. The
        // prepare/install pair is one exclusive call; no canonical edit, render
        // or confirmation can intervene. Copy only this original carrier's view.
        let confirmation = view.clone();
        let family = self
            .session
            .as_mut()
            .ok_or(BackendError::State("native source lost its pair"))?;
        let program = family
            .program
            .as_ref()
            .and_then(|p| p.outcome().as_ref().ok())
            .ok_or(BackendError::State(
                "native source lost its original compiler map",
            ))?;
        let source = program.snapshot().clone();
        let map = program.notes().projection().tempo_map().clone();
        let core = family
            .core
            .as_mut()
            .ok_or(BackendError::State("native source lost its pair"))?;
        let raw = core
            .control
            .prepare_projected_pcm_capture(
                arm.request,
                &arm.input.samples,
                PcmProjectionInput::new(map, arm.interval),
                self.capture_limits,
            )
            .map_err(pcm_error)?;
        let generation = raw.source_generation();
        if raw.plan_id() != arm.binding.plan || raw.window().epoch() != arm.binding.epoch {
            return Err(BackendError::State(
                "prepared native PCM has a foreign plan or epoch",
            ));
        }
        if let Err((raw, error)) = core.audio.attach_pcm_capture(raw) {
            drop(raw);
            return Err(pcm_error(error));
        }
        self.sources[index] = Some(NativePcmSlot {
            id,
            raw: None,
            source,
            confirmation,
            binding: arm.binding,
            generation,
            request: arm.request,
            rate: arm.input.rate,
            selection: arm.selection,
        });
        self.last_take = NativeTakeSequence(id.0);
        Ok(id)
    }
    fn slot(&self, take: NativeTakeId) -> std::result::Result<&NativePcmSlot, BackendError> {
        self.sources
            .iter()
            .flatten()
            .find(|slot| slot.id == take)
            .ok_or(BackendError::State("native take is foreign or disposed"))
    }
    fn attached_pcm(&self) -> Option<&PreparedPcmCapture> {
        self.session.as_ref()?.core.as_ref()?.audio.pcm_capture()
    }
    fn raw(&self, take: NativeTakeId) -> std::result::Result<&PreparedPcmCapture, BackendError> {
        let slot = self.slot(take)?;
        let raw = slot
            .raw
            .as_ref()
            .or_else(|| {
                self.attached_pcm()
                    .filter(|raw| raw.source_generation() == slot.generation)
            })
            .ok_or(BackendError::State(
                "registered native source lost its raw owner",
            ))?;
        if raw.source_generation() != slot.generation
            || raw.plan_id() != slot.binding.plan
            || raw.window().epoch() != slot.binding.epoch
            || raw.window().start() != slot.request.start
            || raw.window().end() != slot.request.end
            || raw.format() != slot.request.format
        {
            return Err(BackendError::State(
                "registered native raw source binding changed",
            ));
        }
        Ok(raw)
    }
    pub(super) fn pcm_active(&self) -> bool {
        let active = |raw: &PreparedPcmCapture| {
            matches!(
                raw.status(),
                PcmCaptureStatus::Armed | PcmCaptureStatus::Capturing
            )
        };
        self.attached_pcm().is_some_and(active)
            || self
                .sources
                .iter()
                .flatten()
                .filter_map(|slot| slot.raw.as_ref())
                .any(active)
    }
    pub(super) fn detach_terminal_pcm(&mut self) -> std::result::Result<(), BackendError> {
        let Some(raw) = self.attached_pcm() else {
            return Ok(());
        };
        if matches!(
            raw.status(),
            PcmCaptureStatus::Armed | PcmCaptureStatus::Capturing
        ) {
            return Ok(());
        }
        let generation = raw.source_generation();
        let index = self
            .sources
            .iter()
            .position(|slot| {
                slot.as_ref()
                    .is_some_and(|slot| slot.generation == generation && slot.raw.is_none())
            })
            .ok_or(BackendError::State(
                "terminal native source has no empty registered slot",
            ))?;
        let id = self.sources[index]
            .as_ref()
            .ok_or(BackendError::State("terminal source slot disappeared"))?
            .id;
        self.raw(id)?;
        // Validate destination and identity before moving anything. This move
        // is cold and never releases actual raw data or its custody entitlement.
        let slot =
            self.sources
                .get_mut(index)
                .and_then(Option::as_mut)
                .ok_or(BackendError::State(
                    "terminal source destination disappeared",
                ))?;
        let raw = self
            .session
            .as_mut()
            .and_then(|family| family.core.as_mut())
            .and_then(|core| core.audio.take_pcm_capture())
            .ok_or(BackendError::State("terminal native raw owner disappeared"))?;
        slot.raw = Some(raw);
        Ok(())
    }
    pub(super) fn consume_pcm(
        &mut self,
        take: NativeTakeId,
        NativeCaptureInput::Stop: NativeCaptureInput,
    ) -> std::result::Result<(), BackendError> {
        let raw = self.raw(take)?;
        let generation = raw.source_generation();
        if self.slot(take)?.raw.is_some() {
            return Ok(());
        }
        let index = self
            .sources
            .iter()
            .position(|slot| {
                slot.as_ref().is_some_and(|slot| {
                    slot.id == take && slot.generation == generation && slot.raw.is_none()
                })
            })
            .ok_or(BackendError::State("native stop lost registered source"))?;
        let slot = self
            .sources
            .get_mut(index)
            .and_then(Option::as_mut)
            .ok_or(BackendError::State("native stop destination disappeared"))?;
        let raw = self
            .session
            .as_mut()
            .and_then(|family| family.core.as_mut())
            .and_then(|core| core.audio.take_pcm_capture())
            .ok_or(BackendError::State("native stop lost actual raw owner"))?;
        slot.raw = Some(raw);
        Ok(())
    }
    pub(super) fn observe_pcm(
        &self,
        take: NativeTakeId,
    ) -> std::result::Result<BackendObservation<NativePcmQuality>, BackendError> {
        let raw = self.raw(take)?;
        let frames = FrameCount::new(
            u64::try_from(raw.qualified_samples().len() / raw.format().layout.channels())
                .map_err(|_| overflow())?,
        );
        let status = raw.status();
        let state = match status {
            PcmCaptureStatus::Armed | PcmCaptureStatus::Capturing => CaptureState::ArmedOrActive,
            PcmCaptureStatus::Complete => CaptureState::Complete,
            PcmCaptureStatus::Interrupted(_) => CaptureState::Interrupted,
        };
        Ok(BackendObservation {
            state,
            quality: Some(NativePcmQuality {
                status,
                generation: raw.source_generation(),
                frames,
                descriptors: NativeDescriptorCount(raw.descriptors().count()),
                tentative: raw.tentative().is_some(),
            }),
            sources_quiescent: !matches!(state, CaptureState::ArmedOrActive),
            saturated: false,
        })
    }
    pub(super) fn project_pcm(
        &mut self,
        take: NativeTakeId,
        limits: RecordingLimits,
    ) -> std::result::Result<RecordingProjection<NativePcmEvidence>, BackendError> {
        self.detach_terminal_pcm()?;
        let slot = self.slot(take)?;
        let raw = self.raw(take)?;
        raw.validate_complete().map_err(pcm_error)?;
        if slot.source.revision() != slot.confirmation.revision()
            || !slot.confirmation.is_charged_to(&self.storage)
            || self.status.binding.as_ref().is_none_or(|(owner, session)| {
                owner != slot.confirmation.owner_identity()
                    || *session != slot.confirmation.session()
            })
        {
            return Err(BackendError::State(
                "original native source observation or ledger is foreign",
            ));
        }
        let projection = raw.projection().map_err(pcm_error)?;
        if projection.anchor() != slot.request.anchor {
            return Err(BackendError::State(
                "original native PCM map anchor changed",
            ));
        }
        let shape = PcmShape::new(
            slot.rate,
            SourceChannelCount::try_from(
                u32::try_from(raw.format().layout.channels()).map_err(|_| overflow())?,
            )
            .map_err(|_| overflow())?,
            SourceFrameCount::try_from(raw.window().end().as_u64() - raw.window().start().as_u64())
                .map_err(|_| overflow())?,
        );
        let reduced = RecordingProjection::<NativePcmEvidence>::audio_limits(limits)
            .map_err(|_| overflow())?;
        let construction = evidence_quote(&slot.source, shape, true)?;
        if construction.as_u64() > reduced.projection_bytes.as_u64() {
            return Err(BackendError::State(
                "native PCM projection construction exceeds its row grant",
            ));
        }
        let start = projection.start();
        let end = projection.end();
        let mapping = RecordedPcmMapping::new(
            RecordedNominalFrame::new(start.nominal().as_u64()),
            RecordedNominalFrame::new(end.nominal().as_u64()),
            perty_project::automation::SongTick::new(start.projected().tick().as_u64()),
            perty_project::automation::SongTick::new(end.projected().tick().as_u64()),
            NativeFrameError::new(start.projected().error().as_i64()),
            NativeFrameError::new(end.projected().error().as_i64()),
        )
        .map_err(|_| BackendError::State("native original PCM endpoint mapping is invalid"))?;
        let canonical = CanonicalPcmStorageQuote::for_shape(shape).map_err(|_| overflow())?;
        let pcm = CanonicalAsset::pcm_lease_bounded(
            shape,
            projection.samples(),
            canonical.construction_bytes(),
        )
        .map_err(|_| BackendError::State("canonical PCM conversion refused its admitted quote"))?;
        let evidence = NativePcmEvidence {
            source: slot.source.clone(),
            confirmation: slot.confirmation.clone(),
            pcm,
            selection: slot.selection,
            mapping,
            format: shape,
            retained: evidence_quote(&slot.source, shape, false)?,
        };
        RecordingProjection::audio(OwnedAudioProjection::from_evidence(evidence), limits).map_err(
            |_| BackendError::State("native PCM evidence exceeded its common projection grant"),
        )
    }
    fn check_cut(
        &self,
        take: NativeTakeId,
        expected: BackendObservation<NativePcmQuality>,
    ) -> std::result::Result<(), BackendError> {
        let current = self.observe_pcm(take)?;
        if self.pcm_active()
            || !current.sources_quiescent
            || current.state == CaptureState::ArmedOrActive
            || current.state != expected.state
            || current.quality != expected.quality
            || current.sources_quiescent != expected.sources_quiescent
            || current.saturated != expected.saturated
        {
            return Err(BackendError::State(
                "native source cut does not match quiescent current quality",
            ));
        }
        Ok(())
    }
    pub(super) fn reserve_pcm(
        &mut self,
        take: NativeTakeId,
        expected: BackendObservation<NativePcmQuality>,
    ) -> std::result::Result<NativeSourceReservation<'_>, BackendError> {
        self.check_cut(take, expected)?;
        Ok(NativeSourceReservation { _backend: self })
    }
    pub(super) fn discard_pcm(
        &mut self,
        take: NativeTakeId,
        expected: BackendObservation<NativePcmQuality>,
    ) -> std::result::Result<(), BackendError> {
        self.check_cut(take, expected)?;
        self.detach_terminal_pcm()?;
        let index = self
            .sources
            .iter()
            .position(|slot| {
                slot.as_ref()
                    .is_some_and(|slot| slot.id == take && slot.raw.is_some())
            })
            .ok_or(BackendError::State(
                "native disposal lost its detached source",
            ))?;
        // Raw data and immutable source/read views disappear before the owner
        // refunds the row. The take counter is never reset or reused.
        self.sources[index] = None;
        Ok(())
    }
}
