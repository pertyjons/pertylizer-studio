//! An arrangement compiled for playback.
use super::*;

/// The LFOs of Mod Grids in one plan. They run on through an edit.
#[derive(Debug, Default)]
pub(super) struct GridLfos(BTreeMap<DerivedNodeIdentity, CoreNode>);

impl GridLfos {
    fn for_program(program: &NativeProgram) -> Self {
        let lfos = program
            .derived
            .iter()
            .filter(|(identity, _)| matches!(identity.role(), DerivedNodeRole::ModGridLfo { .. }));
        Self(lfos.map(|(identity, node)| (*identity, *node)).collect())
    }

    /// The nodes in both plans of every LFO that `next` still has.
    pub(super) fn shared_with(&self, next: &Self) -> Vec<(CoreNode, CoreNode)> {
        let found = self
            .0
            .iter()
            .map(|(identity, node)| Some((*node, *next.0.get(identity)?)));
        found.flatten().collect()
    }
}

/// Off-audio compiled arrangement candidate that can be built on a background thread
/// and handed to [`ArrangementPlayback::replace_running_compiled`] without stalling
/// paced audio production.
#[must_use]
pub struct PreparedArrangementProgram {
    pub(super) plan: std::sync::Arc<CompiledPlan>,
    pub(super) settings: SettingsBase,
    pub(super) stream: AdmittedExactCompiledStream,
    pub(super) clock: TempoMap,
    pub(super) end_tick: SongTick,
    pub(super) end_frame: FrameCount,
    pub(super) params: LiveParameterTable,
    pub(super) observation: ObservationMap,
    pub(super) lfos: GridLfos,
    /// What the arrangement plays without.
    pub(super) missing: Option<String>,
    pub(super) host: HostProfile,
    pub(super) rate: DeviceSampleRate,
}

impl PreparedArrangementProgram {
    /// Compile `snapshot` off-audio for `rate` without touching any active playback session.
    pub fn compile(
        snapshot: &ProjectSnapshot,
        rate: DeviceSampleRate,
    ) -> Result<Box<Self>, JobError> {
        let end_tick = offline_export::arrangement_end(snapshot)?;
        let (host, request) = offline_export::request(snapshot, rate, end_tick)?;
        let placements = selected_sources(snapshot, &request)?;
        let program = compile(
            snapshot,
            &placements,
            host,
            request.limits,
            MixPolicy::FloatHeadroom,
        )
        .map_err(|fault| grid_refusal::compilation(snapshot, &fault))?;
        let clock = sources::tempo(snapshot, host, request.limits.clock).map_err(preparation)?;
        let end_frame = FrameCount::new(
            clock
                .position_of(MusicalTick::new(end_tick.as_u64()))
                .map_err(preparation)?
                .as_u64(),
        );
        if end_frame.as_u64() == 0 {
            return Err(preparation("arrangement has zero frames"));
        }
        let params = LiveParameterTable::for_program(snapshot, &program, rate);
        let observation = ObservationMap::for_program(snapshot, &program);
        let lfos = GridLfos::for_program(&program);
        let plan = std::sync::Arc::clone(program.shared_plan());
        let settings = SettingsBase {
            snapshot: snapshot.clone(),
            plan: std::sync::Arc::clone(&plan),
            recipe: std::sync::Arc::clone(program.recipe()),
            host,
            limits: std::sync::Arc::new(request.limits),
        };
        let stream = program.notes().stream().clone();
        Ok(Box::new(Self {
            plan,
            settings,
            stream,
            clock,
            end_tick,
            end_frame,
            params,
            observation,
            lfos,
            missing: missing(program.dispositions()),
            host,
            rate,
        }))
    }

    /// Compiled Sound Core render plan backing this arrangement program.
    #[must_use]
    pub fn plan(&self) -> &CompiledPlan {
        &self.plan
    }

    /// Resolved observation tap map for this compiled arrangement.
    pub fn observation(&self) -> &ObservationMap {
        &self.observation
    }
}
