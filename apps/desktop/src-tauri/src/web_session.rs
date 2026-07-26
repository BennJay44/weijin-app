use std::{fmt, path::PathBuf};

#[cfg(test)]
use std::sync::Mutex;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::local_secret::{LocalSecretError, LocalSecretFile};

#[derive(Clone, Serialize, Deserialize)]
pub struct WebSession {
    pub(crate) cookie_header: String,
    pub(crate) saved_at: DateTime<Utc>,
    #[serde(default)]
    pub(crate) user_id: Option<String>,
    #[serde(default)]
    pub(crate) display_name: Option<String>,
}

impl WebSession {
    pub(crate) fn new(cookie_header: String) -> Self {
        Self {
            cookie_header,
            saved_at: Utc::now(),
            user_id: None,
            display_name: None,
        }
    }
}

impl fmt::Debug for WebSession {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("WebSession")
            .field("cookie_header", &"[REDACTED]")
            .field("saved_at", &self.saved_at)
            .field("user_id", &self.user_id)
            .field("display_name", &self.display_name)
            .finish()
    }
}

#[derive(Debug, Error)]
pub enum WebSessionError {
    #[error(transparent)]
    Local(#[from] LocalSecretError),
    #[error("本地登录信息已损坏")]
    InvalidData(#[from] serde_json::Error),
    #[cfg(test)]
    #[error("登录信息存储锁已损坏")]
    Poisoned,
}

pub trait WebSessionStore: Send + Sync {
    fn load(&self) -> Result<Option<WebSession>, WebSessionError>;
    fn save(&self, session: &WebSession) -> Result<(), WebSessionError>;
    fn delete(&self) -> Result<(), WebSessionError>;
}

pub struct LocalWebSessionStore {
    file: LocalSecretFile,
}

impl LocalWebSessionStore {
    pub fn new(path: PathBuf) -> Self {
        Self {
            file: LocalSecretFile::new(path),
        }
    }
}

impl WebSessionStore for LocalWebSessionStore {
    fn load(&self) -> Result<Option<WebSession>, WebSessionError> {
        let Some(value) = self.file.load()? else {
            return Ok(None);
        };
        Ok(Some(serde_json::from_str(&value)?))
    }

    fn save(&self, session: &WebSession) -> Result<(), WebSessionError> {
        self.file.save(&serde_json::to_string(session)?)?;
        Ok(())
    }

    fn delete(&self) -> Result<(), WebSessionError> {
        self.file.delete()?;
        Ok(())
    }
}

#[cfg(test)]
#[derive(Default)]
pub struct MemoryWebSessionStore {
    value: Mutex<Option<WebSession>>,
}

#[cfg(test)]
impl WebSessionStore for MemoryWebSessionStore {
    fn load(&self) -> Result<Option<WebSession>, WebSessionError> {
        self.value
            .lock()
            .map_err(|_| WebSessionError::Poisoned)
            .map(|value| value.clone())
    }

    fn save(&self, session: &WebSession) -> Result<(), WebSessionError> {
        *self.value.lock().map_err(|_| WebSessionError::Poisoned)? = Some(session.clone());
        Ok(())
    }

    fn delete(&self) -> Result<(), WebSessionError> {
        *self.value.lock().map_err(|_| WebSessionError::Poisoned)? = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_output_redacts_cookie() {
        let session = WebSession::new("z_c0=secret-cookie".to_owned());
        let debug = format!("{session:?}");
        assert!(!debug.contains("secret-cookie"));
        assert!(debug.contains("[REDACTED]"));
    }

    #[test]
    fn local_store_round_trips_without_keychain() {
        let directory = crate::local_secret::TestDirectory::new();
        let store = LocalWebSessionStore::new(directory.path().join("secrets/zhihu-session.json"));
        let session = WebSession::new("z_c0=local-test-only".to_owned());

        store.save(&session).expect("应保存本地会话");
        let restored = store.load().expect("应读取").expect("会话应存在");
        assert_eq!(restored.cookie_header, "z_c0=local-test-only");
        store.delete().expect("应删除");
        assert!(store.load().expect("删除后应为空").is_none());
    }

    #[test]
    fn memory_store_round_trips_for_service_tests() {
        let store = MemoryWebSessionStore::default();
        let session = WebSession::new("z_c0=memory-test-only".to_owned());
        store.save(&session).expect("应保存内存会话");
        assert_eq!(
            store.load().expect("应读取").expect("应存在").cookie_header,
            "z_c0=memory-test-only"
        );
        store.delete().expect("应删除");
        assert!(store.load().expect("删除后应为空").is_none());
    }
}
