use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContentPlatform {
    Bilibili,
    Zhihu,
    Douyin,
    Xiaohongshu,
}

impl ContentPlatform {
    pub fn as_db_value(self) -> &'static str {
        match self {
            Self::Bilibili => "bilibili",
            Self::Zhihu => "zhihu",
            Self::Douyin => "douyin",
            Self::Xiaohongshu => "xiaohongshu",
        }
    }

    pub fn from_db_value(value: &str) -> Option<Self> {
        match value {
            "bilibili" => Some(Self::Bilibili),
            "zhihu" => Some(Self::Zhihu),
            "douyin" => Some(Self::Douyin),
            "xiaohongshu" => Some(Self::Xiaohongshu),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceType {
    WatchLater,
    Favourite,
}

impl SourceType {
    pub fn as_db_value(self) -> &'static str {
        match self {
            Self::WatchLater => "watch_later",
            Self::Favourite => "favourite",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ImportedContent {
    pub platform: ContentPlatform,
    pub external_id: String,
    pub canonical_url: String,
    pub title: String,
    pub creator: String,
    pub cover_url: Option<String>,
    pub duration_seconds: i64,
    pub description: String,
    pub platform_tags: Vec<String>,
    pub saved_at: DateTime<Utc>,
    pub progress_seconds: i64,
    pub progress_ratio: f64,
}

#[derive(Debug, Clone)]
pub struct SourceSnapshot {
    /// Only a verified full snapshot can mark missing memberships unobserved.
    pub is_complete: bool,
    pub platform: ContentPlatform,
    pub source_type: SourceType,
    pub remote_source_id: String,
    pub source_name: String,
    pub items: Vec<ImportedContent>,
    pub observed_at: DateTime<Utc>,
}

impl ImportedContent {
    pub fn compatibility_key(&self) -> String {
        match self.platform {
            ContentPlatform::Bilibili => self.external_id.clone(),
            platform => format!("{}:{}", platform.as_db_value(), self.external_id),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ViewingProgress {
    pub bvid: String,
    pub progress_seconds: i64,
    pub progress_ratio: f64,
}
