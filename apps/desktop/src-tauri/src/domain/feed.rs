use serde::Serialize;

use super::{ConsumptionState, ContentPlatform, LibraryItem};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CandidatePool {
    OldRediscovery,
    RecentSave,
    Exploration,
}

impl CandidatePool {
    pub fn as_db_value(self) -> &'static str {
        match self {
            Self::OldRediscovery => "old_rediscovery",
            Self::RecentSave => "recent_save",
            Self::Exploration => "exploration",
        }
    }

    pub fn from_db_value(value: &str) -> Option<Self> {
        match value {
            "old_rediscovery" => Some(Self::OldRediscovery),
            "recent_save" => Some(Self::RecentSave),
            "exploration" => Some(Self::Exploration),
            _ => None,
        }
    }

    pub fn rank(self) -> u8 {
        match self {
            Self::OldRediscovery => 0,
            Self::RecentSave => 1,
            Self::Exploration => 2,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InterestDimension {
    Topic,
    Format,
    Creator,
}

impl InterestDimension {
    pub fn as_db_value(self) -> &'static str {
        match self {
            Self::Topic => "topic",
            Self::Format => "format",
            Self::Creator => "creator",
        }
    }

    pub fn from_db_value(value: &str) -> Option<Self> {
        match value {
            "topic" => Some(Self::Topic),
            "format" => Some(Self::Format),
            "creator" => Some(Self::Creator),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct InterestSignal {
    pub dimension: InterestDimension,
    pub value: String,
    pub occurrences: u32,
}

#[derive(Debug, Clone)]
pub struct InterestProfileSeed {
    pub title: String,
    pub tags: Vec<String>,
    pub saved_at: chrono::DateTime<chrono::Utc>,
    pub last_opened_at: Option<chrono::DateTime<chrono::Utc>>,
    pub recent_open_count: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AnalysisQuality {
    Full,
    Limited,
    Pending,
}

impl AnalysisQuality {
    pub fn as_db_value(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Limited => "limited",
            Self::Pending => "pending",
        }
    }

    pub fn from_db_value(value: &str) -> Self {
        match value {
            "full" => Self::Full,
            "limited" => Self::Limited,
            _ => Self::Pending,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AnalysisSourceKind {
    Subtitle,
    BilibiliAiSubtitle,
    BilibiliAiSummary,
    Metadata,
    Fixture,
    Pending,
}

impl AnalysisSourceKind {
    pub fn from_db_value(value: &str) -> Self {
        match value {
            "subtitle" => Self::Subtitle,
            "bilibili_ai_subtitle" => Self::BilibiliAiSubtitle,
            "bilibili_ai_summary" => Self::BilibiliAiSummary,
            "metadata" => Self::Metadata,
            "fixture" => Self::Fixture,
            _ => Self::Pending,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecallItemView {
    pub id: String,
    pub platform: ContentPlatform,
    pub external_id: String,
    pub title: String,
    pub creator: String,
    pub cover_url: Option<String>,
    pub duration_seconds: i64,
    pub progress_ratio: f64,
    pub summary: Option<String>,
    pub tags: Vec<String>,
    pub sources: Vec<String>,
    pub pool: CandidatePool,
    pub reason: String,
    pub opened_in_batch: bool,
    pub analysis_quality: AnalysisQuality,
    pub content_url: String,
}

impl RecallItemView {
    pub fn from_library_item(
        item: LibraryItem,
        pool: CandidatePool,
        reason: String,
        opened_in_batch: bool,
    ) -> Self {
        Self {
            id: item.id,
            platform: item.platform,
            external_id: item.external_id,
            title: item.title,
            creator: item.creator,
            cover_url: item.cover_url,
            duration_seconds: item.duration_seconds,
            progress_ratio: item.progress_ratio,
            summary: item.summary,
            tags: item.tags,
            sources: item.sources,
            pool,
            reason,
            opened_in_batch,
            analysis_quality: item.analysis_quality,
            content_url: item.content_url,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FeedView {
    pub generation_id: String,
    pub algorithm_version: String,
    pub limited_by_cooldown: bool,
    pub local_day: chrono::NaiveDate,
    pub saved_batch: bool,
    pub items: Vec<RecallItemView>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecallDetailView {
    pub item_id: String,
    pub overview: Option<String>,
    pub key_points: Vec<String>,
    pub worth_watching: Option<String>,
    pub analysis_quality: AnalysisQuality,
    pub source_kind: AnalysisSourceKind,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FeedbackView {
    pub event_id: String,
    pub item_id: String,
    pub state: ConsumptionState,
    pub deferred_until: Option<String>,
}
