mod analysis;
mod collection;
mod feed;
mod library;
mod records;
mod sync;

pub use analysis::{AiProviderSettings, AnalysisCandidate, CURRENT_ANALYSIS_VERSION};
pub use collection::{
    ItemOpenOrigin, LibraryCursor, LibraryFolderKey, LibraryFolderView, LibraryItemView,
    LibraryPageView, LibraryQuery, LibraryStatusFilter,
};
pub use feed::{
    AnalysisQuality, AnalysisSourceKind, CandidatePool, FeedView, FeedbackView, InterestDimension,
    InterestProfileSeed, InterestSignal, RecallDetailView, RecallItemView,
};
pub use library::{
    ConsumptionState, FeedbackAction, FeedbackMutation, FeedbackOutcome, FeedbackSignal,
    LibraryItem, NegativeFeedbackReason, TransitionError, apply_feedback, effective_topic_tags,
    feedback_signals, infer_content_format, validate_feedback_reason,
};
pub use records::{
    AnalysisRecord, AnalysisStatus, FeedbackEvent, JobRecord, JobStatus, RecommendationExposure,
    SyncRun, SyncRunStatus,
};
pub use sync::{ContentPlatform, ImportedContent, SourceSnapshot, SourceType, ViewingProgress};
