//! Why a render, a preview or playback was refused or stopped.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobStage {
    Preparation,
    Rendering,
    Finalization,
}

#[derive(Debug, thiserror::Error)]
pub enum JobError {
    #[error("resource limit: {0}")]
    Limit(&'static str),
    #[error("a lock is poisoned by an earlier failure")]
    Poisoned,
    #[error("the operation is invalid in the current state")]
    State,
    #[error("cancelled")]
    Cancelled,
    #[error("I/O: {0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Preparation(String),
    /// A grid or one of its modules cannot play. The text is for a person,
    /// so it names the module's card instead of its internal identity.
    #[error("{module}: {reason}")]
    GridModule { module: String, reason: String },
    #[error("{stage:?}: {message}")]
    Execution { stage: JobStage, message: String },
}
