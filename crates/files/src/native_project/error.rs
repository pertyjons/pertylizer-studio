//! Failures from the native file service.
use super::*;

#[derive(Debug, thiserror::Error)]
pub enum NativeServiceError {
    #[error(transparent)]
    Recording(#[from] perty_project::authoring::recording::RecordingError),
    #[error("loop arming failed ({arm}) and the recording owner could not close ({close})")]
    LoopArmRollback {
        #[source]
        arm: Box<perty_project::authoring::recording::RecordingError>,
        close: Box<perty_project::authoring::recording::RecordingError>,
    },
    #[error("project edit requires complete admission: {0:?}")]
    IncompleteEdit(Vec<perty_project::authoring::operations::OperationDiagnostic>),
    #[error(transparent)]
    Package(#[from] PackageFileError),
    #[error(transparent)]
    Revision(#[from] perty_project::authoring::revision::RevisionError),
    #[error(transparent)]
    Authority(#[from] FileOpenError<NativeFileError>),
    #[error(transparent)]
    Save(#[from] SaveError<NativeFileError>),
    #[error(transparent)]
    Publication(#[from] Box<SaveFailure<NativeFileError>>),
    #[error(transparent)]
    Edit(#[from] OperationAdmissionError),
    #[error(transparent)]
    Allocation(#[from] TryReserveError),
    #[error(transparent)]
    Path(#[from] InvalidSavePath),
    #[error("initial open requires an empty workspace; an incumbent needs protected replacement")]
    IncumbentPresent,
    #[error("native document is not open in this file service")]
    ClosedDocument,
    #[error("a retained WAV job owns the requested output")]
    JobOutputOwned,
    #[error("native document capacity is exhausted")]
    Capacity,
    #[error("accepted synchronous save has no publication receipt")]
    MissingPublication,
    #[error("Save As and Export Copy require a confirmed destination ending in .ptz.zip")]
    NativeExtensionRequired,
}
