use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

use chrono::{Duration, Utc};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;
use tokio::{
    sync::{Mutex, MutexGuard, Notify},
    time::sleep,
};

use crate::{
    ai::{
        AnalysisInput, AnalysisOutput, AnalysisProvider, ApiKeyError, ApiKeyStore,
        DEEPSEEK_LOCAL_SECRET_REF, OpenAiCompatibleProvider, ProviderError,
    },
    bilibili::{AiConclusion, BilibiliGateway, CredentialError, CredentialStore},
    domain::{AiProviderSettings, AnalysisCandidate, AnalysisQuality, CURRENT_ANALYSIS_VERSION},
    storage::{
        AnalysisCardUpdate, AnalysisCompletion, AnalysisJobRepository, AnalysisQueueStatus,
        AnalysisRepository, AnalysisStart, StorageError,
    },
};

const DEFAULT_PROVIDER: &str = "deepseek";
const DEFAULT_BASE_URL: &str = "https://api.deepseek.com";
const DEFAULT_MODEL: &str = "deepseek-v4-flash";
const MAX_BATCH_SIZE: u32 = 10;
const MAX_PRIORITY_ITEMS: usize = 50;
const BACKGROUND_ANALYSIS_INTERVAL_SECONDS: u64 = 15;
const BACKGROUND_IDLE_INTERVAL_SECONDS: u64 = 20;
const BACKGROUND_LEASE_MINUTES: i64 = 2;
const MAX_BACKGROUND_ATTEMPTS: u32 = 5;

#[derive(Debug, Error)]
pub enum AnalysisServiceError {
    #[error(transparent)]
    Storage(#[from] StorageError),
    #[error(transparent)]
    ApiKeyStorage(#[from] ApiKeyError),
    #[error(transparent)]
    BilibiliCredential(#[from] CredentialError),
    #[error(transparent)]
    Provider(#[from] ProviderError),
    #[error("请先配置 AI API Key")]
    NotConfigured,
    #[error("启用云端分析前需要确认数据发送范围")]
    PrivacyConsentRequired,
    #[error("AI 整理已暂停")]
    Paused,
    #[error("AI 整理配置已变更，请重新开始")]
    SettingsChanged,
    #[error("AI Provider 配置无效")]
    InvalidSettings,
    #[error("后台整理内容 ID 无效")]
    InvalidItemIds,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiSettingsView {
    pub provider: String,
    pub base_url: String,
    pub model: String,
    pub configured: bool,
    pub enabled: bool,
    pub consent_granted: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CloudAiAction {
    Pause,
    Resume,
    Revoke,
}

#[derive(Clone)]
pub struct SaveCloudAiSettings {
    pub base_url: String,
    pub model: String,
    pub api_key: Option<String>,
    pub privacy_consent: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AnalysisBatchView {
    pub analyzed_count: u32,
    pub failed_count: u32,
    pub skipped_count: u32,
    pub queued_count: u32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AnalysisQueueStatusView {
    pub total_count: u32,
    pub completed_count: u32,
    pub remaining_count: u32,
    pub queued_count: u32,
    pub running_count: u32,
    pub failed_count: u32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AnalysisCardUpdateView {
    pub item_id: String,
    pub summary: Option<String>,
    pub tags: Vec<String>,
    pub analysis_quality: AnalysisQuality,
}

pub struct AnalysisService {
    repository: Arc<dyn AnalysisRepository>,
    jobs: Arc<dyn AnalysisJobRepository>,
    api_keys: Arc<dyn ApiKeyStore>,
    bilibili_gateway: Arc<dyn BilibiliGateway>,
    bilibili_credentials: Arc<dyn CredentialStore>,
    request_lock: Mutex<()>,
    authorization_lock: Mutex<()>,
    policy_revision: AtomicU64,
    wake_background: Notify,
}

impl AnalysisService {
    pub fn new(
        repository: Arc<dyn AnalysisRepository>,
        jobs: Arc<dyn AnalysisJobRepository>,
        api_keys: Arc<dyn ApiKeyStore>,
        bilibili_gateway: Arc<dyn BilibiliGateway>,
        bilibili_credentials: Arc<dyn CredentialStore>,
    ) -> Self {
        Self {
            repository,
            jobs,
            api_keys,
            bilibili_gateway,
            bilibili_credentials,
            request_lock: Mutex::new(()),
            authorization_lock: Mutex::new(()),
            policy_revision: AtomicU64::new(0),
            wake_background: Notify::new(),
        }
    }

    pub async fn settings(&self) -> Result<AiSettingsView, AnalysisServiceError> {
        let settings = self
            .repository
            .get_ai_settings()
            .await?
            .unwrap_or_else(default_settings);
        Ok(settings_view(
            settings,
            self.api_keys.load().is_ok_and(|key| key.is_some()),
        ))
    }

    pub async fn save_cloud_settings(
        &self,
        input: SaveCloudAiSettings,
    ) -> Result<AiSettingsView, AnalysisServiceError> {
        if !input.privacy_consent {
            return Err(AnalysisServiceError::PrivacyConsentRequired);
        }
        validate_settings(&input.base_url, &input.model)?;

        let _permit = self.authorization_lock.lock().await;
        let previous_key = self.api_keys.load()?;
        if let Some(value) = input.api_key.filter(|value| !value.trim().is_empty()) {
            self.api_keys
                .save(crate::ai::ApiKeySecret::new(value.trim().to_owned()))?;
        } else if previous_key.is_none() {
            return Err(AnalysisServiceError::NotConfigured);
        }

        let settings = AiProviderSettings {
            provider: DEFAULT_PROVIDER.to_owned(),
            base_url: input.base_url.trim_end_matches('/').to_owned(),
            model: input.model.trim().to_owned(),
            secret_ref: DEEPSEEK_LOCAL_SECRET_REF.to_owned(),
            enabled: true,
            consent_granted: true,
        };
        if let Err(error) = self
            .repository
            .save_ai_settings(&settings, Utc::now())
            .await
        {
            match previous_key {
                Some(value) => self.api_keys.save(value)?,
                None => self.api_keys.delete()?,
            }
            return Err(error.into());
        }

        self.policy_revision.fetch_add(1, Ordering::Relaxed);
        self.wake_background.notify_one();
        Ok(settings_view(settings, true))
    }

    pub async fn set_cloud_mode(
        &self,
        action: CloudAiAction,
    ) -> Result<AiSettingsView, AnalysisServiceError> {
        let _permit = self.authorization_lock.lock().await;
        let mut settings = self
            .repository
            .get_ai_settings()
            .await?
            .unwrap_or_else(default_settings);
        let key_status = self.api_keys.load();
        let configured = match action {
            CloudAiAction::Resume => key_status?.is_some(),
            _ => key_status.is_ok_and(|key| key.is_some()),
        };
        match action {
            CloudAiAction::Pause => settings.enabled = false,
            CloudAiAction::Resume => {
                if !settings.consent_granted {
                    return Err(AnalysisServiceError::PrivacyConsentRequired);
                }
                if !configured {
                    return Err(AnalysisServiceError::NotConfigured);
                }
                settings.enabled = true;
            }
            CloudAiAction::Revoke => {
                settings.enabled = false;
                settings.consent_granted = false;
            }
        }
        self.repository
            .save_ai_settings(&settings, Utc::now())
            .await?;
        self.policy_revision.fetch_add(1, Ordering::Relaxed);
        if settings.enabled {
            self.wake_background.notify_one();
        }
        Ok(settings_view(settings, configured))
    }

    pub async fn retry_failed_jobs(&self) -> Result<AnalysisQueueStatusView, AnalysisServiceError> {
        self.jobs.reset_failed(Utc::now()).await?;
        self.wake_background.notify_one();
        self.queue_status().await
    }

    pub async fn analyze_batch(
        &self,
        requested_limit: u32,
    ) -> Result<AnalysisBatchView, AnalysisServiceError> {
        let _guard = self.request_lock.lock().await;
        let (settings, provider, revision) = self.configured_provider().await?;
        let limit = requested_limit.clamp(1, MAX_BATCH_SIZE);
        let candidates = self.repository.list_analysis_candidates(limit * 20).await?;
        self.run_batch(&settings, &provider, candidates, limit, revision)
            .await
    }

    pub async fn analyze_item(
        &self,
        item_id: &str,
    ) -> Result<AnalysisBatchView, AnalysisServiceError> {
        let _guard = self.request_lock.lock().await;
        let (settings, provider, revision) = self.configured_provider().await?;
        let candidate = self.repository.get_analysis_candidate(item_id).await?;
        self.run_batch(&settings, &provider, vec![candidate], 1, revision)
            .await
    }

    pub async fn prioritize_items(
        &self,
        item_ids: Vec<String>,
    ) -> Result<AnalysisQueueStatusView, AnalysisServiceError> {
        if item_ids.len() > MAX_PRIORITY_ITEMS
            || item_ids
                .iter()
                .any(|item_id| item_id.is_empty() || item_id.chars().count() > 120)
        {
            return Err(AnalysisServiceError::InvalidItemIds);
        }
        self.jobs.prioritize_items(&item_ids, Utc::now()).await?;
        self.queue_status().await
    }

    pub async fn queue_status(&self) -> Result<AnalysisQueueStatusView, AnalysisServiceError> {
        Ok(queue_status_view(self.jobs.status().await?))
    }

    pub async fn card_updates(
        &self,
        item_ids: Vec<String>,
    ) -> Result<Vec<AnalysisCardUpdateView>, AnalysisServiceError> {
        if item_ids.len() > MAX_PRIORITY_ITEMS
            || item_ids
                .iter()
                .any(|item_id| item_id.is_empty() || item_id.chars().count() > 120)
        {
            return Err(AnalysisServiceError::InvalidItemIds);
        }
        Ok(self
            .jobs
            .card_updates(&item_ids)
            .await?
            .into_iter()
            .map(card_update_view)
            .collect())
    }

    pub async fn run_background(self: Arc<Self>) {
        if let Err(error) = self.jobs.enqueue_incomplete(Utc::now()).await {
            tracing::warn!(
                error_code = "queue_initialization_failed",
                error = %error,
                "后台整理队列初始化失败"
            );
        }

        loop {
            let delay_seconds = self.background_tick().await;
            tokio::select! {
                _ = sleep(std::time::Duration::from_secs(delay_seconds)) => {},
                _ = self.wake_background.notified() => {},
            }
        }
    }

    async fn background_tick(&self) -> u64 {
        match self.settings().await {
            Ok(settings) if settings.enabled => {}
            Ok(_) => return BACKGROUND_IDLE_INTERVAL_SECONDS,
            Err(error) => {
                tracing::warn!(
                    error_code = "queue_settings_failed",
                    error = %error,
                    "后台整理暂时无法读取配置"
                );
                return BACKGROUND_IDLE_INTERVAL_SECONDS;
            }
        }

        let now = Utc::now();
        let job = match self
            .jobs
            .claim_next(now, now + Duration::minutes(BACKGROUND_LEASE_MINUTES))
            .await
        {
            Ok(Some(job)) => job,
            Ok(None) => return BACKGROUND_IDLE_INTERVAL_SECONDS,
            Err(error) => {
                tracing::warn!(
                    error_code = "queue_claim_failed",
                    error = %error,
                    "后台整理任务领取失败"
                );
                return BACKGROUND_IDLE_INTERVAL_SECONDS;
            }
        };

        match self.analyze_item(&job.item_id).await {
            Ok(result) if result.analyzed_count > 0 || result.skipped_count > 0 => {
                if let Err(error) = self.jobs.complete_job(&job.id, Utc::now()).await {
                    tracing::warn!(
                        job_id = job.id,
                        error_code = "queue_complete_failed",
                        error = %error,
                        "后台整理任务完成状态保存失败"
                    );
                } else {
                    tracing::info!(job_id = job.id, "后台整理任务已完成");
                }
            }
            Ok(_) => {
                self.schedule_background_retry(&job.id, job.attempts, "analysis_invalid")
                    .await;
            }
            Err(
                AnalysisServiceError::Paused
                | AnalysisServiceError::PrivacyConsentRequired
                | AnalysisServiceError::SettingsChanged
                | AnalysisServiceError::NotConfigured,
            ) => {
                if self.jobs.release_claim(&job.id, Utc::now()).await.is_err() {
                    tracing::warn!(job_id = job.id, "无法归还因 AI 设置变更中断的任务");
                }
            }
            Err(error) => {
                let error_code = analysis_service_error_code(&error);
                self.schedule_background_retry(&job.id, job.attempts, error_code)
                    .await;
            }
        }

        BACKGROUND_ANALYSIS_INTERVAL_SECONDS
    }

    async fn schedule_background_retry(&self, job_id: &str, attempts: u32, error_code: &str) {
        let now = Utc::now();
        let result = if attempts >= MAX_BACKGROUND_ATTEMPTS {
            self.jobs.fail_job(job_id, error_code, now).await
        } else {
            self.jobs
                .retry_job(
                    job_id,
                    error_code,
                    now + background_retry_delay(attempts),
                    now,
                )
                .await
        };
        if let Err(error) = result {
            tracing::warn!(
                job_id,
                error_code = "queue_retry_failed",
                error = %error,
                "后台整理重试状态保存失败"
            );
        }
    }

    async fn active_settings(&self) -> Result<AiProviderSettings, AnalysisServiceError> {
        let settings = self
            .repository
            .get_ai_settings()
            .await?
            .ok_or(AnalysisServiceError::NotConfigured)?;
        if !settings.consent_granted {
            return Err(AnalysisServiceError::PrivacyConsentRequired);
        }
        if !settings.enabled {
            return Err(AnalysisServiceError::Paused);
        }
        Ok(settings)
    }

    async fn cloud_permit(
        &self,
        revision: u64,
    ) -> Result<MutexGuard<'_, ()>, AnalysisServiceError> {
        let permit = self.authorization_lock.lock().await;
        self.active_settings().await?;
        if self.policy_revision.load(Ordering::Relaxed) != revision {
            return Err(AnalysisServiceError::SettingsChanged);
        }
        Ok(permit)
    }

    async fn configured_provider(
        &self,
    ) -> Result<(AiProviderSettings, OpenAiCompatibleProvider, u64), AnalysisServiceError> {
        let _permit = self.authorization_lock.lock().await;
        let settings = self.active_settings().await?;
        let api_key = self
            .api_keys
            .load()?
            .ok_or(AnalysisServiceError::NotConfigured)?;
        let provider = OpenAiCompatibleProvider::new(
            settings.base_url.clone(),
            settings.model.clone(),
            api_key,
        )?;
        Ok((
            settings,
            provider,
            self.policy_revision.load(Ordering::Relaxed),
        ))
    }

    async fn run_batch(
        &self,
        settings: &AiProviderSettings,
        provider: &dyn AnalysisProvider,
        candidates: Vec<AnalysisCandidate>,
        limit: u32,
        revision: u64,
    ) -> Result<AnalysisBatchView, AnalysisServiceError> {
        let mut result = AnalysisBatchView {
            analyzed_count: 0,
            failed_count: 0,
            skipped_count: 0,
            queued_count: 0,
        };

        for candidate in candidates {
            if result.analyzed_count + result.failed_count >= limit {
                break;
            }
            let mut source = {
                let _permit = self.cloud_permit(revision).await?;
                self.select_source(&candidate).await?
            };
            if source.queued {
                result.queued_count += 1;
            }
            let mut used_metadata_fallback = false;
            loop {
                let source_hash = source_hash(&candidate, &source);
                let same_result = candidate.current_source_hash.as_deref() == Some(&source_hash)
                    && candidate.current_provider.as_deref() == Some(&settings.provider)
                    && candidate.current_model.as_deref() == Some(&settings.model);
                let would_downgrade = source.kind == "metadata"
                    && candidate.current_quality == Some(AnalysisQuality::Full);
                if same_result || would_downgrade {
                    result.skipped_count += 1;
                    self.jobs
                        .complete_item(&candidate.item_id, Utc::now())
                        .await?;
                    break;
                }

                let permit = self.cloud_permit(revision).await?;
                let analysis_id = self
                    .repository
                    .start_analysis(AnalysisStart {
                        video_id: &candidate.video_id,
                        source_kind: source.kind,
                        source_hash: &source_hash,
                        provider: &settings.provider,
                        model: &settings.model,
                        quality: source.quality,
                        now: Utc::now(),
                    })
                    .await?;
                let input = AnalysisInput {
                    platform: candidate.platform.as_db_value().to_owned(),
                    title: candidate.title.clone(),
                    creator: candidate.creator.clone(),
                    source_kind: source.label.to_owned(),
                    metadata_only: source.kind == "metadata",
                    source_text: source.text.clone(),
                    platform_tags: candidate.platform_tags.clone(),
                };

                let response = provider.analyze(&input).await;
                drop(permit);
                match response {
                    Ok(AnalysisOutput::Complete(output)) => {
                        self.repository
                            .complete_analysis(AnalysisCompletion {
                                analysis_id: &analysis_id,
                                video_id: &candidate.video_id,
                                short_summary: &output.short_summary,
                                overview: if input.metadata_only {
                                    &output.short_summary
                                } else {
                                    &output.overview
                                },
                                key_points: if input.metadata_only {
                                    &[]
                                } else {
                                    &output.key_points
                                },
                                worth_watching: if input.metadata_only {
                                    ""
                                } else {
                                    &output.worth_watching
                                },
                                tags: &output.tags,
                                now: Utc::now(),
                            })
                            .await?;
                        result.analyzed_count += 1;
                        self.jobs
                            .complete_item(&candidate.item_id, Utc::now())
                            .await?;
                        break;
                    }
                    Ok(AnalysisOutput::SourceMismatch)
                        if source.kind != "metadata" && !used_metadata_fallback =>
                    {
                        self.repository
                            .fail_analysis(&analysis_id, "source_mismatch", Utc::now())
                            .await?;
                        source = metadata_source(&candidate);
                        used_metadata_fallback = true;
                    }
                    Ok(AnalysisOutput::SourceMismatch) => {
                        self.repository
                            .fail_analysis(&analysis_id, "source_mismatch", Utc::now())
                            .await?;
                        result.failed_count += 1;
                        break;
                    }
                    Err(error) => {
                        let error_code = provider_error_code(&error);
                        self.repository
                            .fail_analysis(&analysis_id, error_code, Utc::now())
                            .await?;
                        result.failed_count += 1;
                        if matches!(error, ProviderError::InvalidResponse) {
                            break;
                        }
                        return Err(error.into());
                    }
                }
            }
        }
        Ok(result)
    }

    async fn select_source(
        &self,
        candidate: &AnalysisCandidate,
    ) -> Result<AnalysisSource, AnalysisServiceError> {
        if candidate.platform != crate::domain::ContentPlatform::Bilibili {
            return Ok(metadata_source(candidate));
        }
        let Some(credential) = self.bilibili_credentials.load()? else {
            return Ok(metadata_source(candidate));
        };
        let Ok(detail) = self
            .bilibili_gateway
            .video_detail(&credential, &candidate.external_id)
            .await
        else {
            return Ok(metadata_source(candidate));
        };

        if let Ok(Some(subtitle)) = self
            .bilibili_gateway
            .subtitle(&credential, &candidate.external_id, detail.cid)
            .await
        {
            return Ok(source_or_metadata(
                candidate,
                AnalysisSource {
                    kind: if subtitle.is_ai {
                        "bilibili_ai_subtitle"
                    } else {
                        "subtitle"
                    },
                    label: if subtitle.is_ai {
                        "B 站站内 AI 字幕"
                    } else {
                        "B 站已有字幕"
                    },
                    text: subtitle.text,
                    quality: AnalysisQuality::Full,
                    queued: false,
                },
            ));
        }

        match self
            .bilibili_gateway
            .ai_conclusion(
                &credential,
                &candidate.external_id,
                detail.cid,
                detail.up_mid,
            )
            .await
        {
            Ok(AiConclusion::Ready {
                summary: _,
                outline: _,
                subtitle: Some(subtitle),
            }) if !subtitle.trim().is_empty() => Ok(source_or_metadata(
                candidate,
                AnalysisSource {
                    kind: "bilibili_ai_subtitle",
                    label: "B 站站内 AI 字幕",
                    text: subtitle,
                    quality: AnalysisQuality::Full,
                    queued: false,
                },
            )),
            Ok(AiConclusion::Ready {
                summary,
                outline,
                subtitle: _,
            }) => {
                let text = std::iter::once(summary)
                    .chain(outline)
                    .map(|value| value.trim().to_owned())
                    .filter(|value| !value.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n");
                if text.is_empty() {
                    Ok(metadata_source(candidate))
                } else {
                    Ok(source_or_metadata(
                        candidate,
                        AnalysisSource {
                            kind: "bilibili_ai_summary",
                            label: "B 站站内 AI 总结与提纲",
                            text,
                            quality: AnalysisQuality::Full,
                            queued: false,
                        },
                    ))
                }
            }
            Ok(AiConclusion::Queued) => Ok(AnalysisSource {
                queued: true,
                ..metadata_source(candidate)
            }),
            Ok(AiConclusion::Unavailable) | Err(_) => Ok(metadata_source(candidate)),
        }
    }
}

struct AnalysisSource {
    kind: &'static str,
    label: &'static str,
    text: String,
    quality: AnalysisQuality,
    queued: bool,
}

fn default_settings() -> AiProviderSettings {
    AiProviderSettings {
        provider: DEFAULT_PROVIDER.to_owned(),
        base_url: DEFAULT_BASE_URL.to_owned(),
        model: DEFAULT_MODEL.to_owned(),
        secret_ref: DEEPSEEK_LOCAL_SECRET_REF.to_owned(),
        enabled: false,
        consent_granted: false,
    }
}

fn settings_view(settings: AiProviderSettings, configured: bool) -> AiSettingsView {
    AiSettingsView {
        provider: settings.provider,
        base_url: settings.base_url,
        model: settings.model,
        configured,
        enabled: settings.enabled && settings.consent_granted && configured,
        consent_granted: settings.consent_granted,
    }
}

fn validate_settings(base_url: &str, model: &str) -> Result<(), AnalysisServiceError> {
    let parsed = Url::parse(base_url).map_err(|_| AnalysisServiceError::InvalidSettings)?;
    if parsed.scheme() != "https"
        || parsed.host_str().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || model.trim().is_empty()
        || model.chars().count() > 120
    {
        return Err(AnalysisServiceError::InvalidSettings);
    }
    Ok(())
}

fn metadata_text(candidate: &AnalysisCandidate) -> String {
    let description = candidate.description.trim();
    let tags = candidate
        .platform_tags
        .iter()
        .map(|tag| tag.trim())
        .filter(|tag| !tag.is_empty())
        .collect::<Vec<_>>()
        .join("、");
    format!(
        "简介：{}\n平台标签：{}",
        if description.is_empty() {
            "（无）"
        } else {
            description
        },
        if tags.is_empty() { "（无）" } else { &tags }
    )
}

fn metadata_source(candidate: &AnalysisCandidate) -> AnalysisSource {
    AnalysisSource {
        kind: "metadata",
        label: "标题、简介和平台标签",
        text: metadata_text(candidate),
        quality: AnalysisQuality::Limited,
        queued: false,
    }
}

fn source_or_metadata(candidate: &AnalysisCandidate, source: AnalysisSource) -> AnalysisSource {
    if source_matches_candidate(candidate, &source.text) {
        source
    } else {
        tracing::warn!(
            source_kind = source.kind,
            "分析来源与视频元数据缺少可验证关联，已退回元数据"
        );
        metadata_source(candidate)
    }
}

fn source_matches_candidate(candidate: &AnalysisCandidate, source_text: &str) -> bool {
    let source = compact_text(source_text);
    if source.chars().count() < 3 {
        return false;
    }

    let mut primary = Vec::with_capacity(candidate.platform_tags.len() + 1);
    primary.push(candidate.title.as_str());
    primary.extend(candidate.platform_tags.iter().map(String::as_str));
    if primary
        .into_iter()
        .flat_map(text_trigrams)
        .any(|anchor| source.contains(&anchor))
    {
        return true;
    }

    let matching_description_anchors = text_trigrams(&candidate.description)
        .filter(|anchor| source.contains(anchor))
        .take(2)
        .count();
    matching_description_anchors >= 2
}

fn text_trigrams(value: &str) -> impl Iterator<Item = String> {
    let characters = compact_text(value).chars().collect::<Vec<_>>();
    characters
        .windows(3)
        .map(|window| window.iter().collect::<String>())
        .collect::<Vec<_>>()
        .into_iter()
}

fn compact_text(value: &str) -> String {
    value
        .chars()
        .filter(|character| character.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn source_hash(candidate: &AnalysisCandidate, source: &AnalysisSource) -> String {
    let mut hasher = Sha256::new();
    hasher.update(CURRENT_ANALYSIS_VERSION.as_bytes());
    hasher.update([0]);
    hasher.update(source.kind.as_bytes());
    hasher.update([0]);
    if candidate.platform != crate::domain::ContentPlatform::Bilibili {
        hasher.update(b"cross-platform-terminology-v2");
        hasher.update([0]);
        hasher.update(candidate.platform.as_db_value().as_bytes());
        hasher.update([0]);
    }
    for value in [
        candidate.title.as_str(),
        candidate.creator.as_str(),
        source.text.as_str(),
    ] {
        hasher.update(value.trim().as_bytes());
        hasher.update([0]);
    }
    for tag in &candidate.platform_tags {
        hasher.update(tag.trim().as_bytes());
        hasher.update([0]);
    }
    format!("{}:sha256:{:x}", source.kind, hasher.finalize())
}

fn provider_error_code(error: &ProviderError) -> &'static str {
    match error {
        ProviderError::Transport(_) => "network_error",
        ProviderError::Unauthorized => "unauthorized",
        ProviderError::RateLimited => "rate_limited",
        ProviderError::Unavailable => "provider_unavailable",
        ProviderError::Rejected(_) => "request_rejected",
        ProviderError::InvalidResponse => "invalid_response",
    }
}

fn analysis_service_error_code(error: &AnalysisServiceError) -> &'static str {
    match error {
        AnalysisServiceError::Provider(error) => provider_error_code(error),
        AnalysisServiceError::NotConfigured => "not_configured",
        AnalysisServiceError::Paused => "ai_paused",
        AnalysisServiceError::SettingsChanged => "ai_settings_changed",
        AnalysisServiceError::Storage(_) => "storage_error",
        AnalysisServiceError::ApiKeyStorage(_) => "credential_storage_error",
        AnalysisServiceError::BilibiliCredential(_) => "credential_error",
        AnalysisServiceError::PrivacyConsentRequired => "privacy_consent_required",
        AnalysisServiceError::InvalidSettings => "invalid_ai_settings",
        AnalysisServiceError::InvalidItemIds => "invalid_item_ids",
    }
}

fn background_retry_delay(attempts: u32) -> Duration {
    let exponent = attempts.saturating_sub(1).min(5);
    Duration::seconds(30 * (1_i64 << exponent))
}

fn queue_status_view(status: AnalysisQueueStatus) -> AnalysisQueueStatusView {
    AnalysisQueueStatusView {
        total_count: status.total_count,
        completed_count: status.completed_count,
        remaining_count: status.remaining_count(),
        queued_count: status.queued_count,
        running_count: status.running_count,
        failed_count: status.failed_count,
    }
}

fn card_update_view(update: AnalysisCardUpdate) -> AnalysisCardUpdateView {
    AnalysisCardUpdateView {
        item_id: update.item_id,
        summary: update.summary,
        tags: update.tags,
        analysis_quality: update.analysis_quality,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use async_trait::async_trait;

    use super::*;
    use crate::{
        ai::{AnalysisOutput, ApiKeySecret, CompletedAnalysis},
        bilibili::{
            AuthenticatedUser, BilibiliCredential, FavouriteFolder, GatewayError, QrLoginSession,
            QrPollStatus, RemoteVideoDetail, SubtitleDocument,
        },
        domain::{ContentPlatform, ImportedContent, ViewingProgress},
    };

    #[derive(Default)]
    struct RecordingRepository {
        starts: Mutex<Vec<String>>,
        failures: Mutex<Vec<String>>,
        completions: Mutex<Vec<String>>,
    }

    struct UnusedJobRepository;

    #[async_trait]
    impl AnalysisJobRepository for UnusedJobRepository {
        async fn enqueue_incomplete(
            &self,
            _now: chrono::DateTime<Utc>,
        ) -> Result<u64, StorageError> {
            Ok(0)
        }

        async fn prioritize_items(
            &self,
            _item_ids: &[String],
            _now: chrono::DateTime<Utc>,
        ) -> Result<u64, StorageError> {
            Ok(0)
        }

        async fn claim_next(
            &self,
            _now: chrono::DateTime<Utc>,
            _lease_until: chrono::DateTime<Utc>,
        ) -> Result<Option<crate::storage::AnalysisJob>, StorageError> {
            Ok(None)
        }

        async fn complete_job(
            &self,
            _job_id: &str,
            _now: chrono::DateTime<Utc>,
        ) -> Result<(), StorageError> {
            Ok(())
        }

        async fn complete_item(
            &self,
            _item_id: &str,
            _now: chrono::DateTime<Utc>,
        ) -> Result<(), StorageError> {
            Ok(())
        }

        async fn retry_job(
            &self,
            _job_id: &str,
            _error_code: &str,
            _available_at: chrono::DateTime<Utc>,
            _now: chrono::DateTime<Utc>,
        ) -> Result<(), StorageError> {
            Ok(())
        }

        async fn fail_job(
            &self,
            _job_id: &str,
            _error_code: &str,
            _now: chrono::DateTime<Utc>,
        ) -> Result<(), StorageError> {
            Ok(())
        }

        async fn release_claim(
            &self,
            _job_id: &str,
            _now: chrono::DateTime<Utc>,
        ) -> Result<(), StorageError> {
            Ok(())
        }

        async fn reset_failed(&self, _now: chrono::DateTime<Utc>) -> Result<u64, StorageError> {
            Ok(0)
        }

        async fn status(&self) -> Result<AnalysisQueueStatus, StorageError> {
            Ok(AnalysisQueueStatus {
                total_count: 0,
                completed_count: 0,
                queued_count: 0,
                running_count: 0,
                failed_count: 0,
            })
        }

        async fn card_updates(
            &self,
            _item_ids: &[String],
        ) -> Result<Vec<AnalysisCardUpdate>, StorageError> {
            Ok(Vec::new())
        }
    }

    #[async_trait]
    impl AnalysisRepository for RecordingRepository {
        async fn get_ai_settings(&self) -> Result<Option<AiProviderSettings>, StorageError> {
            Ok(Some(AiProviderSettings {
                enabled: true,
                consent_granted: true,
                ..default_settings()
            }))
        }

        async fn save_ai_settings(
            &self,
            _settings: &AiProviderSettings,
            _now: chrono::DateTime<Utc>,
        ) -> Result<(), StorageError> {
            unreachable!("本测试不保存设置")
        }

        async fn list_analysis_candidates(
            &self,
            _limit: u32,
        ) -> Result<Vec<AnalysisCandidate>, StorageError> {
            unreachable!("本测试直接传入候选")
        }

        async fn get_analysis_candidate(
            &self,
            _item_id: &str,
        ) -> Result<AnalysisCandidate, StorageError> {
            unreachable!("本测试直接传入候选")
        }

        async fn start_analysis(&self, input: AnalysisStart<'_>) -> Result<String, StorageError> {
            self.starts
                .lock()
                .expect("记录锁应可用")
                .push(input.source_kind.to_owned());
            Ok(format!("analysis-{}", input.source_kind))
        }

        async fn complete_analysis(
            &self,
            input: AnalysisCompletion<'_>,
        ) -> Result<(), StorageError> {
            self.completions
                .lock()
                .expect("记录锁应可用")
                .push(input.short_summary.to_owned());
            Ok(())
        }

        async fn fail_analysis(
            &self,
            _analysis_id: &str,
            error_code: &str,
            _now: chrono::DateTime<Utc>,
        ) -> Result<(), StorageError> {
            self.failures
                .lock()
                .expect("记录锁应可用")
                .push(error_code.to_owned());
            Ok(())
        }
    }

    struct UnusedApiKeyStore;

    impl ApiKeyStore for UnusedApiKeyStore {
        fn load(&self) -> Result<Option<ApiKeySecret>, ApiKeyError> {
            Ok(None)
        }

        fn save(&self, _value: ApiKeySecret) -> Result<(), ApiKeyError> {
            unreachable!("本测试不保存 Key")
        }

        fn delete(&self) -> Result<(), ApiKeyError> {
            Ok(())
        }
    }

    struct FixedCredentials;

    impl CredentialStore for FixedCredentials {
        fn load(&self) -> Result<Option<BilibiliCredential>, CredentialError> {
            Ok(Some(BilibiliCredential::new(
                "SESSDATA=test-only".to_owned(),
                None,
            )))
        }

        fn save(&self, _credential: &BilibiliCredential) -> Result<(), CredentialError> {
            unreachable!("本测试不保存登录信息")
        }

        fn delete(&self) -> Result<(), CredentialError> {
            Ok(())
        }
    }

    struct WrongSubtitleGateway;

    #[async_trait]
    impl BilibiliGateway for WrongSubtitleGateway {
        async fn generate_qr_login(&self) -> Result<QrLoginSession, GatewayError> {
            unreachable!("本测试不登录")
        }

        async fn poll_qr_login(&self, _key: &str) -> Result<QrPollStatus, GatewayError> {
            unreachable!("本测试不登录")
        }

        async fn authenticated_user(
            &self,
            _credential: &BilibiliCredential,
        ) -> Result<AuthenticatedUser, GatewayError> {
            unreachable!("本测试不检查账号")
        }

        async fn watch_later(
            &self,
            _credential: &BilibiliCredential,
        ) -> Result<Vec<ImportedContent>, GatewayError> {
            unreachable!("本测试不同步")
        }

        async fn favourite_folders(
            &self,
            _credential: &BilibiliCredential,
            _user_id: &str,
        ) -> Result<Vec<FavouriteFolder>, GatewayError> {
            unreachable!("本测试不同步")
        }

        async fn favourite_items(
            &self,
            _credential: &BilibiliCredential,
            _folder_id: &str,
        ) -> Result<Vec<ImportedContent>, GatewayError> {
            unreachable!("本测试不同步")
        }

        async fn viewing_history(
            &self,
            _credential: &BilibiliCredential,
        ) -> Result<Vec<ViewingProgress>, GatewayError> {
            unreachable!("本测试不同步")
        }

        async fn video_detail(
            &self,
            _credential: &BilibiliCredential,
            _bvid: &str,
        ) -> Result<RemoteVideoDetail, GatewayError> {
            Ok(RemoteVideoDetail { cid: 42, up_mid: 7 })
        }

        async fn subtitle(
            &self,
            _credential: &BilibiliCredential,
            _bvid: &str,
            _cid: i64,
        ) -> Result<Option<SubtitleDocument>, GatewayError> {
            Ok(Some(SubtitleDocument {
                text: "开头误含王者荣耀，但正文完全属于另一刑事案件的错误字幕".to_owned(),
                is_ai: false,
            }))
        }

        async fn ai_conclusion(
            &self,
            _credential: &BilibiliCredential,
            _bvid: &str,
            _cid: i64,
            _up_mid: i64,
        ) -> Result<AiConclusion, GatewayError> {
            unreachable!("已有字幕时不应调用站内总结")
        }
    }

    struct MismatchThenMetadataProvider;

    #[async_trait]
    impl AnalysisProvider for MismatchThenMetadataProvider {
        async fn analyze(&self, input: &AnalysisInput) -> Result<AnalysisOutput, ProviderError> {
            if input.source_kind.contains("字幕") {
                return Ok(AnalysisOutput::SourceMismatch);
            }
            Ok(AnalysisOutput::Complete(CompletedAnalysis {
                short_summary: "基于当前视频简介的安全摘要".to_owned(),
                overview: "只使用当前视频自己的元数据。".to_owned(),
                key_points: vec![
                    "要点一".to_owned(),
                    "要点二".to_owned(),
                    "要点三".to_owned(),
                ],
                worth_watching: "适合确认视频主题。".to_owned(),
                tags: vec!["王者荣耀".to_owned(), "角色手书".to_owned()],
            }))
        }
    }

    fn candidate(description: &str) -> AnalysisCandidate {
        AnalysisCandidate {
            item_id: "entry-1".to_owned(),
            video_id: "video-1".to_owned(),
            platform: ContentPlatform::Bilibili,
            external_id: "BV1Test".to_owned(),
            title: "标题".to_owned(),
            creator: "UP 主".to_owned(),
            description: description.to_owned(),
            platform_tags: vec!["AI".to_owned()],
            current_source_hash: None,
            current_provider: None,
            current_model: None,
            current_quality: None,
        }
    }

    #[test]
    fn source_hash_is_stable_and_changes_with_source() {
        let source_a = AnalysisSource {
            kind: "metadata",
            label: "元数据",
            text: metadata_text(&candidate("简介 A")),
            quality: AnalysisQuality::Limited,
            queued: false,
        };
        let source_b = AnalysisSource {
            text: metadata_text(&candidate("简介 B")),
            ..AnalysisSource {
                kind: "metadata",
                label: "元数据",
                text: String::new(),
                quality: AnalysisQuality::Limited,
                queued: false,
            }
        };
        let first = source_hash(&candidate("简介 A"), &source_a);
        assert_eq!(first, source_hash(&candidate("简介 A"), &source_a));
        assert_ne!(first, source_hash(&candidate("简介 B"), &source_b));
    }

    #[test]
    fn cloud_settings_require_https_without_embedded_credentials() {
        assert!(validate_settings("https://api.deepseek.com", "deepseek-v4-flash").is_ok());
        assert!(validate_settings("http://api.deepseek.com", "deepseek-v4-flash").is_err());
        assert!(validate_settings("https://user:pass@example.com", "model").is_err());
    }

    #[test]
    fn local_source_guard_rejects_an_unrelated_case_subtitle() {
        let hand_drawn = AnalysisCandidate {
            title: "【王者荣耀/双元流】我即我们".to_owned(),
            description: "王者荣耀元流之子同人创作，展示角色绘画过程。".to_owned(),
            platform_tags: vec!["王者荣耀".to_owned(), "角色手书".to_owned()],
            ..candidate("")
        };

        assert!(!source_matches_candidate(
            &hand_drawn,
            "视频讨论东京世田谷灭门案、现场物证和凶手动机。"
        ));
        assert!(source_matches_candidate(
            &hand_drawn,
            "这是王者荣耀元流之子的角色手书和绘画展示。"
        ));
    }

    #[tokio::test]
    async fn mismatched_subtitle_falls_back_to_current_video_metadata() {
        let repository = Arc::new(RecordingRepository::default());
        let service = AnalysisService::new(
            repository.clone(),
            Arc::new(UnusedJobRepository),
            Arc::new(UnusedApiKeyStore),
            Arc::new(WrongSubtitleGateway),
            Arc::new(FixedCredentials),
        );
        let result = service
            .run_batch(
                &AiProviderSettings {
                    provider: "test".to_owned(),
                    base_url: "https://example.com".to_owned(),
                    model: "test".to_owned(),
                    secret_ref: "test".to_owned(),
                    enabled: true,
                    consent_granted: true,
                },
                &MismatchThenMetadataProvider,
                vec![candidate("王者荣耀角色手书")],
                1,
                0,
            )
            .await
            .expect("来源冲突应安全回退");

        assert_eq!(result.analyzed_count, 1);
        assert_eq!(result.failed_count, 0);
        assert_eq!(
            repository.starts.lock().expect("记录锁应可用").as_slice(),
            ["subtitle", "metadata"]
        );
        assert_eq!(
            repository.failures.lock().expect("记录锁应可用").as_slice(),
            ["source_mismatch"]
        );
        assert_eq!(
            repository
                .completions
                .lock()
                .expect("记录锁应可用")
                .as_slice(),
            ["基于当前视频简介的安全摘要"]
        );
    }

    #[derive(Default)]
    struct BlockingProvider {
        calls: std::sync::atomic::AtomicUsize,
        entered: Notify,
        release: Notify,
    }

    #[async_trait]
    impl AnalysisProvider for BlockingProvider {
        async fn analyze(&self, input: &AnalysisInput) -> Result<AnalysisOutput, ProviderError> {
            assert!(input.metadata_only);
            self.calls.fetch_add(1, Ordering::Relaxed);
            self.entered.notify_one();
            self.release.notified().await;
            Ok(AnalysisOutput::Complete(CompletedAnalysis {
                short_summary: "来自标题的线索".to_owned(),
                overview: "不应保存为系统概述".to_owned(),
                key_points: vec!["不应出现".to_owned()],
                worth_watching: "不应出现".to_owned(),
                tags: vec!["试用".to_owned()],
            }))
        }
    }

    #[tokio::test]
    async fn revocation_waits_for_started_request_then_blocks_remaining_batch_and_persists() {
        use crate::{
            domain::{SourceSnapshot, SourceType},
            storage::{Database, LibraryRepository, SyncRepository},
        };
        use std::{
            future::{Future, poll_fn},
            task::Poll,
        };

        let path = std::env::temp_dir().join(format!("weijin-consent-{}.db", uuid::Uuid::new_v4()));
        let database = Database::connect(&path).await.unwrap();
        let keys = Arc::new(crate::ai::MemoryApiKeyStore::default());
        let repo = database.analysis_repository();
        let now = Utc::now();
        database
            .repository()
            .reconcile_source_snapshot(SourceSnapshot {
                is_complete: true,
                platform: ContentPlatform::Zhihu,
                source_type: SourceType::Favourite,
                remote_source_id: "flow".to_owned(),
                source_name: "本地测试".to_owned(),
                observed_at: now,
                items: (1..=2)
                    .map(|n| ImportedContent {
                        platform: ContentPlatform::Zhihu,
                        external_id: format!("pilot:{n}"),
                        canonical_url: format!("https://www.zhihu.com/question/{n}"),
                        title: format!("用于测试撤回的标题 {n}"),
                        creator: "本地假数据".to_owned(),
                        cover_url: None,
                        duration_seconds: 0,
                        description: "只用于测试".to_owned(),
                        platform_tags: vec![],
                        saved_at: now,
                        progress_seconds: 0,
                        progress_ratio: 0.0,
                    })
                    .collect(),
            })
            .await
            .unwrap();
        let service = Arc::new(AnalysisService::new(
            Arc::new(repo.clone()),
            Arc::new(database.analysis_job_repository()),
            keys.clone(),
            Arc::new(WrongSubtitleGateway),
            Arc::new(FixedCredentials),
        ));
        let input = SaveCloudAiSettings {
            base_url: "https://example.invalid".to_owned(),
            model: "mock".to_owned(),
            api_key: Some("local-test-key".to_owned()),
            privacy_consent: true,
        };
        assert!(!service.settings().await.unwrap().consent_granted);
        assert!(service.save_cloud_settings(input).await.unwrap().enabled);
        let pause = service.set_cloud_mode(CloudAiAction::Pause).await.unwrap();
        assert!(!pause.enabled && pause.consent_granted);
        assert!(matches!(
            service.analyze_batch(2).await,
            Err(AnalysisServiceError::Paused)
        ));
        assert!(
            service
                .set_cloud_mode(CloudAiAction::Resume)
                .await
                .unwrap()
                .enabled
        );

        let candidates = repo.list_analysis_candidates(2).await.unwrap();
        let first_id = candidates[0].item_id.clone();
        let settings = service.active_settings().await.unwrap();
        let revision = service.policy_revision.load(Ordering::Relaxed);
        let provider = Arc::new(BlockingProvider::default());
        let task = tokio::spawn({
            let service = service.clone();
            let provider = provider.clone();
            async move {
                service
                    .run_batch(&settings, provider.as_ref(), candidates, 2, revision)
                    .await
            }
        });

        provider.entered.notified().await;
        let mut revoke = Box::pin(service.set_cloud_mode(CloudAiAction::Revoke));
        let polled = poll_fn(|context| Poll::Ready(revoke.as_mut().poll(context))).await;
        assert!(polled.is_pending(), "已发出的请求仍在进行");
        provider.release.notify_one();
        let result = revoke.await.unwrap();
        assert!(!result.enabled && !result.consent_granted && result.configured);
        assert!(matches!(
            task.await.unwrap(),
            Err(AnalysisServiceError::PrivacyConsentRequired)
        ));
        assert_eq!(provider.calls.load(Ordering::Relaxed), 1);
        let saved = database
            .repository()
            .get_recall_detail(&first_id)
            .await
            .unwrap();
        assert_eq!(saved.overview.as_deref(), Some("来自标题的线索"));
        assert!(saved.key_points.is_empty());

        drop(service);
        drop(repo);
        database.close().await;

        let reopened = Database::connect(&path).await.unwrap();
        let restored = AnalysisService::new(
            Arc::new(reopened.analysis_repository()),
            Arc::new(reopened.analysis_job_repository()),
            keys,
            Arc::new(WrongSubtitleGateway),
            Arc::new(FixedCredentials),
        );
        assert!(!restored.settings().await.unwrap().consent_granted);
        assert!(matches!(
            restored.set_cloud_mode(CloudAiAction::Resume).await,
            Err(AnalysisServiceError::PrivacyConsentRequired)
        ));
        drop(restored);
        reopened.close().await;
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn background_retry_uses_bounded_exponential_delay() {
        assert_eq!(background_retry_delay(1), Duration::seconds(30));
        assert_eq!(background_retry_delay(2), Duration::seconds(60));
        assert_eq!(background_retry_delay(99), Duration::seconds(960));
    }
}
