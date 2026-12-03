use std::{collections::BTreeMap, time::Duration};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use reqwest::{Response, StatusCode, header::SET_COOKIE};
use serde::Deserialize;
use thiserror::Error;
use tokio::time::sleep;

use crate::domain::{ContentPlatform, ImportedContent, ViewingProgress};

use super::BilibiliCredential;

const USER_AGENT: &str =
    "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 BiliRecall/0.1";
const FAVOURITE_MAX_PAGES: i64 = 100;
const REQUEST_INTERVAL: Duration = Duration::from_millis(350);
const MAX_ATTEMPTS: usize = 3;

#[derive(Debug, Error)]
pub enum GatewayError {
    #[error("无法连接 B 站，请检查网络后重试")]
    Transport(#[from] reqwest::Error),
    #[error("B 站服务暂时不可用（HTTP {0}）")]
    Http(u16),
    #[error("B 站接口返回错误（代码 {0}）")]
    Api(i64),
    #[error("B 站返回的数据格式不完整")]
    InvalidResponse,
    #[error("未在页数上限内完整读取 B 站收藏夹")]
    IncompleteSnapshot,
    #[error("B 站登录状态已失效")]
    Unauthorized,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QrLoginSession {
    pub url: String,
    pub key: String,
}

#[derive(Debug, Clone)]
pub enum QrPollStatus {
    WaitingForScan,
    WaitingForConfirmation,
    Expired,
    Authorized(BilibiliCredential),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthenticatedUser {
    pub user_id: String,
    pub display_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FavouriteFolder {
    pub id: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteVideoDetail {
    pub cid: i64,
    pub up_mid: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubtitleDocument {
    pub text: String,
    pub is_ai: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AiConclusion {
    Ready {
        summary: String,
        outline: Vec<String>,
        subtitle: Option<String>,
    },
    Queued,
    Unavailable,
}

#[async_trait]
pub trait BilibiliGateway: Send + Sync {
    async fn generate_qr_login(&self) -> Result<QrLoginSession, GatewayError>;
    async fn poll_qr_login(&self, key: &str) -> Result<QrPollStatus, GatewayError>;
    async fn authenticated_user(
        &self,
        credential: &BilibiliCredential,
    ) -> Result<AuthenticatedUser, GatewayError>;
    async fn watch_later(
        &self,
        credential: &BilibiliCredential,
    ) -> Result<Vec<ImportedContent>, GatewayError>;
    async fn favourite_folders(
        &self,
        credential: &BilibiliCredential,
        user_id: &str,
    ) -> Result<Vec<FavouriteFolder>, GatewayError>;
    async fn favourite_items(
        &self,
        credential: &BilibiliCredential,
        folder_id: &str,
    ) -> Result<Vec<ImportedContent>, GatewayError>;
    async fn viewing_history(
        &self,
        credential: &BilibiliCredential,
    ) -> Result<Vec<ViewingProgress>, GatewayError>;
    async fn video_detail(
        &self,
        credential: &BilibiliCredential,
        bvid: &str,
    ) -> Result<RemoteVideoDetail, GatewayError>;
    async fn subtitle(
        &self,
        credential: &BilibiliCredential,
        bvid: &str,
        cid: i64,
    ) -> Result<Option<SubtitleDocument>, GatewayError>;
    async fn ai_conclusion(
        &self,
        credential: &BilibiliCredential,
        bvid: &str,
        cid: i64,
        up_mid: i64,
    ) -> Result<AiConclusion, GatewayError>;
}

pub struct HttpBilibiliGateway {
    client: reqwest::Client,
}

impl HttpBilibiliGateway {
    pub fn new() -> Result<Self, GatewayError> {
        let client = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .referer(true)
            .no_proxy()
            .timeout(Duration::from_secs(15))
            .build()?;
        Ok(Self { client })
    }

    async fn get(
        &self,
        url: &str,
        query: &[(&str, String)],
        credential: Option<&BilibiliCredential>,
    ) -> Result<Response, GatewayError> {
        for attempt in 0..MAX_ATTEMPTS {
            let mut request = self
                .client
                .get(url)
                .query(query)
                .header("Referer", "https://www.bilibili.com/");
            if let Some(credential) = credential {
                request = request.header("Cookie", &credential.cookie_header);
            }

            match request.send().await {
                Ok(response) if response.status() == StatusCode::TOO_MANY_REQUESTS => {
                    return Err(GatewayError::Http(429));
                }
                Ok(response)
                    if response.status().is_success() || response.status().is_client_error() =>
                {
                    return Ok(response);
                }
                Ok(response) if attempt + 1 == MAX_ATTEMPTS => {
                    return Err(GatewayError::Http(response.status().as_u16()));
                }
                Err(error) if attempt + 1 == MAX_ATTEMPTS => {
                    return Err(GatewayError::Transport(error));
                }
                Ok(_) | Err(_) => {
                    sleep(Duration::from_millis(500 * (attempt as u64 + 1))).await;
                }
            }
        }
        Err(GatewayError::InvalidResponse)
    }

    async fn checked_json<T: for<'de> Deserialize<'de>>(
        response: Response,
    ) -> Result<T, GatewayError> {
        let status = response.status();
        if !status.is_success() {
            return Err(GatewayError::Http(status.as_u16()));
        }
        let envelope: ApiEnvelope<T> = response.json().await?;
        if envelope.code == -101 {
            return Err(GatewayError::Unauthorized);
        }
        if envelope.code != 0 {
            return Err(GatewayError::Api(envelope.code));
        }
        envelope.data.ok_or(GatewayError::InvalidResponse)
    }

    async fn wbi_mixin_key(&self, credential: &BilibiliCredential) -> Result<String, GatewayError> {
        let response = self
            .get(
                "https://api.bilibili.com/x/web-interface/nav",
                &[],
                Some(credential),
            )
            .await?;
        let data: NavData = Self::checked_json(response).await?;
        let images = data.wbi_img.ok_or(GatewayError::InvalidResponse)?;
        build_mixin_key(&images.img_url, &images.sub_url)
    }
}

#[async_trait]
impl BilibiliGateway for HttpBilibiliGateway {
    async fn generate_qr_login(&self) -> Result<QrLoginSession, GatewayError> {
        let response = self
            .get(
                "https://passport.bilibili.com/x/passport-login/web/qrcode/generate",
                &[],
                None,
            )
            .await?;
        let data: QrGenerateData = Self::checked_json(response).await?;
        if data.url.is_empty() || data.qrcode_key.is_empty() {
            return Err(GatewayError::InvalidResponse);
        }
        Ok(QrLoginSession {
            url: data.url,
            key: data.qrcode_key,
        })
    }

    async fn poll_qr_login(&self, key: &str) -> Result<QrPollStatus, GatewayError> {
        let response = self
            .get(
                "https://passport.bilibili.com/x/passport-login/web/qrcode/poll",
                &[("qrcode_key", key.to_owned())],
                None,
            )
            .await?;
        let cookie_header = extract_session_cookie(response.headers());
        let data: QrPollData = Self::checked_json(response).await?;

        match data.code {
            86101 => Ok(QrPollStatus::WaitingForScan),
            86090 => Ok(QrPollStatus::WaitingForConfirmation),
            86038 => Ok(QrPollStatus::Expired),
            0 => {
                let cookie_header = cookie_header.ok_or(GatewayError::InvalidResponse)?;
                Ok(QrPollStatus::Authorized(BilibiliCredential::new(
                    cookie_header,
                    data.refresh_token.filter(|value| !value.is_empty()),
                )))
            }
            other => Err(GatewayError::Api(i64::from(other))),
        }
    }

    async fn authenticated_user(
        &self,
        credential: &BilibiliCredential,
    ) -> Result<AuthenticatedUser, GatewayError> {
        let response = self
            .get(
                "https://api.bilibili.com/x/web-interface/nav",
                &[],
                Some(credential),
            )
            .await?;
        let data: NavData = Self::checked_json(response).await?;
        if !data.is_login || data.mid == 0 || data.uname.is_empty() {
            return Err(GatewayError::Unauthorized);
        }
        Ok(AuthenticatedUser {
            user_id: data.mid.to_string(),
            display_name: data.uname,
        })
    }

    async fn watch_later(
        &self,
        credential: &BilibiliCredential,
    ) -> Result<Vec<ImportedContent>, GatewayError> {
        let response = self
            .get(
                "https://api.bilibili.com/x/v2/history/toview/web",
                &[("jsonp", "jsonp".to_owned())],
                Some(credential),
            )
            .await?;
        let data: WatchLaterData = Self::checked_json(response).await?;
        if data
            .list
            .iter()
            .any(|item| item.bvid.trim().is_empty() || item.title.trim().is_empty())
        {
            return Err(GatewayError::InvalidResponse);
        }
        Ok(parse_watch_later(data, Utc::now()))
    }

    async fn favourite_folders(
        &self,
        credential: &BilibiliCredential,
        user_id: &str,
    ) -> Result<Vec<FavouriteFolder>, GatewayError> {
        sleep(REQUEST_INTERVAL).await;
        let response = self
            .get(
                "https://api.bilibili.com/x/v3/fav/folder/created/list-all",
                &[("up_mid", user_id.to_owned())],
                Some(credential),
            )
            .await?;
        let data: FavouriteFoldersData = Self::checked_json(response).await?;
        Ok(data
            .list
            .unwrap_or_default()
            .into_iter()
            .filter(|folder| folder.id > 0 && !folder.title.is_empty())
            .map(|folder| FavouriteFolder {
                id: folder.id.to_string(),
                title: folder.title,
            })
            .collect())
    }

    async fn favourite_items(
        &self,
        credential: &BilibiliCredential,
        folder_id: &str,
    ) -> Result<Vec<ImportedContent>, GatewayError> {
        let mut page = 1_i64;
        let mut imported = Vec::new();
        loop {
            sleep(REQUEST_INTERVAL).await;
            let response = self
                .get(
                    "https://api.bilibili.com/x/v3/fav/resource/list",
                    &[
                        ("media_id", folder_id.to_owned()),
                        ("pn", page.to_string()),
                        ("ps", "40".to_owned()),
                        ("platform", "web".to_owned()),
                    ],
                    Some(credential),
                )
                .await?;
            let data: FavouriteItemsData = Self::checked_json(response).await?;
            let has_more = favourite_page_continues(&data, page)?;
            imported.extend(parse_favourite_items(data, Utc::now()));
            if !has_more {
                return Ok(imported);
            }
            page += 1;
        }
    }

    async fn viewing_history(
        &self,
        credential: &BilibiliCredential,
    ) -> Result<Vec<ViewingProgress>, GatewayError> {
        sleep(REQUEST_INTERVAL).await;
        let response = self
            .get(
                "https://api.bilibili.com/x/web-interface/history/cursor",
                &[
                    ("max", "0".to_owned()),
                    ("view_at", "0".to_owned()),
                    ("business", "archive".to_owned()),
                    ("ps", "30".to_owned()),
                ],
                Some(credential),
            )
            .await?;
        let data: HistoryData = Self::checked_json(response).await?;
        Ok(parse_history(data))
    }

    async fn video_detail(
        &self,
        credential: &BilibiliCredential,
        bvid: &str,
    ) -> Result<RemoteVideoDetail, GatewayError> {
        sleep(REQUEST_INTERVAL).await;
        let response = self
            .get(
                "https://api.bilibili.com/x/web-interface/view",
                &[("bvid", bvid.to_owned())],
                Some(credential),
            )
            .await?;
        let data: VideoDetailData = Self::checked_json(response).await?;
        normalize_video_detail(data, bvid)
    }

    async fn subtitle(
        &self,
        credential: &BilibiliCredential,
        bvid: &str,
        cid: i64,
    ) -> Result<Option<SubtitleDocument>, GatewayError> {
        sleep(REQUEST_INTERVAL).await;
        let response = self
            .get(
                "https://api.bilibili.com/x/player/v2",
                &[("bvid", bvid.to_owned()), ("cid", cid.to_string())],
                Some(credential),
            )
            .await?;
        let data: PlayerData = Self::checked_json(response).await?;
        let mut tracks = data.subtitle.unwrap_or_default().subtitles;
        tracks.sort_by_key(|track| (!track.lan.starts_with("zh"), track.ai_type != 0));

        for track in tracks {
            let is_ai = track.ai_type != 0;
            let url = normalize_bilibili_url(&track.subtitle_url)?;
            let response = self.get(&url, &[], Some(credential)).await?;
            let body: SubtitleBody = response.error_for_status()?.json().await?;
            let text = body
                .body
                .into_iter()
                .map(|segment| segment.content.trim().to_owned())
                .filter(|content| !content.is_empty())
                .collect::<Vec<_>>()
                .join("\n");
            if !text.is_empty() {
                return Ok(Some(SubtitleDocument { text, is_ai }));
            }
        }
        Ok(None)
    }

    async fn ai_conclusion(
        &self,
        credential: &BilibiliCredential,
        bvid: &str,
        cid: i64,
        up_mid: i64,
    ) -> Result<AiConclusion, GatewayError> {
        sleep(REQUEST_INTERVAL).await;
        let mixin_key = self.wbi_mixin_key(credential).await?;
        let wts = Utc::now().timestamp();
        let mut signed_values = BTreeMap::from([
            ("bvid", bvid.to_owned()),
            ("cid", cid.to_string()),
            ("wts", wts.to_string()),
        ]);
        if up_mid > 0 {
            signed_values.insert("up_mid", up_mid.to_string());
        }
        let query = signed_values
            .iter()
            .map(|(key, value)| format!("{key}={value}"))
            .collect::<Vec<_>>()
            .join("&");
        let w_rid = md5_hex(format!("{query}{mixin_key}").as_bytes());
        let mut request_query = signed_values.into_iter().collect::<Vec<_>>();
        request_query.push(("w_rid", w_rid));
        let response = self
            .get(
                "https://api.bilibili.com/x/web-interface/view/conclusion/get",
                &request_query,
                Some(credential),
            )
            .await?;
        let data: ConclusionData = Self::checked_json(response).await?;
        normalize_conclusion(data)
    }
}

#[derive(Deserialize)]
struct ApiEnvelope<T> {
    code: i64,
    #[allow(dead_code)]
    message: String,
    data: Option<T>,
}

#[derive(Deserialize)]
struct QrGenerateData {
    url: String,
    qrcode_key: String,
}

#[derive(Deserialize)]
struct QrPollData {
    code: i32,
    #[serde(default)]
    refresh_token: Option<String>,
}

#[derive(Deserialize)]
struct NavData {
    #[serde(rename = "isLogin")]
    is_login: bool,
    mid: i64,
    uname: String,
    #[serde(default)]
    wbi_img: Option<WbiImages>,
}

#[derive(Deserialize)]
struct WbiImages {
    img_url: String,
    sub_url: String,
}

#[derive(Deserialize)]
struct VideoDetailData {
    bvid: String,
    #[serde(default)]
    pages: Vec<VideoPage>,
    #[serde(default)]
    owner: VideoOwner,
}

#[derive(Deserialize)]
struct VideoPage {
    cid: i64,
}

#[derive(Default, Deserialize)]
struct VideoOwner {
    #[serde(default)]
    mid: i64,
}

#[derive(Default, Deserialize)]
struct PlayerData {
    #[serde(default)]
    subtitle: Option<PlayerSubtitle>,
}

#[derive(Default, Deserialize)]
struct PlayerSubtitle {
    #[serde(default)]
    subtitles: Vec<PlayerSubtitleTrack>,
}

#[derive(Deserialize)]
struct PlayerSubtitleTrack {
    #[serde(default)]
    lan: String,
    #[serde(default)]
    subtitle_url: String,
    #[serde(default)]
    ai_type: i64,
}

#[derive(Deserialize)]
struct SubtitleBody {
    #[serde(default)]
    body: Vec<SubtitleSegment>,
}

#[derive(Deserialize)]
struct SubtitleSegment {
    #[serde(default)]
    content: String,
}

#[derive(Deserialize)]
struct ConclusionData {
    code: i64,
    #[serde(default)]
    model_result: Option<ConclusionModel>,
    #[serde(default)]
    stid: Option<String>,
}

#[derive(Deserialize)]
struct ConclusionModel {
    #[serde(default)]
    summary: String,
    #[serde(default)]
    outline: Vec<ConclusionOutline>,
    #[serde(default)]
    subtitle: Vec<ConclusionSubtitleGroup>,
}

#[derive(Deserialize)]
struct ConclusionOutline {
    #[serde(default)]
    title: String,
    #[serde(default)]
    part_outline: Vec<ConclusionOutlinePart>,
}

#[derive(Deserialize)]
struct ConclusionOutlinePart {
    #[serde(default)]
    content: String,
}

#[derive(Deserialize)]
struct ConclusionSubtitleGroup {
    #[serde(default)]
    part_subtitle: Vec<ConclusionSubtitlePart>,
}

#[derive(Deserialize)]
struct ConclusionSubtitlePart {
    #[serde(default)]
    content: String,
}

#[derive(Deserialize)]
struct WatchLaterData {
    list: Vec<WatchLaterItem>,
}

#[derive(Deserialize)]
struct WatchLaterItem {
    #[serde(default)]
    bvid: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    pic: Option<String>,
    #[serde(default)]
    duration: i64,
    #[serde(default)]
    progress: i64,
    #[serde(default)]
    desc: String,
    #[serde(default)]
    add_at: Option<i64>,
    #[serde(default)]
    owner: Owner,
}

#[derive(Default, Deserialize)]
struct Owner {
    #[serde(default)]
    name: String,
}

#[derive(Deserialize)]
struct FavouriteFoldersData {
    list: Option<Vec<FavouriteFolderData>>,
}

#[derive(Deserialize)]
struct FavouriteFolderData {
    id: i64,
    title: String,
}

#[derive(Deserialize)]
struct FavouriteItemsData {
    #[serde(deserialize_with = "Deserialize::deserialize")]
    medias: Option<Vec<FavouriteItem>>,
    has_more: bool,
}

fn favourite_page_continues(data: &FavouriteItemsData, page: i64) -> Result<bool, GatewayError> {
    if data
        .medias
        .iter()
        .flatten()
        .any(|item| item.attr == 0 && (item.bvid.trim().is_empty() || item.title.trim().is_empty()))
    {
        return Err(GatewayError::InvalidResponse);
    }
    if !data.has_more {
        return Ok(false);
    }
    if page >= FAVOURITE_MAX_PAGES {
        return Err(GatewayError::IncompleteSnapshot);
    }
    if data.medias.as_ref().is_none_or(Vec::is_empty) {
        return Err(GatewayError::InvalidResponse);
    }
    Ok(true)
}

#[derive(Deserialize)]
struct FavouriteItem {
    #[serde(default)]
    bvid: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    cover: Option<String>,
    #[serde(default)]
    duration: i64,
    #[serde(default)]
    intro: String,
    #[serde(default)]
    fav_time: Option<i64>,
    #[serde(default)]
    attr: i64,
    #[serde(default)]
    upper: Owner,
}

#[derive(Deserialize)]
struct HistoryData {
    #[serde(default)]
    list: Vec<HistoryItem>,
}

#[derive(Deserialize)]
struct HistoryItem {
    #[serde(default)]
    progress: i64,
    #[serde(default)]
    duration: i64,
    #[serde(default)]
    history: HistoryIdentity,
}

#[derive(Default, Deserialize)]
struct HistoryIdentity {
    #[serde(default)]
    bvid: String,
    #[serde(default)]
    business: String,
}

fn extract_session_cookie(headers: &reqwest::header::HeaderMap) -> Option<String> {
    const ALLOWED: [&str; 6] = [
        "SESSDATA",
        "bili_jct",
        "DedeUserID",
        "DedeUserID__ckMd5",
        "sid",
        "buvid3",
    ];
    let mut values = BTreeMap::new();
    for header in headers.get_all(SET_COOKIE) {
        let Ok(header) = header.to_str() else {
            continue;
        };
        let Some(pair) = header.split(';').next() else {
            continue;
        };
        let Some((name, value)) = pair.split_once('=') else {
            continue;
        };
        if ALLOWED.contains(&name) && !value.is_empty() {
            values.insert(name.to_owned(), value.to_owned());
        }
    }
    if !values.contains_key("SESSDATA") {
        return None;
    }
    Some(
        values
            .into_iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect::<Vec<_>>()
            .join("; "),
    )
}

fn normalize_video_detail(
    data: VideoDetailData,
    expected_bvid: &str,
) -> Result<RemoteVideoDetail, GatewayError> {
    if data.bvid != expected_bvid {
        return Err(GatewayError::InvalidResponse);
    }
    let cid = data
        .pages
        .first()
        .map(|page| page.cid)
        .filter(|cid| *cid > 0)
        .ok_or(GatewayError::InvalidResponse)?;
    Ok(RemoteVideoDetail {
        cid,
        up_mid: data.owner.mid,
    })
}

fn parse_watch_later(data: WatchLaterData, observed_at: DateTime<Utc>) -> Vec<ImportedContent> {
    data.list
        .into_iter()
        .filter(|item| !item.bvid.is_empty() && !item.title.is_empty())
        .map(|item| {
            let (progress_seconds, progress_ratio) =
                normalize_progress(item.progress, item.duration);
            let bvid = item.bvid;
            ImportedContent {
                platform: ContentPlatform::Bilibili,
                external_id: bvid.clone(),
                canonical_url: format!("https://www.bilibili.com/video/{bvid}"),
                title: item.title,
                creator: item.owner.name,
                cover_url: item.pic,
                duration_seconds: item.duration.max(0),
                description: item.desc,
                platform_tags: Vec::new(),
                saved_at: timestamp_or(item.add_at, observed_at),
                progress_seconds,
                progress_ratio,
            }
        })
        .collect()
}

fn parse_favourite_items(
    data: FavouriteItemsData,
    observed_at: DateTime<Utc>,
) -> Vec<ImportedContent> {
    data.medias
        .unwrap_or_default()
        .into_iter()
        .filter(|item| item.attr == 0 && !item.bvid.is_empty() && !item.title.is_empty())
        .map(|item| {
            let bvid = item.bvid;
            ImportedContent {
                platform: ContentPlatform::Bilibili,
                external_id: bvid.clone(),
                canonical_url: format!("https://www.bilibili.com/video/{bvid}"),
                title: item.title,
                creator: item.upper.name,
                cover_url: item.cover,
                duration_seconds: item.duration.max(0),
                description: item.intro,
                platform_tags: Vec::new(),
                saved_at: timestamp_or(item.fav_time, observed_at),
                progress_seconds: 0,
                progress_ratio: 0.0,
            }
        })
        .collect()
}

fn parse_history(data: HistoryData) -> Vec<ViewingProgress> {
    data.list
        .into_iter()
        .filter(|item| item.history.business == "archive" && !item.history.bvid.is_empty())
        .map(|item| {
            let (progress_seconds, progress_ratio) =
                normalize_progress(item.progress, item.duration);
            ViewingProgress {
                bvid: item.history.bvid,
                progress_seconds,
                progress_ratio,
            }
        })
        .collect()
}

fn normalize_progress(progress: i64, duration: i64) -> (i64, f64) {
    let duration = duration.max(0);
    let progress = if progress < 0 {
        duration
    } else {
        progress.max(0)
    };
    let progress = if duration > 0 {
        progress.min(duration)
    } else {
        progress
    };
    let ratio = if duration == 0 {
        0.0
    } else {
        (progress as f64 / duration as f64).clamp(0.0, 1.0)
    };
    (progress, ratio)
}

fn timestamp_or(value: Option<i64>, fallback: DateTime<Utc>) -> DateTime<Utc> {
    value
        .and_then(|timestamp| DateTime::from_timestamp(timestamp, 0))
        .unwrap_or(fallback)
}

fn normalize_bilibili_url(value: &str) -> Result<String, GatewayError> {
    if value.starts_with("//") {
        return Ok(format!("https:{value}"));
    }
    if value.starts_with("https://") {
        return Ok(value.to_owned());
    }
    Err(GatewayError::InvalidResponse)
}

fn md5_hex(input: &[u8]) -> String {
    const SHIFTS: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5,
        9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10,
        15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    const CONSTANTS: [u32; 64] = [
        0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613,
        0xfd469501, 0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193,
        0xa679438e, 0x49b40821, 0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d,
        0x02441453, 0xd8a1e681, 0xe7d3fbc8, 0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed,
        0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a, 0xfffa3942, 0x8771f681, 0x6d9d6122,
        0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70, 0x289b7ec6, 0xeaa127fa,
        0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665, 0xf4292244,
        0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
        0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb,
        0xeb86d391,
    ];

    let bit_length = (input.len() as u64).wrapping_mul(8);
    let mut message = input.to_vec();
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&bit_length.to_le_bytes());

    let (mut a0, mut b0, mut c0, mut d0) = (
        0x67452301_u32,
        0xefcdab89_u32,
        0x98badcfe_u32,
        0x10325476_u32,
    );
    for chunk in message.chunks_exact(64) {
        let mut words = [0_u32; 16];
        for (index, word) in words.iter_mut().enumerate() {
            let start = index * 4;
            *word = u32::from_le_bytes(chunk[start..start + 4].try_into().unwrap_or([0; 4]));
        }
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for index in 0..64 {
            let (function, word_index) = match index {
                0..=15 => ((b & c) | (!b & d), index),
                16..=31 => ((d & b) | (!d & c), (5 * index + 1) % 16),
                32..=47 => (b ^ c ^ d, (3 * index + 5) % 16),
                _ => (c ^ (b | !d), (7 * index) % 16),
            };
            let next = b.wrapping_add(
                a.wrapping_add(function)
                    .wrapping_add(CONSTANTS[index])
                    .wrapping_add(words[word_index])
                    .rotate_left(SHIFTS[index]),
            );
            (a, b, c, d) = (d, next, b, c);
        }
        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }

    [a0, b0, c0, d0]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn build_mixin_key(img_url: &str, sub_url: &str) -> Result<String, GatewayError> {
    const MIXIN_KEY_ENC_TAB: [usize; 64] = [
        46, 47, 18, 2, 53, 8, 23, 32, 15, 50, 10, 31, 58, 3, 45, 35, 27, 43, 5, 49, 33, 9, 42, 19,
        29, 28, 14, 39, 12, 38, 41, 13, 37, 48, 7, 16, 24, 55, 40, 61, 26, 17, 0, 1, 60, 51, 30, 4,
        22, 25, 54, 21, 56, 59, 6, 63, 57, 62, 11, 36, 20, 34, 44, 52,
    ];
    fn filename_stem(url: &str) -> Option<&str> {
        url.rsplit('/').next()?.split('.').next()
    }

    let raw_key = format!(
        "{}{}",
        filename_stem(img_url).ok_or(GatewayError::InvalidResponse)?,
        filename_stem(sub_url).ok_or(GatewayError::InvalidResponse)?
    );
    let chars = raw_key.chars().collect::<Vec<_>>();
    let key = MIXIN_KEY_ENC_TAB
        .into_iter()
        .filter_map(|index| chars.get(index).copied())
        .take(32)
        .collect::<String>();
    if key.chars().count() != 32 {
        return Err(GatewayError::InvalidResponse);
    }
    Ok(key)
}

fn normalize_conclusion(data: ConclusionData) -> Result<AiConclusion, GatewayError> {
    if data.code == 1 {
        return Ok(if data.stid.as_deref() == Some("0") {
            AiConclusion::Queued
        } else {
            AiConclusion::Unavailable
        });
    }
    if data.code == -1 {
        return Ok(AiConclusion::Unavailable);
    }
    if data.code != 0 {
        return Err(GatewayError::Api(data.code));
    }

    let model = data.model_result.ok_or(GatewayError::InvalidResponse)?;
    let summary = model.summary.trim().to_owned();
    let outline = model
        .outline
        .into_iter()
        .flat_map(|section| {
            std::iter::once(section.title)
                .chain(section.part_outline.into_iter().map(|part| part.content))
        })
        .map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>();
    let subtitle = model
        .subtitle
        .into_iter()
        .flat_map(|group| group.part_subtitle)
        .map(|part| part.content.trim().to_owned())
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    if summary.is_empty() && outline.is_empty() && subtitle.is_empty() {
        return Ok(AiConclusion::Unavailable);
    }

    Ok(AiConclusion::Ready {
        summary,
        outline,
        subtitle: (!subtitle.is_empty()).then_some(subtitle),
    })
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;

    fn observed_at() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 7, 22, 10, 0, 0)
            .single()
            .expect("测试时间应有效")
    }

    #[test]
    fn parses_watch_later_fixture_and_completed_progress() {
        let data: WatchLaterData = serde_json::from_str(
            r#"{"list":[{"bvid":"BV1Watch","title":"稍后看","pic":"https://i0.hdslb.com/a.jpg","duration":100,"progress":-1,"desc":"简介","add_at":1720000000,"owner":{"name":"UP 主"}}]}"#,
        )
        .expect("夹具应能解析");
        let items = parse_watch_later(data, observed_at());

        assert_eq!(items.len(), 1);
        assert_eq!(items[0].external_id, "BV1Watch");
        assert_eq!(items[0].progress_seconds, 100);
        assert_eq!(items[0].progress_ratio, 1.0);
    }

    #[test]
    fn favourite_pagination_only_accepts_a_confirmed_last_page_at_the_cap() {
        let last: FavouriteItemsData =
            serde_json::from_str(r#"{"medias":null,"has_more":false}"#).unwrap();
        assert!(!favourite_page_continues(&last, FAVOURITE_MAX_PAGES).unwrap());
        let truncated: FavouriteItemsData = serde_json::from_str(
            r#"{"medias":[{"bvid":"BV1Fav","title":"收藏"}],"has_more":true}"#,
        )
        .unwrap();
        assert!(favourite_page_continues(&truncated, FAVOURITE_MAX_PAGES - 1).unwrap());
        assert!(matches!(
            favourite_page_continues(&truncated, FAVOURITE_MAX_PAGES),
            Err(GatewayError::IncompleteSnapshot)
        ));
        let malformed: FavouriteItemsData =
            serde_json::from_str(r#"{"medias":[{}],"has_more":false}"#).unwrap();
        assert!(matches!(
            favourite_page_continues(&malformed, 1),
            Err(GatewayError::InvalidResponse)
        ));
        assert!(serde_json::from_str::<FavouriteItemsData>(r#"{"medias":[]}"#).is_err());
        assert!(serde_json::from_str::<FavouriteItemsData>(r#"{"has_more":false}"#).is_err());
        assert!(serde_json::from_str::<WatchLaterData>(r#"{}"#).is_err());
    }

    #[test]
    fn parses_favourite_fixture_and_skips_invalid_media() {
        let data: FavouriteItemsData = serde_json::from_str(
            r#"{"medias":[{"bvid":"BV1Fav","title":"收藏视频","cover":"https://i0.hdslb.com/f.jpg","duration":360,"intro":"值得回看","fav_time":1720000000,"attr":0,"upper":{"name":"作者"}},{"bvid":"BV1Gone","title":"失效视频","duration":0,"attr":9,"upper":{"name":""}}],"has_more":false}"#,
        )
        .expect("夹具应能解析");
        let items = parse_favourite_items(data, observed_at());

        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "收藏视频");
        assert_eq!(items[0].description, "值得回看");
    }

    #[test]
    fn parses_history_fixture_for_archive_progress_only() {
        let data: HistoryData = serde_json::from_str(
            r#"{"list":[{"progress":45,"duration":90,"history":{"bvid":"BV1Half","business":"archive"}},{"progress":20,"duration":40,"history":{"bvid":"","business":"pgc"}}]}"#,
        )
        .expect("夹具应能解析");
        let progress = parse_history(data);

        assert_eq!(progress.len(), 1);
        assert_eq!(progress[0].bvid, "BV1Half");
        assert_eq!(progress[0].progress_ratio, 0.5);
    }

    #[test]
    fn video_detail_and_subtitle_fixtures_keep_analysis_sources() {
        #[derive(Deserialize)]
        struct Detail {
            bvid: String,
            desc: String,
            pages: Vec<Page>,
        }
        #[derive(Deserialize)]
        struct Page {
            cid: i64,
        }
        #[derive(Deserialize)]
        struct SubtitleData {
            subtitle: SubtitleList,
        }
        #[derive(Deserialize)]
        struct SubtitleList {
            subtitles: Vec<Subtitle>,
        }
        #[derive(Deserialize)]
        struct Subtitle {
            lan: String,
            subtitle_url: String,
        }

        let detail: Detail = serde_json::from_str(
            r#"{"bvid":"BV1Detail","desc":"用于摘要的简介","pages":[{"cid":12345}]}"#,
        )
        .expect("详情夹具应能解析");
        let subtitle: SubtitleData = serde_json::from_str(
            r#"{"subtitle":{"subtitles":[{"lan":"zh-CN","subtitle_url":"//aisubtitle.hdslb.com/test.json"}]}}"#,
        )
        .expect("字幕夹具应能解析");

        assert_eq!(detail.bvid, "BV1Detail");
        assert_eq!(detail.desc, "用于摘要的简介");
        assert_eq!(detail.pages[0].cid, 12345);
        assert_eq!(subtitle.subtitle.subtitles[0].lan, "zh-CN");
        assert!(
            subtitle.subtitle.subtitles[0]
                .subtitle_url
                .ends_with("test.json")
        );
    }

    #[test]
    fn video_detail_rejects_a_response_for_another_bvid() {
        let data: VideoDetailData = serde_json::from_str(
            r#"{"bvid":"BV1Other","pages":[{"cid":12345}],"owner":{"mid":42}}"#,
        )
        .expect("详情夹具应能解析");

        assert!(matches!(
            normalize_video_detail(data, "BV1Expected"),
            Err(GatewayError::InvalidResponse)
        ));
    }

    #[test]
    fn conclusion_fixture_normalizes_ready_ai_subtitle_and_outline() {
        let data: ConclusionData = serde_json::from_str(
            r#"{"code":0,"model_result":{"summary":"整体总结","outline":[{"title":"第一部分","part_outline":[{"content":"关键事实"}]}],"subtitle":[{"part_subtitle":[{"content":"第一句"},{"content":"第二句"}]}]},"stid":"123"}"#,
        )
        .expect("总结夹具应能解析");

        let normalized = normalize_conclusion(data).expect("总结应能归一化");
        assert_eq!(
            normalized,
            AiConclusion::Ready {
                summary: "整体总结".to_owned(),
                outline: vec!["第一部分".to_owned(), "关键事实".to_owned()],
                subtitle: Some("第一句\n第二句".to_owned()),
            }
        );
    }

    #[test]
    fn conclusion_fixture_distinguishes_queue_and_unavailable() {
        let queued: ConclusionData =
            serde_json::from_str(r#"{"code":1,"model_result":null,"stid":"0"}"#)
                .expect("排队夹具应能解析");
        let unavailable: ConclusionData =
            serde_json::from_str(r#"{"code":-1,"model_result":null,"stid":""}"#)
                .expect("不支持夹具应能解析");

        assert_eq!(normalize_conclusion(queued).unwrap(), AiConclusion::Queued);
        assert_eq!(
            normalize_conclusion(unavailable).unwrap(),
            AiConclusion::Unavailable
        );
    }

    #[test]
    fn wbi_mixin_key_matches_documented_fixture() {
        let key = build_mixin_key(
            "https://i0.hdslb.com/bfs/wbi/7cd084941338484aae1ad9425b84077c.png",
            "https://i0.hdslb.com/bfs/wbi/4932caff0ff746eab6f01bf08b70ac45.png",
        )
        .expect("WBI 图片 key 应能混排");

        assert_eq!(key, "ea1db124af3c7062474693fa704f4ff8");
    }

    #[test]
    fn local_md5_matches_standard_vector() {
        assert_eq!(md5_hex(b"abc"), "900150983cd24fb0d6963f7d28e17f72");
    }

    #[test]
    fn cookie_extraction_whitelists_session_fields() {
        let mut headers = reqwest::header::HeaderMap::new();
        headers.append(
            SET_COOKIE,
            "SESSDATA=secret; Path=/; HttpOnly".parse().unwrap(),
        );
        headers.append(SET_COOKIE, "bili_jct=csrf; Path=/".parse().unwrap());
        headers.append(SET_COOKIE, "unrelated=ignored; Path=/".parse().unwrap());

        let cookie = extract_session_cookie(&headers).expect("应提取登录凭据");
        assert!(cookie.contains("SESSDATA=secret"));
        assert!(cookie.contains("bili_jct=csrf"));
        assert!(!cookie.contains("unrelated"));
    }
}
