use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};

use thiserror::Error;

#[derive(Debug, Error)]
pub enum LocalSecretError {
    #[error("本地凭据文件不可用")]
    Io(#[from] io::Error),
    #[error("本地凭据文件锁已损坏")]
    Poisoned,
}

pub struct LocalSecretFile {
    path: PathBuf,
    lock: Mutex<()>,
}

impl LocalSecretFile {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            lock: Mutex::new(()),
        }
    }

    pub fn load(&self) -> Result<Option<String>, LocalSecretError> {
        let _guard = self.lock.lock().map_err(|_| LocalSecretError::Poisoned)?;
        match fs::read_to_string(&self.path) {
            Ok(value) => Ok(Some(value)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    pub fn save(&self, value: &str) -> Result<(), LocalSecretError> {
        let _guard = self.lock.lock().map_err(|_| LocalSecretError::Poisoned)?;
        let parent = self
            .path
            .parent()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "本地凭据路径缺少父目录"))?;
        fs::create_dir_all(parent)?;
        secure_directory(parent)?;

        let temp_path = temporary_path(&self.path);
        let mut options = OpenOptions::new();
        options.create(true).truncate(true).write(true);
        configure_secret_file(&mut options);
        let mut file = options.open(&temp_path)?;
        file.write_all(value.as_bytes())?;
        file.sync_all()?;
        secure_file(&temp_path)?;
        fs::rename(&temp_path, &self.path)?;
        secure_file(&self.path)?;
        Ok(())
    }

    pub fn delete(&self) -> Result<(), LocalSecretError> {
        let _guard = self.lock.lock().map_err(|_| LocalSecretError::Poisoned)?;
        match fs::remove_file(&self.path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.into()),
        }
    }
}

fn temporary_path(path: &Path) -> PathBuf {
    let file_name = path
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("secret");
    path.with_file_name(format!(".{file_name}.tmp"))
}

#[cfg(unix)]
fn configure_secret_file(options: &mut OpenOptions) {
    use std::os::unix::fs::OpenOptionsExt;
    options.mode(0o600);
}

#[cfg(not(unix))]
fn configure_secret_file(_options: &mut OpenOptions) {}

#[cfg(unix)]
fn secure_directory(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
}

#[cfg(not(unix))]
fn secure_directory(_path: &Path) -> io::Result<()> {
    Ok(())
}

#[cfg(unix)]
fn secure_file(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))
}

#[cfg(not(unix))]
fn secure_file(_path: &Path) -> io::Result<()> {
    Ok(())
}

#[cfg(test)]
pub struct TestDirectory {
    path: PathBuf,
}

#[cfg(test)]
impl TestDirectory {
    pub fn new() -> Self {
        let path = std::env::temp_dir().join(format!("bili-recall-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&path).expect("应创建隔离测试目录");
        Self { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

#[cfg(test)]
impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_secret_round_trips_and_deletes() {
        let directory = TestDirectory::new();
        let secret = LocalSecretFile::new(directory.path().join("secrets/api-key"));

        assert!(secret.load().expect("首次应可读取").is_none());
        secret.save("test-secret").expect("应保存本地秘密");
        assert_eq!(
            secret.load().expect("应读取").as_deref(),
            Some("test-secret")
        );
        secret.delete().expect("应删除本地秘密");
        assert!(secret.load().expect("删除后应可读取").is_none());
    }

    #[cfg(unix)]
    #[test]
    fn local_secret_restricts_unix_permissions() {
        use std::os::unix::fs::PermissionsExt;

        let directory = TestDirectory::new();
        let secrets_dir = directory.path().join("secrets");
        let path = secrets_dir.join("session.json");
        LocalSecretFile::new(path.clone())
            .save("{}")
            .expect("应保存本地秘密");

        let directory_mode = fs::metadata(secrets_dir)
            .expect("应读取目录权限")
            .permissions()
            .mode()
            & 0o777;
        let file_mode = fs::metadata(path)
            .expect("应读取文件权限")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(directory_mode, 0o700);
        assert_eq!(file_mode, 0o600);
    }
}
