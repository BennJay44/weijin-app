use std::{fmt, path::PathBuf};

#[cfg(test)]
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::local_secret::{LocalSecretError, LocalSecretFile};

#[derive(Clone, Serialize, Deserialize)]
pub struct BilibiliCredential {
    pub(crate) cookie_header: String,
    pub(crate) refresh_token: Option<String>,
}

impl BilibiliCredential {
    pub(crate) fn new(cookie_header: String, refresh_token: Option<String>) -> Self {
        Self {
            cookie_header,
            refresh_token,
        }
    }
}

impl fmt::Debug for BilibiliCredential {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("BilibiliCredential")
            .field("cookie_header", &"[REDACTED]")
            .field(
                "refresh_token",
                &self.refresh_token.as_ref().map(|_| "[REDACTED]"),
            )
            .finish()
    }
}

#[derive(Debug, Error)]
pub enum CredentialError {
    #[error(transparent)]
    Local(#[from] LocalSecretError),
    #[error("本地登录信息已损坏")]
    InvalidData(#[from] serde_json::Error),
    #[cfg(test)]
    #[error("凭据存储锁已损坏")]
    Poisoned,
}

pub trait CredentialStore: Send + Sync {
    fn load(&self) -> Result<Option<BilibiliCredential>, CredentialError>;
    fn save(&self, credential: &BilibiliCredential) -> Result<(), CredentialError>;
    fn delete(&self) -> Result<(), CredentialError>;
}

pub struct LocalCredentialStore {
    file: LocalSecretFile,
}

impl LocalCredentialStore {
    pub fn new(path: PathBuf) -> Self {
        Self {
            file: LocalSecretFile::new(path),
        }
    }
}

impl CredentialStore for LocalCredentialStore {
    fn load(&self) -> Result<Option<BilibiliCredential>, CredentialError> {
        let Some(value) = self.file.load()? else {
            return Ok(None);
        };
        Ok(Some(serde_json::from_str(&value)?))
    }

    fn save(&self, credential: &BilibiliCredential) -> Result<(), CredentialError> {
        let value = serde_json::to_string(credential)?;
        self.file.save(&value)?;
        Ok(())
    }

    fn delete(&self) -> Result<(), CredentialError> {
        self.file.delete()?;
        Ok(())
    }
}

#[cfg(test)]
#[derive(Default)]
pub struct MemoryCredentialStore {
    value: Mutex<Option<BilibiliCredential>>,
}

#[cfg(test)]
impl CredentialStore for MemoryCredentialStore {
    fn load(&self) -> Result<Option<BilibiliCredential>, CredentialError> {
        self.value
            .lock()
            .map_err(|_| CredentialError::Poisoned)
            .map(|value| value.clone())
    }

    fn save(&self, credential: &BilibiliCredential) -> Result<(), CredentialError> {
        *self.value.lock().map_err(|_| CredentialError::Poisoned)? = Some(credential.clone());
        Ok(())
    }

    fn delete(&self) -> Result<(), CredentialError> {
        *self.value.lock().map_err(|_| CredentialError::Poisoned)? = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_output_redacts_all_secrets() {
        let credential = BilibiliCredential::new(
            "SESSDATA=secret-cookie".to_owned(),
            Some("secret-refresh-token".to_owned()),
        );
        let debug = format!("{credential:?}");

        assert!(!debug.contains("secret-cookie"));
        assert!(!debug.contains("secret-refresh-token"));
        assert!(debug.contains("[REDACTED]"));
    }

    #[test]
    fn memory_store_round_trips_without_using_filesystem() {
        let store = MemoryCredentialStore::default();
        let credential = BilibiliCredential::new(
            "SESSDATA=test-only".to_owned(),
            Some("refresh-test-only".to_owned()),
        );

        store.save(&credential).expect("内存凭据应保存");
        let restored = store.load().expect("内存凭据应读取").expect("凭据应存在");
        assert_eq!(restored.cookie_header, "SESSDATA=test-only");
        store.delete().expect("内存凭据应删除");
        assert!(store.load().expect("删除后应可读取空值").is_none());
    }

    #[test]
    fn local_store_round_trips_without_system_permissions() {
        let directory = crate::local_secret::TestDirectory::new();
        let store =
            LocalCredentialStore::new(directory.path().join("secrets/bilibili-session.json"));
        let credential = BilibiliCredential::new(
            "SESSDATA=local-test-only".to_owned(),
            Some("local-refresh-test-only".to_owned()),
        );

        store.save(&credential).expect("应保存本地凭据");
        let restored = store.load().expect("应读取").expect("应存在");
        assert_eq!(restored.cookie_header, "SESSDATA=local-test-only");
        store.delete().expect("应删除");
        assert!(store.load().expect("删除后应读取为空").is_none());
    }
}
