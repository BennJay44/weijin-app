use std::{fmt, path::PathBuf};

#[cfg(test)]
use std::sync::Mutex;

use thiserror::Error;

use crate::local_secret::{LocalSecretError, LocalSecretFile};

pub const DEEPSEEK_LOCAL_SECRET_REF: &str = "local-file:deepseek-api-key";

#[derive(Clone)]
pub struct ApiKeySecret(String);

impl ApiKeySecret {
    pub fn new(value: String) -> Self {
        Self(value)
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for ApiKeySecret {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ApiKeySecret([REDACTED])")
    }
}

#[derive(Debug, Error)]
pub enum ApiKeyError {
    #[error(transparent)]
    Local(#[from] LocalSecretError),
    #[cfg(test)]
    #[error("密钥存储锁已损坏")]
    Poisoned,
}

pub trait ApiKeyStore: Send + Sync {
    fn load(&self) -> Result<Option<ApiKeySecret>, ApiKeyError>;
    fn save(&self, value: ApiKeySecret) -> Result<(), ApiKeyError>;
    fn delete(&self) -> Result<(), ApiKeyError>;
}

pub struct LocalApiKeyStore {
    file: LocalSecretFile,
}

impl LocalApiKeyStore {
    pub fn new(path: PathBuf) -> Self {
        Self {
            file: LocalSecretFile::new(path),
        }
    }
}

impl ApiKeyStore for LocalApiKeyStore {
    fn load(&self) -> Result<Option<ApiKeySecret>, ApiKeyError> {
        Ok(self.file.load()?.map(ApiKeySecret::new))
    }

    fn save(&self, value: ApiKeySecret) -> Result<(), ApiKeyError> {
        self.file.save(value.expose())?;
        Ok(())
    }

    fn delete(&self) -> Result<(), ApiKeyError> {
        self.file.delete()?;
        Ok(())
    }
}

#[cfg(test)]
#[derive(Default)]
pub struct MemoryApiKeyStore {
    value: Mutex<Option<ApiKeySecret>>,
}

#[cfg(test)]
impl ApiKeyStore for MemoryApiKeyStore {
    fn load(&self) -> Result<Option<ApiKeySecret>, ApiKeyError> {
        self.value
            .lock()
            .map_err(|_| ApiKeyError::Poisoned)
            .map(|value| value.clone())
    }

    fn save(&self, value: ApiKeySecret) -> Result<(), ApiKeyError> {
        *self.value.lock().map_err(|_| ApiKeyError::Poisoned)? = Some(value);
        Ok(())
    }

    fn delete(&self) -> Result<(), ApiKeyError> {
        *self.value.lock().map_err(|_| ApiKeyError::Poisoned)? = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_debug_never_contains_the_value() {
        let secret = ApiKeySecret::new("test-secret-value".to_owned());
        let debug = format!("{secret:?}");
        assert!(!debug.contains("test-secret-value"));
        assert!(debug.contains("[REDACTED]"));
    }

    #[test]
    fn memory_store_round_trips_and_deletes() {
        let store = MemoryApiKeyStore::default();
        store
            .save(ApiKeySecret::new("test-only".to_owned()))
            .expect("应保存");
        assert_eq!(
            store.load().expect("应读取").expect("应存在").expose(),
            "test-only"
        );
        store.delete().expect("应删除");
        assert!(store.load().expect("应读取空值").is_none());
    }

    #[test]
    fn local_store_round_trips_without_system_permissions() {
        let directory = crate::local_secret::TestDirectory::new();
        let store = LocalApiKeyStore::new(directory.path().join("secrets/deepseek-api-key"));

        store
            .save(ApiKeySecret::new("local-test-only".to_owned()))
            .expect("应写入本地文件");
        assert_eq!(
            store.load().expect("应读取").expect("应存在").expose(),
            "local-test-only"
        );
        store.delete().expect("应删除");
        assert!(store.load().expect("删除后应读取为空").is_none());
    }
}
