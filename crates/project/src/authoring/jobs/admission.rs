//! Admit canonical and legacy job captures.
use super::*;

impl<L: JobMaterial, O: JobMaterial, R: JobMaterial> JobRegistry<L, O, R> {
    pub fn admit_canonical<P>(
        &mut self,
        service: &ApplicationService<P>,
        expected: ExpectedRevision,
        request: JobRequest<O>,
        task: JobWorker<L, O, R>,
    ) -> Result<JobId, JobError> {
        let snapshot = service.read().snapshot().clone();
        if snapshot.revision().expected() != expected {
            return Err(JobError::Revision);
        }
        let bytes = JobBytes::new(capture_bytes(&snapshot)?);
        self.admit(JobCapture::Canonical(snapshot), bytes, request, task)
    }
    /// Caller has already validated/copied the entire immutable V1 closure.
    pub fn admit_legacy(
        &mut self,
        input: L,
        request: JobRequest<O>,
        task: JobWorker<L, O, R>,
    ) -> Result<JobId, JobError> {
        let bytes = input.retained_bytes()?;
        self.admit(JobCapture::Legacy(input), bytes, request, task)
    }
    fn admit(
        &mut self,
        capture: JobCapture<L>,
        bytes: JobBytes,
        request: JobRequest<O>,
        task: Task<L, O, R>,
    ) -> Result<JobId, JobError> {
        if self.closing {
            return Err(JobError::Closing);
        }
        let queued = self.entries.values().filter(|e| e.task.is_some()).count();
        if self.entries.len() >= self.limits.records.get() || queued >= self.limits.queued.get() {
            return Err(JobError::Limit("records/queue"));
        }
        if request.items > self.limits.items_per_job || request.frames > self.limits.frames_per_job
        {
            return Err(JobError::Limit("aggregate work"));
        }
        if request.outputs.len() > self.limits.artifacts_per_job.get() {
            return Err(JobError::Limit("outputs"));
        }
        let bytes = bytes
            .get()
            .checked_add(request.options.retained_bytes()?.get())
            .ok_or(JobError::Limit("capture bytes"))?;
        let captured = self
            .captured
            .get()
            .checked_add(bytes)
            .filter(|v| *v <= self.limits.captured_bytes.get())
            .ok_or(JobError::Limit("capture bytes"))?;
        let custody_bytes = self
            .limits
            .artifacts_per_job
            .get()
            .checked_mul(
                self.limits
                    .path_bytes
                    .get()
                    .checked_mul(16)
                    .and_then(|v| v.checked_add(2048))
                    .ok_or(JobError::Limit("custody bytes"))?,
            )
            .and_then(|v| v.checked_add(4096))
            .ok_or(JobError::Limit("custody bytes"))?;
        let result_bytes = request
            .result_reservation
            .get()
            .checked_add(custody_bytes)
            .ok_or(JobError::Limit("result bytes"))?;
        let results = self
            .results
            .get()
            .checked_add(result_bytes)
            .filter(|v| *v <= self.limits.result_bytes.get())
            .ok_or(JobError::Limit("result bytes"))?;
        let mut directories = Vec::new();
        let mut outputs = Vec::new();
        for output in request.outputs {
            if output.as_os_str().len() > self.limits.path_bytes.get() {
                return Err(JobError::Limit("path bytes"));
            }
            let parent = output
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(std::path::Path::new("."));
            let parent = std::fs::canonicalize(parent)?;
            let name = output.file_name().ok_or(JobError::State)?;
            let target = parent.join(name);
            if outputs.contains(&target) {
                return Err(JobError::State);
            }
            outputs.push(target);
            if !directories.contains(&parent) {
                directories.push(parent);
            }
        }
        // Selected conservative fallback: all output-producing jobs conflict,
        // including aliases. A platform-specific finer key is not asserted here.
        if !outputs.is_empty()
            && self
                .entries
                .values()
                .any(|e| e.record.lock().map_or(true, |r| !r.outputs.is_empty()))
        {
            return Err(JobError::Limit("global destination lease"));
        }
        let ordinal = self
            .next
            .map_or(Some(JobOrdinal(1)), JobOrdinal::next)
            .ok_or(JobError::Limit("job ordinal"))?;
        let id = JobId {
            registry: self.identity,
            ordinal,
        };
        let input = match &capture {
            JobCapture::Canonical(s) => InputIdentity::Canonical(s.revision()),
            JobCapture::Legacy(_) => InputIdentity::Legacy(LegacyCaptureId(id)),
        };
        let observation = JobObservation {
            id,
            input,
            state: JobState::Queued,
            cancel_requested: false,
            progress: None,
            diagnostics: Vec::new(),
            temporaries: Vec::new(),
            publications: Vec::new(),
            resolutions: Vec::new(),
            token: None,
            joined: false,
            publication_unknown_acknowledged: false,
        };
        let record = Record {
            observation,
            capture: Arc::new(capture),
            options: Arc::new(request.options),
            result: None,
            capture_bytes: JobBytes::new(bytes),
            result_bytes: JobBytes::new(result_bytes),
            payload_limit: request.result_reservation,
            items: request.items,
            frames: request.frames,
            outputs,
            directories,
            artifact_limit: self.limits.artifacts_per_job,
            path_limit: self.limits.path_bytes,
            prepared: false,
            pending_terminal: None,
            resolution: ResolutionOrdinal(0),
        };
        self.entries.insert(
            id,
            Entry {
                record: Arc::new(Mutex::new(record)),
                task: Some(task),
                worker: None,
            },
        );
        self.next = Some(ordinal);
        self.captured = JobBytes::new(captured);
        self.results = JobBytes::new(results);
        Ok(id)
    }
}
fn capture_bytes(snapshot: &ProjectSnapshot) -> Result<usize, JobError> {
    struct Counter(usize);
    impl std::io::Write for Counter {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0 = self
                .0
                .checked_add(b.len())
                .ok_or_else(|| std::io::Error::other("capture byte overflow"))?;
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut counter = Counter(0);
    serde_json::to_writer(&mut counter, snapshot.document())
        .map_err(|e| JobError::Preparation(e.to_string()))?;
    for asset in snapshot.assets().iter() {
        counter.0 = counter
            .0
            .checked_add(asset.bytes().len())
            .ok_or(JobError::Limit("capture bytes"))?;
    }
    Ok(counter.0)
}
