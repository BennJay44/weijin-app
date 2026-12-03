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

const COLLECTION_URL: &str = "https://www.douyin.com/aweme/v1/web/aweme/listcollection/?aid=6383";
const PAGE_SIZE: usize = 20;
const MAX_PAGES: usize = 200;
const USER_AGENT: &str =
    "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 BiliRecall/0.1";

#[derive(Debug, Error)]
pub enum DouyinGatewayError {
    #[error("无法连接抖音，请检查网络后重试")]
    Transport(#[from] reqwest::Error),
    #[error("抖音登录状态已失效")]
    Unauthorized,
    #[error("抖音请求过于频繁，请稍后重试")]
    RateLimited,
    #[error("抖音服务暂时不可用（HTTP {0}）")]
    Http(u16),
    #[error("抖音返回的数据格式不完整或需要安全验证")]
    InvalidResponse,
}

#[derive(Debug, Clone)]
pub struct DouyinItems {
    pub items: Vec<ImportedContent>,
    pub skipped_count: usize,
}

#[async_trait]
pub trait DouyinGateway: Send + Sync {
    async fn collection_items(
        &self,
        session: &WebSession,
    ) -> Result<DouyinItems, DouyinGatewayError>;
}

pub struct HttpDouyinGateway {
    client: reqwest::Client,
}

impl HttpDouyinGateway {
    pub fn new() -> Result<Self, reqwest::Error> {
        Ok(Self {
            client: reqwest::Client::builder()
                .timeout(Duration::from_secs(20))
                .user_agent(USER_AGENT)
                .build()?,
        })
    }
}

#[derive(Deserialize)]
struct CollectionPageDto {
    aweme_list: Vec<AwemeDto>,
    #[serde(default)]
    cursor: Value,
    has_more: Value,
    status_code: i64,
}

#[derive(Deserialize)]
struct AwemeDto {
    aweme_id: Value,
    #[serde(default)]
    desc: String,
    #[serde(default)]
    create_time: Option<i64>,
    #[serde(default)]
    duration: Option<i64>,
    #[serde(default)]
    author: Option<AuthorDto>,
    #[serde(default)]
    video: Option<VideoDto>,
    #[serde(default)]
    text_extra: Vec<TextExtraDto>,
}

#[derive(Deserialize)]
struct AuthorDto {
    #[serde(default)]
    nickname: String,
}

#[derive(Deserialize)]
struct VideoDto {
    #[serde(default)]
    cover: Option<UrlListDto>,
    #[serde(default)]
    dynamic_cover: Option<UrlListDto>,
}

#[derive(Deserialize)]
struct UrlListDto {
    #[serde(default)]
    url_list: Vec<String>,
}

#[derive(Deserialize)]
struct TextExtraDto {
    #[serde(default)]
    hashtag_name: String,
}

#[async_trait]
impl DouyinGateway for HttpDouyinGateway {
    async fn collection_items(
        &self,
        session: &WebSession,
    ) -> Result<DouyinItems, DouyinGatewayError> {
        let mut cursor = "0".to_owned();
        let mut seen_cursors = std::collections::HashSet::from([cursor.clone()]);
        let mut items = Vec::new();
        let mut skipped_count = 0;
        let observed_at = Utc::now();

        for _ in 0..MAX_PAGES {
            let response = self
                .client
                .post(COLLECTION_URL)
                .header(header::COOKIE, &session.cookie_header)
                .header(header::REFERER, "https://www.douyin.com/")
                .form(&[("count", PAGE_SIZE.to_string()), ("cursor", cursor.clone())])
                .send()
                .await?;
            match response.status() {
                StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
                    return Err(DouyinGatewayError::Unauthorized);
                }
                StatusCode::TOO_MANY_REQUESTS => return Err(DouyinGatewayError::RateLimited),
                status if !status.is_success() => {
                    return Err(DouyinGatewayError::Http(status.as_u16()));
                }
                _ => {}
            }
            let page: CollectionPageDto = response
                .json()
                .await
                .map_err(|_| DouyinGatewayError::InvalidResponse)?;
            if page.status_code != 0 {
                return Err(DouyinGatewayError::InvalidResponse);
            }
            for aweme in page.aweme_list {
                match normalize_aweme(aweme, observed_at) {
                    Some(item) => items.push(item),
                    None => skipped_count += 1,
                }
            }
            if !pagination_has_more(&page.has_more)? {
                return Ok(DouyinItems {
                    items,
                    skipped_count,
                });
            }
            cursor = scalar_id(&page.cursor).ok_or(DouyinGatewayError::InvalidResponse)?;
            if !seen_cursors.insert(cursor.clone()) {
                return Err(DouyinGatewayError::InvalidResponse);
            }
        }
        Err(DouyinGatewayError::InvalidResponse)
    }
}

fn normalize_aweme(aweme: AwemeDto, observed_at: DateTime<Utc>) -> Option<ImportedContent> {
    let external_id = scalar_id(&aweme.aweme_id)?;
    let video = aweme.video?;
    let title = aweme.desc.trim();
    if title.is_empty() {
        return None;
    }
    let cover_url = video.cover.or(video.dynamic_cover).and_then(|cover| {
        cover
            .url_list
            .into_iter()
            .find(|url| url.starts_with("http"))
    });
    let creator = aweme
        .author
        .map(|author| author.nickname)
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| "抖音作者".to_owned());
    let platform_tags = aweme
        .text_extra
        .into_iter()
        .map(|tag| tag.hashtag_name.trim().to_owned())
        .filter(|tag| !tag.is_empty())
        .take(12)
        .collect();
    Some(ImportedContent {
        platform: ContentPlatform::Douyin,
        external_id: external_id.clone(),
        canonical_url: format!("https://www.douyin.com/video/{external_id}"),
        title: title.to_owned(),
        creator,
        cover_url,
        duration_seconds: aweme.duration.unwrap_or_default().max(0) / 1_000,
        description: title.to_owned(),
        platform_tags,
        saved_at: aweme
            .create_time
            .and_then(|value| DateTime::from_timestamp(value, 0))
            .unwrap_or(observed_at),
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

fn pagination_has_more(value: &Value) -> Result<bool, DouyinGatewayError> {
    match (value.as_bool(), value.as_i64(), value.as_str()) {
        (Some(value), _, _) => Ok(value),
        (_, Some(0), _) | (_, _, Some("0")) => Ok(false),
        (_, Some(1), _) | (_, _, Some("1")) => Ok(true),
        _ => Err(DouyinGatewayError::InvalidResponse),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_video_and_uses_official_url() {
        let aweme: AwemeDto = serde_json::from_str(
            r#"{
              "aweme_id":"7001",
              "desc":"一个收藏视频",
              "create_time":1720000000,
              "duration":12345,
              "author":{"nickname":"作者"},
              "video":{"cover":{"url_list":["https://p.example/cover.jpg"]}},
              "text_extra":[{"hashtag_name":"产品"}]
            }"#,
        )
        .expect("夹具应解析");
        let item = normalize_aweme(aweme, Utc::now()).expect("视频应规范化");
        assert_eq!(item.external_id, "7001");
        assert_eq!(item.canonical_url, "https://www.douyin.com/video/7001");
        assert_eq!(item.duration_seconds, 12);
        assert_eq!(item.platform_tags, vec!["产品"]);
    }

    #[test]
    fn skips_non_video_or_empty_title() {
        let no_video: AwemeDto =
            serde_json::from_str(r#"{"aweme_id":"1","desc":"图文"}"#).expect("夹具应解析");
        assert!(normalize_aweme(no_video, Utc::now()).is_none());
        assert!(pagination_has_more(&serde_json::json!(1)).unwrap());
        assert!(!pagination_has_more(&serde_json::json!(0)).unwrap());
        assert!(pagination_has_more(&Value::Null).is_err());
    }
}
