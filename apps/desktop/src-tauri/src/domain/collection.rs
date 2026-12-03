use serde::{Deserialize, Serialize};

use super::{AnalysisQuality, ConsumptionState, ContentPlatform, SourceType};

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryFolderKey {
    pub platform: ContentPlatform,
    pub source_type: SourceType,
    pub remote_source_id: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryFolderView {
    pub key: LibraryFolderKey,
    pub name: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LibraryStatusFilter {
    Pending,
    Deferred,
    Mastered,
    Outdated,
    NotInterested,
    Unavailable,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryCursor {
    pub saved_at: String,
    pub item_id: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryQuery {
    #[serde(default)]
    pub query: String,
    pub platform: Option<ContentPlatform>,
    pub folder: Option<LibraryFolderKey>,
    pub status: Option<LibraryStatusFilter>,
    pub saved_within_days: Option<u32>,
    pub cursor: Option<LibraryCursor>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryPageView {
    pub items: Vec<LibraryItemView>,
    pub next_cursor: Option<LibraryCursor>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryItemView {
    pub id: String,
    pub platform: ContentPlatform,
    pub title: String,
    pub creator: String,
    pub content_url: String,
    pub cover_url: Option<String>,
    pub duration_seconds: i64,
    pub progress_ratio: f64,
    pub summary: Option<String>,
    pub tags: Vec<String>,
    pub analysis_quality: AnalysisQuality,
    pub saved_at: String,
    pub state: ConsumptionState,
    pub deferred_until: Option<String>,
    pub unavailable: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemOpenOrigin<'a> {
    Feed(&'a str),
    Library,
}
