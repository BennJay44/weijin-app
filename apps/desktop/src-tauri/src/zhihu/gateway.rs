use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use reqwest::{StatusCode, header};
use serde::Deserialize;
use serde_json::Value;
use thiserror::Error;

use crate::{
    domain::{ContentPlatform, ImportedContent},
    web_session::WebSession,
};

const API_BASE: &str = "https://www.zhihu.com/api/v4";
const PAGE_SIZE: usize = 20;
const MAX_PAGES: usize = 200;
const USER_AGENT: &str =
    "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 BiliRecall/0.1";

#[derive(Debug, Error)]
pub enum ZhihuGatewayError {
    #[error("无法连接知乎，请检查网络后重试")]
    Transport(#[from] reqwest::Error),
    #[error("知乎登录状态已失效")]
    Unauthorized,
    #[error("知乎请求过于频繁，请稍后重试")]
    RateLimited,
    #[error("知乎服务暂时不可用（HTTP {0}）")]
    Http(u16),
    #[error("知乎返回的数据格式不完整")]
    InvalidResponse,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZhihuCollection {
    pub id: String,
    pub title: String,
}

#[derive(Debug, Clone)]
pub struct ZhihuCollectionItems {
    pub items: Vec<ImportedContent>,
    pub skipped_count: usize,
}

#[async_trait]
pub trait ZhihuGateway: Send + Sync {
    async fn collections(
        &self,
        session: &WebSession,
    ) -> Result<Vec<ZhihuCollection>, ZhihuGatewayError>;
    async fn collection_items(
        &self,
        session: &WebSession,
        collection_id: &str,
    ) -> Result<ZhihuCollectionItems, ZhihuGatewayError>;
}

pub struct HttpZhihuGateway {
    client: reqwest::Client,
}

impl HttpZhihuGateway {
    pub fn new() -> Result<Self, reqwest::Error> {
        Ok(Self {
            client: reqwest::Client::builder()
                .timeout(Duration::from_secs(20))
                .user_agent(USER_AGENT)
                .build()?,
        })
    }

    async fn get_json<T: for<'de> Deserialize<'de>>(
        &self,
        session: &WebSession,
        url: &str,
    ) -> Result<T, ZhihuGatewayError> {
        let response = self
            .client
            .get(url)
            .header(header::COOKIE, &session.cookie_header)
            .header(header::REFERER, "https://www.zhihu.com/")
            .send()
            .await?;
        match response.status() {
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
                Err(ZhihuGatewayError::Unauthorized)
            }
            StatusCode::TOO_MANY_REQUESTS => Err(ZhihuGatewayError::RateLimited),
            status if !status.is_success() => Err(ZhihuGatewayError::Http(status.as_u16())),
            _ => response
                .json()
                .await
                .map_err(|_| ZhihuGatewayError::InvalidResponse),
        }
    }
}

#[derive(Deserialize)]
struct PageDto<T> {
    data: Vec<T>,
    paging: PagingDto,
}

#[derive(Deserialize)]
struct PagingDto {
    is_end: bool,
}

#[derive(Deserialize)]
struct CollectionDto {
    id: Value,
    title: String,
}

#[derive(Deserialize)]
struct CollectionItemDto {
    content: Value,
    #[serde(default)]
    created_time: Option<i64>,
}

#[async_trait]
impl ZhihuGateway for HttpZhihuGateway {
    async fn collections(
        &self,
        session: &WebSession,
    ) -> Result<Vec<ZhihuCollection>, ZhihuGatewayError> {
        let mut result = Vec::new();
        for page in 0..MAX_PAGES {
            let offset = page * PAGE_SIZE;
            let url =
                format!("{API_BASE}/people/self/collections?limit={PAGE_SIZE}&offset={offset}");
            let response: PageDto<CollectionDto> = self.get_json(session, &url).await?;
            result.extend(response.data.into_iter().filter_map(|item| {
                let id = scalar_id(&item.id)?;
                (!item.title.trim().is_empty()).then_some(ZhihuCollection {
                    id,
                    title: item.title,
                })
            }));
            if response.paging.is_end {
                return Ok(result);
            }
        }
        Err(ZhihuGatewayError::InvalidResponse)
    }

    async fn collection_items(
        &self,
        session: &WebSession,
        collection_id: &str,
    ) -> Result<ZhihuCollectionItems, ZhihuGatewayError> {
        let mut items = Vec::new();
        let mut skipped_count = 0;
        let observed_at = Utc::now();
        for page in 0..MAX_PAGES {
            let offset = page * PAGE_SIZE;
            let url = format!(
                "{API_BASE}/collections/{collection_id}/items?limit={PAGE_SIZE}&offset={offset}"
            );
            let response: PageDto<CollectionItemDto> = self.get_json(session, &url).await?;
            for item in response.data {
                match normalize_collection_item(item, observed_at) {
                    Some(content) => items.push(content),
                    None => skipped_count += 1,
                }
            }
            if response.paging.is_end {
                return Ok(ZhihuCollectionItems {
                    items,
                    skipped_count,
                });
            }
        }
        Err(ZhihuGatewayError::InvalidResponse)
    }
}

fn normalize_collection_item(
    item: CollectionItemDto,
    observed_at: DateTime<Utc>,
) -> Option<ImportedContent> {
    let content_type = item.content.get("type")?.as_str()?;
    let id = scalar_id(item.content.get("id")?)?;
    let (external_id, canonical_url, title) = match content_type {
        "answer" => {
            let question = item.content.get("question")?;
            let question_id = scalar_id(question.get("id")?)?;
            let title = question.get("title")?.as_str()?.trim().to_owned();
            (
                format!("answer:{id}"),
                format!("https://www.zhihu.com/question/{question_id}/answer/{id}"),
                title,
            )
        }
        "article" => {
            let title = item.content.get("title")?.as_str()?.trim().to_owned();
            (
                format!("article:{id}"),
                format!("https://zhuanlan.zhihu.com/p/{id}"),
                title,
            )
        }
        _ => return None,
    };
    if title.is_empty() {
        return None;
    }

    let creator = item
        .content
        .pointer("/author/name")
        .and_then(Value::as_str)
        .unwrap_or("知乎用户")
        .to_owned();
    let cover_url = item
        .content
        .get("image_url")
        .or_else(|| item.content.get("thumbnail"))
        .and_then(Value::as_str)
        .filter(|value| value.starts_with("http"))
        .map(ToOwned::to_owned);
    let description = item
        .content
        .get("excerpt")
        .or_else(|| item.content.get("excerpt_new"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_owned();
    let timestamp = item
        .created_time
        .or_else(|| item.content.get("created_time").and_then(Value::as_i64));

    Some(ImportedContent {
        platform: ContentPlatform::Zhihu,
        external_id,
        canonical_url,
        title,
        creator,
        cover_url,
        duration_seconds: 0,
        description,
        platform_tags: vec!["知乎收藏".to_owned()],
        saved_at: timestamp_or(timestamp, observed_at),
        progress_seconds: 0,
        progress_ratio: 0.0,
    })
}

fn scalar_id(value: &Value) -> Option<String> {
    match value {
        Value::String(value) if !value.trim().is_empty() => Some(value.clone()),
        Value::Number(value) => Some(value.to_string()),
        _ => None,
    }
}

fn timestamp_or(value: Option<i64>, fallback: DateTime<Utc>) -> DateTime<Utc> {
    value
        .and_then(|value| DateTime::from_timestamp(value, 0))
        .unwrap_or(fallback)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_answer_to_public_canonical_url() {
        let item: CollectionItemDto = serde_json::from_str(
            r#"{
              "created_time": 1720000000,
              "content": {
                "type": "answer",
                "id": 200,
                "excerpt": "回答摘要",
                "author": {"name": "回答者"},
                "question": {"id": 100, "title": "一个问题"}
              }
            }"#,
        )
        .expect("夹具应解析");
        let content = normalize_collection_item(item, Utc::now()).expect("回答应规范化");
        assert_eq!(content.external_id, "answer:200");
        assert_eq!(
            content.canonical_url,
            "https://www.zhihu.com/question/100/answer/200"
        );
        assert_eq!(content.title, "一个问题");
    }

    #[test]
    fn normalizes_article_and_skips_unsupported_types() {
        let article: CollectionItemDto = serde_json::from_str(
            r#"{"content":{"type":"article","id":"300","title":"一篇文章","author":{"name":"作者"}}}"#,
        )
        .expect("文章夹具应解析");
        let content = normalize_collection_item(article, Utc::now()).expect("文章应规范化");
        assert_eq!(content.external_id, "article:300");
        assert_eq!(content.canonical_url, "https://zhuanlan.zhihu.com/p/300");

        let pin: CollectionItemDto =
            serde_json::from_str(r#"{"content":{"type":"pin","id":"400"}}"#)
                .expect("想法夹具应解析");
        assert!(normalize_collection_item(pin, Utc::now()).is_none());
    }
}
