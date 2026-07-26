use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::{AnalysisQuality, ContentPlatform};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConsumptionState {
    Pending,
    Mastered,
    Outdated,
    NotInterested,
}

impl ConsumptionState {
    pub fn as_db_value(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Mastered => "mastered",
            Self::Outdated => "outdated",
            Self::NotInterested => "not_interested",
        }
    }

    pub fn from_db_value(value: &str) -> Result<Self, TransitionError> {
        match value {
            "pending" => Ok(Self::Pending),
            "mastered" => Ok(Self::Mastered),
            "outdated" => Ok(Self::Outdated),
            "not_interested" => Ok(Self::NotInterested),
            other => Err(TransitionError::UnknownState(other.to_owned())),
        }
    }

    pub fn is_terminal(self) -> bool {
        !matches!(self, Self::Pending)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FeedbackAction {
    Mastered,
    Later,
    Outdated,
    NotInterested,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NegativeFeedbackReason {
    ItemOnly,
    Topic,
    Format,
    Creator,
}

impl NegativeFeedbackReason {
    pub fn as_db_value(self) -> &'static str {
        match self {
            Self::ItemOnly => "item_only",
            Self::Topic => "topic",
            Self::Format => "format",
            Self::Creator => "creator",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct FeedbackSignal {
    pub dimension: super::InterestDimension,
    pub value: String,
    pub weight: f64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeedbackMutation {
    pub event_id: String,
    pub item_id: String,
    pub state: ConsumptionState,
    pub deferred_until: Option<DateTime<Utc>>,
}

impl FeedbackAction {
    pub fn as_db_value(self) -> &'static str {
        match self {
            Self::Mastered => "mastered",
            Self::Later => "later",
            Self::Outdated => "outdated",
            Self::NotInterested => "not_interested",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeedbackOutcome {
    pub state: ConsumptionState,
    pub deferred_until: Option<DateTime<Utc>>,
}

#[derive(Debug, Error)]
pub enum TransitionError {
    #[error("当前内容已经进入终止状态")]
    TerminalState,
    #[error("以后再看仅支持延期 1、3 或 7 天")]
    InvalidDeferral,
    #[error("数据库包含未知消费状态: {0}")]
    UnknownState(String),
    #[error("只有“不感兴趣”可以选择具体原因")]
    InvalidFeedbackReason,
    #[error("只能撤销该内容最近一次尚未撤销的反馈")]
    FeedbackNotLatest,
    #[error("这条反馈已经撤销")]
    FeedbackAlreadyReverted,
}

pub fn validate_feedback_reason(
    action: FeedbackAction,
    reason: Option<NegativeFeedbackReason>,
) -> Result<NegativeFeedbackReason, TransitionError> {
    match (action, reason) {
        (FeedbackAction::NotInterested, Some(reason)) => Ok(reason),
        (FeedbackAction::NotInterested, None) => Ok(NegativeFeedbackReason::ItemOnly),
        (_, None) => Ok(NegativeFeedbackReason::ItemOnly),
        (_, Some(_)) => Err(TransitionError::InvalidFeedbackReason),
    }
}

pub fn feedback_signals(
    reason: NegativeFeedbackReason,
    title: &str,
    creator: &str,
    tags: &[String],
) -> Vec<FeedbackSignal> {
    match reason {
        NegativeFeedbackReason::ItemOnly => Vec::new(),
        NegativeFeedbackReason::Creator => {
            let value = creator.trim();
            if value.is_empty() {
                Vec::new()
            } else {
                vec![FeedbackSignal {
                    dimension: super::InterestDimension::Creator,
                    value: value.to_owned(),
                    weight: 1.0,
                }]
            }
        }
        NegativeFeedbackReason::Format => infer_content_format(title, tags)
            .map(|value| {
                vec![FeedbackSignal {
                    dimension: super::InterestDimension::Format,
                    value,
                    weight: 1.0,
                }]
            })
            .unwrap_or_default(),
        NegativeFeedbackReason::Topic => effective_topic_tags(tags)
            .into_iter()
            .take(3)
            .map(|value| FeedbackSignal {
                dimension: super::InterestDimension::Topic,
                value,
                weight: 1.0,
            })
            .collect(),
    }
}

pub fn effective_topic_tags(tags: &[String]) -> Vec<String> {
    const GENERIC: [&str; 14] = [
        "收藏",
        "稍后再看",
        "b站",
        "B站",
        "哔哩哔哩",
        "知乎",
        "抖音",
        "小红书",
        "知乎收藏",
        "抖音收藏",
        "小红书收藏",
        "视频",
        "文章",
        "回答",
    ];
    const FORM_TAGS: [&str; 12] = [
        "手书",
        "动画",
        "MAD",
        "AMV",
        "教程",
        "攻略",
        "测评",
        "观点",
        "解读",
        "资讯",
        "新闻",
        "直播切片",
    ];

    let mut values = Vec::new();
    for tag in tags {
        let value = tag.trim();
        if value.is_empty()
            || GENERIC.iter().any(|candidate| candidate == &value)
            || FORM_TAGS.iter().any(|candidate| candidate == &value)
            || values.iter().any(|existing| existing == value)
        {
            continue;
        }
        values.push(value.to_owned());
    }
    values
}

pub fn infer_content_format(title: &str, tags: &[String]) -> Option<String> {
    let haystack = format!("{title} {}", tags.join(" "));
    let formats: [(&str, &[&str]); 6] = [
        ("手书", &["手书", "MAD", "AMV", "动画"]),
        ("教程攻略", &["教程", "攻略", "入门", "教学"]),
        ("测评", &["测评", "评测", "体验"]),
        ("观点解读", &["观点", "解读", "分析", "锐评"]),
        ("资讯", &["资讯", "新闻", "速报", "发布会"]),
        ("直播切片", &["直播切片", "录播", "切片"]),
    ];
    formats
        .into_iter()
        .find(|(_, keywords)| keywords.iter().any(|keyword| haystack.contains(keyword)))
        .map(|(format, _)| format.to_owned())
}

pub fn apply_feedback(
    current: ConsumptionState,
    action: FeedbackAction,
    now: DateTime<Utc>,
    defer_days: Option<u32>,
) -> Result<FeedbackOutcome, TransitionError> {
    if current.is_terminal() {
        return Err(TransitionError::TerminalState);
    }

    match action {
        FeedbackAction::Mastered => Ok(FeedbackOutcome {
            state: ConsumptionState::Mastered,
            deferred_until: None,
        }),
        FeedbackAction::Outdated => Ok(FeedbackOutcome {
            state: ConsumptionState::Outdated,
            deferred_until: None,
        }),
        FeedbackAction::NotInterested => Ok(FeedbackOutcome {
            state: ConsumptionState::NotInterested,
            deferred_until: None,
        }),
        FeedbackAction::Later => {
            let days = defer_days.unwrap_or(3);
            if !matches!(days, 1 | 3 | 7) {
                return Err(TransitionError::InvalidDeferral);
            }

            Ok(FeedbackOutcome {
                state: ConsumptionState::Pending,
                deferred_until: Some(now + Duration::days(i64::from(days))),
            })
        }
    }
}

#[derive(Debug, Clone)]
pub struct LibraryItem {
    pub id: String,
    pub platform: ContentPlatform,
    pub external_id: String,
    pub content_url: String,
    pub title: String,
    pub creator: String,
    pub cover_url: Option<String>,
    pub duration_seconds: i64,
    pub progress_ratio: f64,
    pub summary: Option<String>,
    pub tags: Vec<String>,
    pub sources: Vec<String>,
    pub last_saved_at: DateTime<Utc>,
    pub last_opened_at: Option<DateTime<Utc>>,
    pub exposure_count: u32,
    pub analysis_quality: AnalysisQuality,
}

#[cfg(test)]
mod tests {
    use chrono::{TimeZone, Utc};

    use super::*;

    fn now() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 7, 22, 10, 0, 0)
            .single()
            .expect("测试时间应当有效")
    }

    #[test]
    fn later_defers_without_becoming_terminal() {
        let outcome = apply_feedback(
            ConsumptionState::Pending,
            FeedbackAction::Later,
            now(),
            Some(3),
        )
        .expect("合法延期应成功");

        assert_eq!(outcome.state, ConsumptionState::Pending);
        assert_eq!(
            outcome.deferred_until,
            Some(now() + chrono::Duration::days(3))
        );
    }

    #[test]
    fn terminal_state_cannot_be_overwritten() {
        let error = apply_feedback(
            ConsumptionState::Mastered,
            FeedbackAction::Later,
            now(),
            Some(3),
        )
        .expect_err("终止状态不应被覆盖");

        assert!(matches!(error, TransitionError::TerminalState));
    }

    #[test]
    fn later_rejects_unplanned_deferral() {
        let error = apply_feedback(
            ConsumptionState::Pending,
            FeedbackAction::Later,
            now(),
            Some(2),
        )
        .expect_err("未规划的延期间隔应失败");

        assert!(matches!(error, TransitionError::InvalidDeferral));
    }

    #[test]
    fn feedback_reason_is_only_valid_for_not_interested() {
        assert_eq!(
            validate_feedback_reason(
                FeedbackAction::NotInterested,
                Some(NegativeFeedbackReason::Format),
            )
            .expect("不感兴趣应接受原因"),
            NegativeFeedbackReason::Format
        );
        assert!(matches!(
            validate_feedback_reason(
                FeedbackAction::Mastered,
                Some(NegativeFeedbackReason::Topic)
            ),
            Err(TransitionError::InvalidFeedbackReason)
        ));
    }

    #[test]
    fn format_feedback_does_not_create_topic_signal() {
        let signals = feedback_signals(
            NegativeFeedbackReason::Format,
            "王者荣耀角色手书",
            "画师",
            &["王者荣耀".to_owned(), "手书".to_owned()],
        );

        assert_eq!(signals.len(), 1);
        assert_eq!(
            signals[0].dimension,
            super::super::InterestDimension::Format
        );
        assert_eq!(signals[0].value, "手书");
    }

    #[test]
    fn topic_feedback_excludes_platform_and_format_tags() {
        let signals = feedback_signals(
            NegativeFeedbackReason::Topic,
            "王者荣耀角色手书",
            "画师",
            &[
                "小红书收藏".to_owned(),
                "手书".to_owned(),
                "王者荣耀".to_owned(),
            ],
        );

        assert_eq!(signals.len(), 1);
        assert_eq!(signals[0].value, "王者荣耀");
    }
}
