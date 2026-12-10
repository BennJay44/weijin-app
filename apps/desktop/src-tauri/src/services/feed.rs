use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
    sync::Arc,
};

use chrono::{DateTime, Duration, Local, NaiveDate, Utc};
use thiserror::Error;
use uuid::Uuid;

use crate::{
    domain::{
        AnalysisQuality, CandidatePool, FeedView, FeedbackAction, FeedbackView, InterestDimension,
        InterestProfileSeed, InterestSignal, ItemOpenOrigin, LibraryFolderView, LibraryItem,
        LibraryPageView, LibraryQuery, NegativeFeedbackReason, RecallDetailView, RecallItemView,
        effective_topic_tags, infer_content_format,
    },
    storage::{LibraryRepository, StorageError},
};

const ALGORITHM_VERSION: &str = "recall-v3-local-learning";
const FEED_LIMIT: usize = 12;
const OLD_QUOTA: usize = 8;
const RECENT_QUOTA: usize = 3;
const EXPLORATION_QUOTA: usize = 1;
const RECENT_WINDOW_DAYS: i64 = 30;
const STRICT_EXPOSURE_COOLDOWN_DAYS: i64 = 5;
const RELAXED_EXPOSURE_COOLDOWN_DAYS: i64 = 1;

#[derive(Debug, Error)]
pub enum ServiceError {
    #[error("搜索条件无效，请缩短关键词或重试")]
    InvalidLibraryQuery,
    #[error("曝光记录参数无效")]
    InvalidVisibility,
    #[error(transparent)]
    Storage(#[from] StorageError),
}

pub struct FeedService {
    repository: Arc<dyn LibraryRepository>,
    batch_lock: tokio::sync::Mutex<()>,
}

impl FeedService {
    pub fn new(repository: Arc<dyn LibraryRepository>) -> Self {
        Self {
            repository,
            batch_lock: Default::default(),
        }
    }

    pub async fn search_library(
        &self,
        input: &LibraryQuery,
    ) -> Result<LibraryPageView, ServiceError> {
        let invalid_cursor = input.cursor.as_ref().is_some_and(|cursor| {
            cursor.item_id.is_empty()
                || cursor.item_id.len() > 256
                || cursor.saved_at.len() > 40
                || DateTime::parse_from_rfc3339(&cursor.saved_at).is_err()
        });
        let invalid_folder = input.folder.as_ref().is_some_and(|folder| {
            folder.remote_source_id.is_empty()
                || folder.remote_source_id.len() > 512
                || input
                    .platform
                    .is_some_and(|platform| platform != folder.platform)
        });
        if input.query.chars().count() > 200
            || input.query.contains('\0')
            || input.query.split_whitespace().count() > 12
            || invalid_cursor
            || invalid_folder
            || input
                .saved_within_days
                .is_some_and(|days| !(1..=3660).contains(&days))
        {
            return Err(ServiceError::InvalidLibraryQuery);
        }
        Ok(self.repository.search_library(input, Utc::now()).await?)
    }

    pub async fn list_library_folders(&self) -> Result<Vec<LibraryFolderView>, ServiceError> {
        Ok(self.repository.list_library_folders().await?)
    }

    pub async fn get_feed(&self) -> Result<FeedView, ServiceError> {
        let now = Utc::now();
        self.get_feed_for_day(now.with_timezone(&Local).date_naive(), now, false)
            .await
    }

    pub async fn rotate_feed(&self) -> Result<FeedView, ServiceError> {
        let now = Utc::now();
        self.get_feed_for_day(now.with_timezone(&Local).date_naive(), now, true)
            .await
    }

    async fn get_feed_for_day(
        &self,
        day: NaiveDate,
        now: DateTime<Utc>,
        replace: bool,
    ) -> Result<FeedView, ServiceError> {
        let _guard = self.batch_lock.lock().await;
        let current = self.repository.load_daily_feed(day, now).await?;
        if !replace && let Some(current) = current {
            return Ok(current);
        }
        let (strict_candidates, seeds, signals) = tokio::try_join!(
            self.repository.list_eligible(
                now,
                Some(now - Duration::days(STRICT_EXPOSURE_COOLDOWN_DAYS)),
            ),
            self.repository
                .list_profile_seeds(now - Duration::days(RECENT_WINDOW_DAYS)),
            self.repository.list_interest_signals(),
        )?;
        let profile = RecommendationProfile::build(&seeds, &signals, now);
        let mut selected = select_feed(strict_candidates, &profile, now);
        let limited_by_cooldown = selected.len() < FEED_LIMIT;

        if selected.len() < FEED_LIMIT {
            let relaxed_candidates = self
                .repository
                .list_eligible(
                    now,
                    Some(now - Duration::days(RELAXED_EXPOSURE_COOLDOWN_DAYS)),
                )
                .await?;
            fill_feed(&mut selected, relaxed_candidates, &profile, now);
        }
        if selected.len() < FEED_LIMIT {
            let fallback_candidates = self.repository.list_eligible(now, None).await?;
            fill_feed(&mut selected, fallback_candidates, &profile, now);
        }

        let views = selected
            .into_iter()
            .map(|item| to_view(item, &profile, now))
            .collect();
        let feed = FeedView {
            generation_id: Uuid::new_v4().to_string(),
            algorithm_version: ALGORITHM_VERSION.to_owned(),
            limited_by_cooldown,
            local_day: day,
            saved_batch: false,
            items: views,
        };
        if feed.items.is_empty() {
            return Ok(current.unwrap_or(feed));
        }

        self.repository
            .record_generation(&feed, now, replace)
            .await?;
        self.repository
            .load_daily_feed(day, now)
            .await?
            .ok_or_else(|| StorageError::NotFound.into())
    }

    pub async fn record_visibility(
        &self,
        generation_id: &str,
        item_ids: &[String],
    ) -> Result<(), ServiceError> {
        if generation_id.is_empty()
            || generation_id.len() > 128
            || item_ids.len() > FEED_LIMIT
            || item_ids.iter().any(|id| id.is_empty() || id.len() > 256)
        {
            return Err(ServiceError::InvalidVisibility);
        }
        self.repository
            .record_visibility(generation_id, item_ids, Utc::now())
            .await?;
        Ok(())
    }

    pub async fn get_detail(&self, item_id: &str) -> Result<RecallDetailView, ServiceError> {
        Ok(self.repository.get_recall_detail(item_id).await?)
    }

    pub async fn submit_feedback(
        &self,
        item_id: &str,
        action: FeedbackAction,
        defer_days: Option<u32>,
        reason: Option<NegativeFeedbackReason>,
        generation_id: Option<&str>,
    ) -> Result<FeedbackView, ServiceError> {
        let mutation = self
            .repository
            .apply_feedback(
                item_id,
                action,
                defer_days,
                reason,
                Utc::now(),
                generation_id,
            )
            .await?;

        Ok(FeedbackView {
            event_id: mutation.event_id,
            item_id: mutation.item_id,
            state: mutation.state,
            deferred_until: mutation.deferred_until.map(|value| value.to_rfc3339()),
        })
    }

    pub async fn undo_feedback(&self, event_id: &str) -> Result<FeedbackView, ServiceError> {
        let mutation = self.repository.undo_feedback(event_id, Utc::now()).await?;
        Ok(FeedbackView {
            event_id: mutation.event_id,
            item_id: mutation.item_id,
            state: mutation.state,
            deferred_until: mutation.deferred_until.map(|value| value.to_rfc3339()),
        })
    }

    pub async fn record_open(
        &self,
        item_id: &str,
        origin: ItemOpenOrigin<'_>,
    ) -> Result<(), ServiceError> {
        self.repository
            .record_open(item_id, Utc::now(), origin)
            .await?;
        Ok(())
    }
}

#[derive(Default)]
struct RecommendationProfile {
    positive_topics: HashMap<String, f64>,
    negative: HashMap<(InterestDimension, String), f64>,
}

impl RecommendationProfile {
    fn build(
        seeds: &[InterestProfileSeed],
        signals: &[InterestSignal],
        now: DateTime<Utc>,
    ) -> Self {
        let mut profile = Self::default();
        for seed in seeds {
            let save_age = now.signed_duration_since(seed.saved_at).num_days().max(0) as f64;
            let save_weight = 0.6 * 0.5_f64.powf(save_age / 21.0);
            let open_weight = seed
                .last_opened_at
                .map(|opened_at| {
                    let age = now.signed_duration_since(opened_at).num_days().max(0) as f64;
                    let count = seed.recent_open_count.clamp(1, 3) as f64;
                    0.35 * count * 0.5_f64.powf(age / 21.0)
                })
                .unwrap_or(0.0);
            for tag in effective_topic_tags(&seed.tags) {
                *profile.positive_topics.entry(normalize(&tag)).or_default() +=
                    save_weight + open_weight;
            }
        }

        for signal in signals {
            profile.negative.insert(
                (signal.dimension, normalize(&signal.value)),
                progressive_penalty(signal.occurrences),
            );
        }
        profile
    }

    fn best_positive_topic(&self, item: &LibraryItem) -> Option<(String, f64)> {
        effective_topic_tags(&item.tags)
            .into_iter()
            .filter_map(|tag| {
                self.positive_topics
                    .get(&normalize(&tag))
                    .copied()
                    .map(|weight| (tag, weight))
            })
            .max_by(|left, right| left.1.partial_cmp(&right.1).unwrap_or(Ordering::Equal))
    }

    fn negative_penalty(&self, item: &LibraryItem) -> f64 {
        let topic_penalty: f64 = effective_topic_tags(&item.tags)
            .into_iter()
            .filter_map(|tag| {
                self.negative
                    .get(&(InterestDimension::Topic, normalize(&tag)))
            })
            .copied()
            .sum();
        let format_penalty = infer_content_format(&item.title, &item.tags)
            .and_then(|value| {
                self.negative
                    .get(&(InterestDimension::Format, normalize(&value)))
            })
            .copied()
            .unwrap_or(0.0);
        let creator_penalty = self
            .negative
            .get(&(InterestDimension::Creator, normalize(&item.creator)))
            .copied()
            .unwrap_or(0.0);
        (topic_penalty + format_penalty + creator_penalty).min(0.85)
    }
}

#[derive(Clone)]
struct ScoredItem {
    item: LibraryItem,
    pool: CandidatePool,
    score: f64,
}

fn select_feed(
    items: Vec<LibraryItem>,
    profile: &RecommendationProfile,
    now: DateTime<Utc>,
) -> Vec<ScoredItem> {
    let mut old = Vec::new();
    let mut recent = Vec::new();
    for item in items.into_iter().filter(|item| item.progress_ratio < 0.9) {
        let age = now.signed_duration_since(item.last_saved_at);
        let pool = if age <= Duration::days(RECENT_WINDOW_DAYS) {
            CandidatePool::RecentSave
        } else {
            CandidatePool::OldRediscovery
        };
        let scored = ScoredItem {
            score: score_item(&item, profile, now),
            item,
            pool,
        };
        match pool {
            CandidatePool::RecentSave => recent.push(scored),
            CandidatePool::OldRediscovery | CandidatePool::Exploration => old.push(scored),
        }
    }

    sort_scored(&mut old);
    sort_scored(&mut recent);
    let mut old_selected = Vec::new();
    let mut recent_selected = Vec::new();
    select_diverse(&mut old, OLD_QUOTA, &mut old_selected, &[]);
    select_diverse(
        &mut recent,
        RECENT_QUOTA,
        &mut recent_selected,
        &old_selected,
    );

    let mut already_selected = old_selected.clone();
    already_selected.extend(recent_selected.iter().cloned());
    let exploration = select_exploration(&mut old, &already_selected)
        .into_iter()
        .take(EXPLORATION_QUOTA)
        .collect::<Vec<_>>();

    let mut selected = interleave(old_selected, recent_selected, exploration);
    if selected.len() < FEED_LIMIT {
        let mut remaining = Vec::new();
        remaining.append(&mut old);
        remaining.append(&mut recent);
        if !remaining.is_empty() {
            sort_scored(&mut remaining);
            let mut fill = Vec::new();
            select_diverse(
                &mut remaining,
                FEED_LIMIT - selected.len(),
                &mut fill,
                &selected,
            );
            selected.extend(fill);
        }
    }
    selected.truncate(FEED_LIMIT);
    selected
}

fn fill_feed(
    selected: &mut Vec<ScoredItem>,
    candidates: Vec<LibraryItem>,
    profile: &RecommendationProfile,
    now: DateTime<Utc>,
) {
    if selected.len() >= FEED_LIMIT {
        return;
    }
    let selected_ids: HashSet<_> = selected.iter().map(|item| item.item.id.as_str()).collect();
    let candidates = candidates
        .into_iter()
        .filter(|item| !selected_ids.contains(item.id.as_str()))
        .collect();
    let remaining = FEED_LIMIT - selected.len();
    selected.extend(
        select_feed(candidates, profile, now)
            .into_iter()
            .take(remaining),
    );
}

fn select_diverse(
    candidates: &mut Vec<ScoredItem>,
    limit: usize,
    selected: &mut Vec<ScoredItem>,
    prior: &[ScoredItem],
) {
    while selected.len() < limit && !candidates.is_empty() {
        let mut context = prior.to_vec();
        context.extend(selected.iter().cloned());
        let position = candidates
            .iter()
            .enumerate()
            .max_by(|(_, left), (_, right)| {
                adjusted_score(left, &context)
                    .partial_cmp(&adjusted_score(right, &context))
                    .unwrap_or(Ordering::Equal)
                    .then_with(|| right.item.id.cmp(&left.item.id))
            })
            .map(|(position, _)| position)
            .unwrap_or(0);
        selected.push(candidates.remove(position));
    }
}

fn select_exploration(
    candidates: &mut Vec<ScoredItem>,
    selected: &[ScoredItem],
) -> Vec<ScoredItem> {
    if candidates.is_empty() {
        return Vec::new();
    }
    let position = candidates
        .iter()
        .enumerate()
        .max_by(|(_, left), (_, right)| {
            exploration_score(left, selected)
                .partial_cmp(&exploration_score(right, selected))
                .unwrap_or(Ordering::Equal)
                .then_with(|| right.item.id.cmp(&left.item.id))
        })
        .map(|(position, _)| position)
        .unwrap_or(0);
    let mut item = candidates.remove(position);
    item.pool = CandidatePool::Exploration;
    vec![item]
}

fn interleave(
    old: Vec<ScoredItem>,
    recent: Vec<ScoredItem>,
    exploration: Vec<ScoredItem>,
) -> Vec<ScoredItem> {
    let mut old = old.into_iter();
    let mut recent = recent.into_iter();
    let mut exploration = exploration.into_iter();
    let mut result = Vec::with_capacity(FEED_LIMIT);
    let pattern = ["old", "recent", "old", "explore", "old", "recent", "old"];
    loop {
        let before = result.len();
        for kind in pattern {
            let item = match kind {
                "recent" => recent.next(),
                "explore" => exploration.next(),
                _ => old.next(),
            };
            if let Some(item) = item {
                result.push(item);
            }
        }
        if result.len() == before {
            break;
        }
    }
    result
}

fn sort_scored(items: &mut [ScoredItem]) {
    items.sort_by(|left, right| {
        right
            .score
            .partial_cmp(&left.score)
            .unwrap_or(Ordering::Equal)
            .then_with(|| right.item.last_saved_at.cmp(&left.item.last_saved_at))
            .then_with(|| left.item.id.cmp(&right.item.id))
    });
}

fn adjusted_score(candidate: &ScoredItem, selected: &[ScoredItem]) -> f64 {
    let same_creator = selected
        .iter()
        .any(|item| normalize(&item.item.creator) == normalize(&candidate.item.creator));
    let candidate_tags: HashSet<_> = effective_topic_tags(&candidate.item.tags)
        .into_iter()
        .map(|tag| normalize(&tag))
        .collect();
    let shared_topic = selected.iter().any(|item| {
        effective_topic_tags(&item.item.tags)
            .into_iter()
            .map(|tag| normalize(&tag))
            .any(|tag| candidate_tags.contains(&tag))
    });
    let new_platform = !selected
        .iter()
        .any(|item| item.item.platform == candidate.item.platform);
    candidate.score - if same_creator { 0.18 } else { 0.0 } - if shared_topic { 0.12 } else { 0.0 }
        + if new_platform { 0.08 } else { 0.0 }
}

fn exploration_score(candidate: &ScoredItem, selected: &[ScoredItem]) -> f64 {
    let diversity = adjusted_score(candidate, selected) - candidate.score;
    candidate.score * 0.35 + diversity + 0.2
}

fn score_item(item: &LibraryItem, profile: &RecommendationProfile, now: DateTime<Utc>) -> f64 {
    let affinity = profile
        .best_positive_topic(item)
        .map(|(_, weight)| weight.min(1.0))
        .unwrap_or(0.0);
    let intent = if item
        .sources
        .iter()
        .any(|source| source.starts_with("watch_later::"))
    {
        1.0
    } else {
        0.7
    };
    let incomplete = 1.0 - item.progress_ratio.clamp(0.0, 1.0);
    let age_days = now
        .signed_duration_since(item.last_saved_at)
        .num_days()
        .max(0) as f64;
    let rediscovery = (age_days / 365.0).min(1.0);
    let analysis = match item.analysis_quality {
        AnalysisQuality::Full => 1.0,
        AnalysisQuality::Limited => 0.7,
        AnalysisQuality::Pending => 0.35,
    };
    let fatigue = (f64::from(item.exposure_count.min(10)) / 10.0) * 0.10;

    0.35 * affinity
        + 0.20 * intent
        + 0.15 * incomplete
        + 0.15 * rediscovery
        + 0.10 * analysis
        + 0.05
        - profile.negative_penalty(item)
        - fatigue
}

fn progressive_penalty(occurrences: u32) -> f64 {
    match occurrences {
        0 => 0.0,
        1 => 0.20,
        2 => 0.32,
        _ => 0.44,
    }
}

fn normalize(value: &str) -> String {
    value.trim().to_lowercase()
}

fn to_view(
    scored: ScoredItem,
    profile: &RecommendationProfile,
    now: DateTime<Utc>,
) -> RecallItemView {
    let reason = reason_for(&scored.item, scored.pool, profile, now);
    RecallItemView::from_library_item(scored.item, scored.pool, reason, false)
}

fn reason_for(
    item: &LibraryItem,
    pool: CandidatePool,
    profile: &RecommendationProfile,
    now: DateTime<Utc>,
) -> String {
    if pool == CandidatePool::Exploration {
        return "从你的旧收藏中换一个不同方向".to_owned();
    }
    if let Some((topic, weight)) = profile.best_positive_topic(item)
        && weight >= 0.12
    {
        return format!("与你最近关注的「{topic}」相关");
    }
    let is_watch_later = item
        .sources
        .iter()
        .any(|source| source.starts_with("watch_later::"));
    if is_watch_later && item.progress_ratio > 0.0 {
        return format!(
            "上次看到 {}%，适合继续看完",
            (item.progress_ratio * 100.0).round()
        );
    }
    if is_watch_later {
        return "稍后再看中还没有开始".to_owned();
    }
    if pool == CandidatePool::RecentSave {
        return "最近刚收藏，趁兴趣还在时打开".to_owned();
    }
    let days = now
        .signed_duration_since(item.last_saved_at)
        .num_days()
        .max(0);
    if item.last_opened_at.is_none() {
        format!("收藏了 {days} 天，但一直没有打开")
    } else {
        format!("已经 {days} 天，值得重新回顾")
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::{
        domain::{ContentPlatform, ImportedContent, SourceSnapshot, SourceType, ViewingProgress},
        storage::{Database, SyncRepository},
    };

    #[tokio::test]
    async fn fixture_feed_uses_v3_pools_and_limit() {
        let database = Database::in_memory().await.expect("应创建测试数据库");
        database.seed_demo_data().await.expect("应导入演示数据");
        let service = FeedService::new(Arc::new(database.repository()));

        let feed = service.get_feed().await.expect("应生成推荐动态");
        assert_eq!(feed.algorithm_version, ALGORITHM_VERSION);
        assert!(feed.items.len() <= FEED_LIMIT);
        assert!(feed.items.iter().all(|item| !item.reason.is_empty()));
        assert!(
            feed.items
                .iter()
                .any(|item| item.pool == CandidatePool::RecentSave)
        );
        assert!(feed.items.iter().any(|item| matches!(
            item.pool,
            CandidatePool::OldRediscovery | CandidatePool::Exploration
        )));
    }

    #[tokio::test]
    async fn exhausted_five_day_pool_falls_back_instead_of_returning_empty() {
        let database = Database::in_memory().await.expect("应创建测试数据库");
        database.seed_demo_data().await.expect("应导入演示数据");
        let service = FeedService::new(Arc::new(database.repository()));

        let first = service.get_feed().await.expect("第一批应生成");
        let ids: Vec<_> = first.items.iter().map(|item| item.id.clone()).collect();
        service
            .record_visibility(&first.generation_id, &ids)
            .await
            .unwrap();
        let second = service.rotate_feed().await.expect("第二批应生成");
        assert!(!first.items.is_empty());
        assert_eq!(second.items.len(), first.items.len());
        assert!(second.limited_by_cooldown);
    }

    #[tokio::test]
    async fn cooldown_fallback_keeps_core_eligibility_filters() {
        let database = Database::in_memory().await.expect("应创建测试数据库");
        database.seed_demo_data().await.expect("应导入演示数据");
        let repository = database.repository();
        let service = FeedService::new(Arc::new(repository.clone()));
        let initial = service.get_feed().await.expect("第一批应生成");
        let ids: Vec<_> = initial.items.iter().map(|item| item.id.clone()).collect();
        service
            .record_visibility(&initial.generation_id, &ids)
            .await
            .unwrap();

        repository
            .apply_feedback(
                "entry-favourite",
                FeedbackAction::Mastered,
                None,
                None,
                Utc::now(),
                None,
            )
            .await
            .expect("应模拟已掌握");
        repository
            .record_open("entry-watch-later", Utc::now(), ItemOpenOrigin::Library)
            .await
            .expect("应模拟近期打开");
        repository
            .update_viewing_progress(
                vec![ViewingProgress {
                    bvid: "BV1RecallNEW4".to_owned(),
                    progress_seconds: 646,
                    progress_ratio: 0.95,
                }],
                Utc::now(),
            )
            .await
            .expect("应模拟接近看完");

        let fallback = service.rotate_feed().await.expect("冷却耗尽后仍应回退");
        assert!(fallback.limited_by_cooldown);
        assert_eq!(fallback.items.len(), 1);
        assert_eq!(fallback.items[0].id, "entry-old-interest");
    }

    #[tokio::test]
    async fn daily_batch_survives_reopen_rotation_and_local_day_change() {
        let path = std::env::temp_dir().join(format!("weijin-daily-{}.db", Uuid::new_v4()));
        let now = Utc::now();
        let day = now.date_naive();
        let database = Database::connect(&path).await.unwrap();
        database.seed_demo_data().await.unwrap();
        let service = FeedService::new(Arc::new(database.repository()));
        let first = service.get_feed_for_day(day, now, false).await.unwrap();
        assert!(first.saved_batch);
        let ordered_ids =
            |feed: &FeedView| feed.items.iter().map(|i| i.id.clone()).collect::<Vec<_>>();
        drop(service);
        database.close().await;

        let database = Database::connect(&path).await.unwrap();
        let service = FeedService::new(Arc::new(database.repository()));
        let resumed = service.get_feed_for_day(day, now, false).await.unwrap();
        assert_eq!(resumed.generation_id, first.generation_id);
        assert_eq!(ordered_ids(&resumed), ordered_ids(&first));

        let replaced = service.get_feed_for_day(day, now, true).await.unwrap();
        assert_ne!(replaced.generation_id, first.generation_id);
        let resumed = service.get_feed_for_day(day, now, false).await.unwrap();
        assert_eq!(resumed.generation_id, replaced.generation_id);

        let tomorrow = day.succ_opt().unwrap();
        let next_day = service
            .get_feed_for_day(tomorrow, now + Duration::days(1), false)
            .await
            .unwrap();
        assert_eq!(next_day.local_day, tomorrow);
        assert_ne!(next_day.generation_id, replaced.generation_id);
        drop(service);
        database.close().await;
        std::fs::remove_file(path).unwrap();
    }

    #[tokio::test]
    async fn concurrent_first_load_publishes_one_batch_and_demo_replacement_can_refill_it() {
        let database = Database::in_memory().await.unwrap();
        database.seed_demo_data().await.unwrap();
        let repository = database.repository();
        let a = FeedService::new(Arc::new(repository.clone()));
        let b = FeedService::new(Arc::new(repository.clone()));
        let now = Utc::now();
        let day = now.date_naive();
        let (left, right) = tokio::try_join!(
            a.get_feed_for_day(day, now, false),
            b.get_feed_for_day(day, now, false),
        )
        .unwrap();
        assert_eq!(left.generation_id, right.generation_id);

        repository.remove_demo_data().await.unwrap();
        let empty = a.get_feed_for_day(day, now, false).await.unwrap();
        assert!(!empty.saved_batch && empty.items.is_empty());
        database.seed_demo_data().await.unwrap();
        let first_real_batch = a.get_feed_for_day(day, now, false).await.unwrap();
        assert!(first_real_batch.saved_batch);
        assert_ne!(first_real_batch.generation_id, left.generation_id);
    }

    #[test]
    fn negative_penalty_grows_but_is_capped() {
        assert_eq!(progressive_penalty(1), 0.20);
        assert_eq!(progressive_penalty(2), 0.32);
        assert_eq!(progressive_penalty(3), 0.44);
        assert_eq!(progressive_penalty(10), 0.44);
    }

    #[test]
    fn format_penalty_does_not_penalize_same_topic_guide() {
        let profile = RecommendationProfile::build(
            &[],
            &[InterestSignal {
                dimension: InterestDimension::Format,
                value: "手书".to_owned(),
                occurrences: 2,
            }],
            Utc::now(),
        );
        let hand_drawn = test_item("手书", &["王者荣耀", "手书"]);
        let guide = test_item("攻略", &["王者荣耀", "攻略"]);

        assert!(profile.negative_penalty(&hand_drawn) > 0.0);
        assert_eq!(profile.negative_penalty(&guide), 0.0);
    }

    #[tokio::test]
    async fn real_sized_library_is_capped_and_keeps_platform_diversity() {
        let database = Database::in_memory().await.expect("应创建测试数据库");
        let repository = database.repository();
        let now = Utc::now();
        for (platform, prefix, count) in [
            (ContentPlatform::Bilibili, "bili", 30),
            (ContentPlatform::Zhihu, "zhihu", 2),
            (ContentPlatform::Douyin, "douyin", 2),
            (ContentPlatform::Xiaohongshu, "xhs", 2),
        ] {
            let items = (0..count)
                .map(|index| ImportedContent {
                    platform,
                    external_id: format!("{prefix}-{index}"),
                    canonical_url: format!("https://example.invalid/{prefix}/{index}"),
                    title: format!("测试内容 {index}"),
                    creator: format!("作者 {}", index % 4),
                    cover_url: None,
                    duration_seconds: 600,
                    description: String::new(),
                    platform_tags: vec![format!("主题 {}", index % 6)],
                    saved_at: now - Duration::days(60 + index),
                    progress_seconds: 0,
                    progress_ratio: 0.0,
                })
                .collect();
            repository
                .reconcile_source_snapshot(SourceSnapshot {
                    is_complete: true,
                    platform,
                    source_type: SourceType::Favourite,
                    remote_source_id: format!("{prefix}-folder"),
                    source_name: format!("{prefix} 收藏"),
                    items,
                    observed_at: now,
                })
                .await
                .expect("收藏应导入");
        }

        let service = FeedService::new(Arc::new(repository));
        let feed = service.get_feed().await.expect("应生成混合动态");
        let visible: Vec<_> = feed.items.iter().map(|item| item.id.clone()).collect();
        service
            .record_visibility(&feed.generation_id, &visible)
            .await
            .unwrap();
        let next_feed = service.rotate_feed().await.expect("应生成第二批动态");
        let first_ids: HashSet<_> = feed.items.iter().map(|item| &item.id).collect();

        assert_eq!(feed.items.len(), FEED_LIMIT);
        let platforms: HashSet<_> = feed
            .items
            .iter()
            .map(|item| item.platform.as_db_value())
            .collect();
        assert!(platforms.len() >= 2);
        assert_eq!(next_feed.items.len(), FEED_LIMIT);
        assert!(!next_feed.limited_by_cooldown);
        assert!(
            next_feed
                .items
                .iter()
                .all(|item| !first_ids.contains(&item.id))
        );
    }

    #[tokio::test]
    async fn full_candidate_set_uses_eight_three_one_mix() {
        let database = Database::in_memory().await.expect("应创建测试数据库");
        let repository = database.repository();
        let now = Utc::now();
        let items = (0..30)
            .map(|index| ImportedContent {
                platform: ContentPlatform::Bilibili,
                external_id: format!("mix-{index}"),
                canonical_url: format!("https://www.bilibili.com/video/mix-{index}"),
                title: format!("混排测试 {index}"),
                creator: format!("作者 {}", index % 8),
                cover_url: None,
                duration_seconds: 600,
                description: String::new(),
                platform_tags: vec![format!("主题 {}", index % 10)],
                saved_at: if index < 10 {
                    now - Duration::days(i64::from(index) + 1)
                } else {
                    now - Duration::days(i64::from(index) + 40)
                },
                progress_seconds: 0,
                progress_ratio: 0.0,
            })
            .collect();
        repository
            .reconcile_source_snapshot(SourceSnapshot {
                is_complete: true,
                platform: ContentPlatform::Bilibili,
                source_type: SourceType::Favourite,
                remote_source_id: "mix-folder".to_owned(),
                source_name: "混排收藏".to_owned(),
                items,
                observed_at: now,
            })
            .await
            .expect("内容应导入");

        let feed = FeedService::new(Arc::new(repository))
            .get_feed()
            .await
            .expect("应生成推荐动态");
        let old_count = feed
            .items
            .iter()
            .filter(|item| item.pool == CandidatePool::OldRediscovery)
            .count();
        let recent_count = feed
            .items
            .iter()
            .filter(|item| item.pool == CandidatePool::RecentSave)
            .count();
        let exploration_count = feed
            .items
            .iter()
            .filter(|item| item.pool == CandidatePool::Exploration)
            .count();

        assert_eq!((old_count, recent_count, exploration_count), (8, 3, 1));
    }

    fn test_item(title: &str, tags: &[&str]) -> LibraryItem {
        LibraryItem {
            id: title.to_owned(),
            platform: ContentPlatform::Bilibili,
            external_id: title.to_owned(),
            content_url: "https://www.bilibili.com/video/test".to_owned(),
            title: title.to_owned(),
            creator: "作者".to_owned(),
            cover_url: None,
            duration_seconds: 60,
            progress_ratio: 0.0,
            summary: None,
            tags: tags.iter().map(|value| (*value).to_owned()).collect(),
            sources: vec!["favourite::收藏夹".to_owned()],
            last_saved_at: Utc::now() - Duration::days(90),
            last_opened_at: None,
            exposure_count: 0,
            analysis_quality: AnalysisQuality::Pending,
        }
    }
}
