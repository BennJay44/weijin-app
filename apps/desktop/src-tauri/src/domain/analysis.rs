pub const CURRENT_ANALYSIS_VERSION: &str = "structured-summary-v3";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiProviderSettings {
    pub provider: String,
    pub base_url: String,
    pub model: String,
    pub secret_ref: String,
    pub enabled: bool,
    pub consent_granted: bool,
}

#[derive(Debug, Clone)]
pub struct AnalysisCandidate {
    pub item_id: String,
    pub video_id: String,
    pub platform: super::ContentPlatform,
    pub external_id: String,
    pub title: String,
    pub creator: String,
    pub description: String,
    pub platform_tags: Vec<String>,
    pub current_source_hash: Option<String>,
    pub current_provider: Option<String>,
    pub current_model: Option<String>,
    pub current_quality: Option<super::AnalysisQuality>,
}
