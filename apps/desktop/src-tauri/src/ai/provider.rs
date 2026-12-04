use std::fmt;

use async_trait::async_trait;
use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::credentials::ApiKeySecret;

const ANALYSIS_SYSTEM_PROMPT: &str = "你是一个严谨的中文收藏内容整理助手，可处理视频、回答和文章。第一步判断来源文本是否可能属于平台、标题、创作者和标签所描述的同一条内容：只有在来源明显讨论完全不同的人物、游戏、作品或事件时，source_consistent 才为 false；标题抽象、歌词或口语化不能单独判为冲突。必须严格使用当前平台的称谓：B 站可以称“UP主”或“视频”，知乎回答/文章应称“作者”“答主”“回答”或“文章”，其他平台使用“作者”或“内容”，不得把知乎作者称为 UP主。必须只输出一个 JSON 对象，不要使用 Markdown 代码块。冲突时只输出 {\"source_consistent\":false,\"evidence_quotes\":[],\"short_summary\":\"\",\"overview\":\"\",\"key_points\":[],\"worth_watching\":\"\",\"tags\":[]}。一致时只能依据来源文本，不得补充来源中没有的事实或观点，并输出 {\"source_consistent\":true,\"evidence_quotes\":[\"从来源逐字复制的短句1\",\"从来源逐字复制的短句2\"],\"short_summary\":\"左侧列表的一到两句短摘要\",\"overview\":\"系统性的内容概览\",\"key_points\":[\"关键要点1\",\"关键要点2\",\"关键要点3\"],\"worth_watching\":\"为什么值得看或读，说明适合谁和能获得什么\",\"tags\":[\"标签1\",\"标签2\"]}。evidence_quotes 必须为 2 到 5 个能在来源文本中逐字找到的片段；short_summary 不超过 100 个中文字；overview 具体但不冗长；key_points 必须为 3 到 6 条；worth_watching 不要空泛；标签 2 到 6 个。不要输出其他字段。";

const METADATA_SYSTEM_PROMPT: &str = "你只看到了收藏的标题、简介与标签。用一句中文内容线索说明这条收藏可能涉及什么，明确来自可见元数据。逐字引用至少一个来自来源文本的片段作为证据。仅输出一个 JSON 对象，包含 source_consistent、evidence_quotes、short_summary、tags。不要推断正文、结论、教程步骤或观看价值。";

#[derive(Debug, Clone)]
pub struct AnalysisInput {
    pub platform: String,
    pub title: String,
    pub creator: String,
    pub source_kind: String,
    pub metadata_only: bool,
    pub source_text: String,
    pub platform_tags: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletedAnalysis {
    pub short_summary: String,
    pub overview: String,
    pub key_points: Vec<String>,
    pub worth_watching: String,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnalysisOutput {
    Complete(CompletedAnalysis),
    SourceMismatch,
}

#[derive(Debug, Error)]
pub enum ProviderError {
    #[error("无法连接 AI 服务")]
    Transport(#[from] reqwest::Error),
    #[error("AI API Key 无效或无权限")]
    Unauthorized,
    #[error("AI 服务请求过于频繁")]
    RateLimited,
    #[error("AI 服务暂时不可用")]
    Unavailable,
    #[error("AI 服务拒绝了请求（HTTP {0}）")]
    Rejected(u16),
    #[error("AI 返回的结果无法解析")]
    InvalidResponse,
}

#[async_trait]
pub trait AnalysisProvider: Send + Sync {
    async fn analyze(&self, input: &AnalysisInput) -> Result<AnalysisOutput, ProviderError>;
}

pub struct OpenAiCompatibleProvider {
    client: Client,
    base_url: String,
    model: String,
    api_key: ApiKeySecret,
}

impl fmt::Debug for OpenAiCompatibleProvider {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("OpenAiCompatibleProvider")
            .field("base_url", &self.base_url)
            .field("model", &self.model)
            .field("api_key", &"[REDACTED]")
            .finish()
    }
}

impl OpenAiCompatibleProvider {
    pub fn new(
        base_url: String,
        model: String,
        api_key: ApiKeySecret,
    ) -> Result<Self, ProviderError> {
        let client = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_secs(60))
            .build()?;
        Ok(Self {
            client,
            base_url: base_url.trim_end_matches('/').to_owned(),
            model,
            api_key,
        })
    }
}

#[derive(Serialize)]
struct ChatRequest<'a> {
    model: &'a str,
    messages: [ChatMessage; 2],
    response_format: ResponseFormat,
    thinking: ThinkingMode,
    temperature: f32,
    max_tokens: u32,
    stream: bool,
}

#[derive(Serialize)]
struct ChatMessage {
    role: &'static str,
    content: String,
}

#[derive(Serialize)]
struct ResponseFormat {
    r#type: &'static str,
}

#[derive(Serialize)]
struct ThinkingMode {
    r#type: &'static str,
}

#[derive(Deserialize)]
struct ChatResponse {
    choices: Vec<ChatChoice>,
}

#[derive(Deserialize)]
struct ChatChoice {
    message: ChatResponseMessage,
}

#[derive(Deserialize)]
struct ChatResponseMessage {
    content: Option<String>,
}

#[derive(Deserialize)]
struct StructuredAnalysis {
    source_consistent: bool,
    #[serde(default)]
    evidence_quotes: Vec<String>,
    #[serde(default)]
    short_summary: String,
    #[serde(default)]
    overview: String,
    #[serde(default)]
    key_points: Vec<String>,
    #[serde(default)]
    worth_watching: String,
    #[serde(default)]
    tags: Vec<String>,
}

#[async_trait]
impl AnalysisProvider for OpenAiCompatibleProvider {
    async fn analyze(&self, input: &AnalysisInput) -> Result<AnalysisOutput, ProviderError> {
        let source_text = input
            .source_text
            .trim()
            .chars()
            .take(30_000)
            .collect::<String>();
        let tags = input
            .platform_tags
            .iter()
            .take(20)
            .map(String::as_str)
            .collect::<Vec<_>>();
        let user = format!(
            "平台：{}\n标题：{}\n创作者：{}\n来源类型：{}\n来源文本：{}\n平台标签：{}",
            input.platform,
            input.title,
            input.creator,
            input.source_kind,
            if source_text.is_empty() {
                "（无）"
            } else {
                &source_text
            },
            if tags.is_empty() {
                "（无）".to_owned()
            } else {
                tags.join("、")
            }
        );
        let request = ChatRequest {
            model: &self.model,
            messages: [
                ChatMessage {
                    role: "system",
                    content: if input.metadata_only {
                        METADATA_SYSTEM_PROMPT
                    } else {
                        ANALYSIS_SYSTEM_PROMPT
                    }
                    .to_owned(),
                },
                ChatMessage {
                    role: "user",
                    content: user,
                },
            ],
            response_format: ResponseFormat {
                r#type: "json_object",
            },
            thinking: ThinkingMode { r#type: "disabled" },
            temperature: 0.2,
            max_tokens: 1_800,
            stream: false,
        };

        let response = self
            .client
            .post(format!("{}/chat/completions", self.base_url))
            .bearer_auth(self.api_key.expose())
            .json(&request)
            .send()
            .await?;

        match response.status() {
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
                return Err(ProviderError::Unauthorized);
            }
            StatusCode::TOO_MANY_REQUESTS => return Err(ProviderError::RateLimited),
            status if status.is_server_error() => return Err(ProviderError::Unavailable),
            status if status.is_client_error() || status.is_redirection() => {
                return Err(ProviderError::Rejected(status.as_u16()));
            }
            _ => {}
        }

        let response = response.error_for_status()?.json::<ChatResponse>().await?;
        let content = response
            .choices
            .first()
            .and_then(|choice| choice.message.content.as_deref())
            .filter(|content| !content.trim().is_empty())
            .ok_or(ProviderError::InvalidResponse)?;
        let parsed: StructuredAnalysis =
            serde_json::from_str(content).map_err(|_| ProviderError::InvalidResponse)?;
        normalize_output(parsed, &source_text, &input.platform, input.metadata_only)
    }
}

fn normalize_output(
    value: StructuredAnalysis,
    source_text: &str,
    platform: &str,
    metadata_only: bool,
) -> Result<AnalysisOutput, ProviderError> {
    if !value.source_consistent {
        return Ok(AnalysisOutput::SourceMismatch);
    }

    let normalized_source = normalize_evidence(source_text);
    let mut evidence_quotes = Vec::new();
    for quote in value.evidence_quotes {
        let quote = quote.trim();
        let normalized_quote = normalize_evidence(quote);
        if normalized_quote.chars().count() < if metadata_only { 1 } else { 4 }
            || normalized_quote.chars().count() > 120
            || !normalized_source.contains(&normalized_quote)
            || evidence_quotes
                .iter()
                .any(|existing| existing == &normalized_quote)
        {
            continue;
        }
        evidence_quotes.push(normalized_quote);
    }
    if evidence_quotes.len() < if metadata_only { 1 } else { 2 } {
        return Err(ProviderError::InvalidResponse);
    }

    let short_summary = normalize_platform_terms(value.short_summary.trim(), platform);
    let overview = normalize_platform_terms(value.overview.trim(), platform);
    let worth_watching = normalize_platform_terms(value.worth_watching.trim(), platform);
    if short_summary.is_empty()
        || short_summary.chars().count() > 200
        || (!metadata_only
            && (overview.is_empty()
                || overview.chars().count() > 2_400
                || worth_watching.is_empty()
                || worth_watching.chars().count() > 600))
    {
        return Err(ProviderError::InvalidResponse);
    }

    let key_points = value
        .key_points
        .into_iter()
        .map(|point| normalize_platform_terms(point.trim(), platform))
        .filter(|point| !point.is_empty() && point.chars().count() <= 360)
        .take(6)
        .collect::<Vec<_>>();
    if !metadata_only && key_points.len() < 3 {
        return Err(ProviderError::InvalidResponse);
    }

    let mut tags = Vec::new();
    for tag in value.tags {
        let tag = tag.trim();
        if tag.is_empty() || tag.chars().count() > 24 || tags.iter().any(|value| value == tag) {
            continue;
        }
        tags.push(tag.to_owned());
        if tags.len() == 6 {
            break;
        }
    }
    if !metadata_only && tags.is_empty() {
        return Err(ProviderError::InvalidResponse);
    }
    Ok(AnalysisOutput::Complete(CompletedAnalysis {
        overview: if metadata_only {
            short_summary.clone()
        } else {
            overview
        },
        short_summary,
        key_points: if metadata_only {
            Vec::new()
        } else {
            key_points
        },
        worth_watching: if metadata_only {
            String::new()
        } else {
            worth_watching
        },
        tags,
    }))
}

fn normalize_platform_terms(value: &str, platform: &str) -> String {
    if platform == "bilibili" {
        value.to_owned()
    } else {
        value.replace("UP主", "作者")
    }
}

fn normalize_evidence(value: &str) -> String {
    value
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_is_trimmed_deduplicated_and_bounded() {
        let output = normalize_output(
            StructuredAnalysis {
                source_consistent: true,
                evidence_quotes: vec!["证据片段一".to_owned(), "证据片段二".to_owned()],
                short_summary: "  摘要  ".to_owned(),
                overview: " 系统概览 ".to_owned(),
                key_points: vec![
                    " 要点一 ".to_owned(),
                    "要点二".to_owned(),
                    "要点三".to_owned(),
                ],
                worth_watching: " 帮助快速掌握核心方法 ".to_owned(),
                tags: vec![
                    " AI ".to_owned(),
                    "AI".to_owned(),
                    "工具".to_owned(),
                    "产品".to_owned(),
                    "收藏".to_owned(),
                    "回看".to_owned(),
                    "多余".to_owned(),
                ],
            },
            "这里包含证据片段一，也包含证据片段二。",
            "bilibili",
            false,
        )
        .expect("应归一化");

        let AnalysisOutput::Complete(output) = output else {
            panic!("一致来源应产生完整结果");
        };
        assert_eq!(output.short_summary, "摘要");
        assert_eq!(output.key_points.len(), 3);
        assert_eq!(output.tags.len(), 6);
        assert_eq!(output.tags[0], "AI");
    }

    #[test]
    fn source_mismatch_does_not_require_summary_fields() {
        let output = normalize_output(
            StructuredAnalysis {
                source_consistent: false,
                evidence_quotes: Vec::new(),
                short_summary: String::new(),
                overview: String::new(),
                key_points: Vec::new(),
                worth_watching: String::new(),
                tags: Vec::new(),
            },
            "完全属于另一事件的正文",
            "zhihu",
            false,
        )
        .expect("来源冲突应成为安全结果");
        assert_eq!(output, AnalysisOutput::SourceMismatch);
    }

    #[test]
    fn unsupported_evidence_rejects_hallucinated_output() {
        let result = normalize_output(
            StructuredAnalysis {
                source_consistent: true,
                evidence_quotes: vec!["来源没有的事实一".to_owned(), "来源没有的事实二".to_owned()],
                short_summary: "摘要".to_owned(),
                overview: "概览".to_owned(),
                key_points: vec!["一".to_owned(), "二".to_owned(), "三".to_owned()],
                worth_watching: "值得看".to_owned(),
                tags: vec!["标签".to_owned()],
            },
            "真实来源只讨论王者荣耀角色手书。",
            "bilibili",
            false,
        );
        assert!(matches!(result, Err(ProviderError::InvalidResponse)));
    }

    #[test]
    fn metadata_only_produces_a_lead_and_discards_unsupported_detail() {
        let value: StructuredAnalysis = serde_json::from_str(
            r#"{
            "source_consistent":true,"evidence_quotes":["量化"],
            "short_summary":"标题提到模型量化。","overview":"无依据的概述",
            "key_points":["编造步骤"],"worth_watching":"无依据的建议"
        }"#,
        )
        .unwrap();
        let AnalysisOutput::Complete(output) =
            normalize_output(value, "模型量化", "zhihu", true).unwrap()
        else {
            panic!("应读取线索")
        };
        assert_eq!(output.overview, output.short_summary);
        assert!(output.key_points.is_empty());
        assert!(output.worth_watching.is_empty());
    }

    #[test]
    fn provider_debug_redacts_api_key() {
        let provider = OpenAiCompatibleProvider::new(
            "https://api.example.com".to_owned(),
            "test-model".to_owned(),
            ApiKeySecret::new("test-secret-value".to_owned()),
        )
        .expect("应创建 provider");
        let debug = format!("{provider:?}");
        assert!(!debug.contains("test-secret-value"));
        assert!(debug.contains("[REDACTED]"));
    }

    #[test]
    fn json_object_prompt_keeps_provider_required_json_keyword() {
        assert!(ANALYSIS_SYSTEM_PROMPT.contains("JSON"));
        assert!(ANALYSIS_SYSTEM_PROMPT.contains("不要使用 Markdown 代码块"));
    }

    #[test]
    fn non_bilibili_output_does_not_call_creator_up_owner() {
        assert_eq!(
            normalize_platform_terms("UP主分享了采购经验", "zhihu"),
            "作者分享了采购经验"
        );
        assert_eq!(
            normalize_platform_terms("UP主分享了攻略", "bilibili"),
            "UP主分享了攻略"
        );
    }
}
