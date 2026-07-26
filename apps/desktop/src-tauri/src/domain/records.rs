use chrono::{DateTime, Utc};
use serde::Serialize;

use super::{AnalysisQuality, CandidatePool, FeedbackAction};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AnalysisStatus {
    Pending,
    Complete,
    Failed,
}

#[derive(Debug, Clone)]
pub struct AnalysisRecord {
    pub id: String,
    pub video_id: String,
    pub provider: String,
    pub model: String,
    pub source_hash: String,
    pub summary: Option<String>,
    pub overview: Option<String>,
    pub key_points: Vec<String>,
    pub worth_watching: Option<String>,
    pub tags: Vec<String>,
    pub quality: AnalysisQuality,
    pub status: AnalysisStatus,
}

#[derive(Debug, Clone)]
pub struct RecommendationExposure {
    pub entry_id: String,
    pub pool: CandidatePool,
    pub reason_code: String,
    pub position: i64,
    pub shown_at: DateTime<Utc>,
    pub opened_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone)]
pub struct FeedbackEvent {
    pub entry_id: String,
    pub action: FeedbackAction,
    pub deferred_until: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncRunStatus {
    Running,
    Succeeded,
    Failed,
}

#[derive(Debug, Clone)]
pub struct SyncRun {
    pub id: String,
    pub status: SyncRunStatus,
    pub imported_count: u64,
    pub error_code: Option<String>,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobStatus {
    Pending,
    Running,
    Succeeded,
    Failed,
}

#[derive(Debug, Clone)]
pub struct JobRecord {
    pub id: String,
    pub kind: String,
    pub status: JobStatus,
    pub attempts: u32,
    pub available_at: DateTime<Utc>,
    pub lease_expires_at: Option<DateTime<Utc>>,
    pub last_error_code: Option<String>,
}
