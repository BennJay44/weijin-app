use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
};

use chrono::Local;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, State};
use uuid::Uuid;

use crate::storage::{
    Database, LibrarySetup,
    backup::{BackupError, BackupSummary, MAX_BACKUP_BYTES, Snapshot},
};

use super::{AppState, CommandError};

struct FileDialog {
    prompt: &'static str,
    default_name: Option<String>,
}

#[cfg(target_os = "macos")]
async fn choose_path(app: &AppHandle, dialog: FileDialog) -> Result<Option<PathBuf>, BackupError> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSModalResponseCancel, NSModalResponseOK, NSOpenPanel, NSSavePanel};
    use objc2_foundation::NSString;

    let (sender, receiver) = tokio::sync::oneshot::channel();
    app.run_on_main_thread(move || {
        let result = (|| {
            let main = MainThreadMarker::new().ok_or(BackupError::Dialog)?;
            let prompt = NSString::from_str(dialog.prompt);
            let (status, url) = if let Some(name) = dialog.default_name {
                let panel = NSSavePanel::savePanel(main);
                panel.setTitle(Some(&prompt));
                panel.setNameFieldStringValue(&NSString::from_str(&name));
                (panel.runModal(), panel.URL())
            } else {
                let panel = NSOpenPanel::openPanel(main);
                panel.setTitle(Some(&prompt));
                panel.setCanChooseFiles(true);
                panel.setCanChooseDirectories(false);
                panel.setAllowsMultipleSelection(false);
                (panel.runModal(), panel.URL())
            };
            if status == NSModalResponseCancel {
                return Ok(None);
            }
            if status != NSModalResponseOK {
                return Err(BackupError::Dialog);
            }
            let path = url.and_then(|url| url.path()).ok_or(BackupError::Dialog)?;
            Ok(Some(PathBuf::from(path.to_string())))
        })();
        let _ = sender.send(result);
    })
    .map_err(|_| BackupError::Dialog)?;
    receiver.await.map_err(|_| BackupError::Dialog)?
}

#[cfg(windows)]
async fn choose_path(app: &AppHandle, dialog: FileDialog) -> Result<Option<PathBuf>, BackupError> {
    use tauri::Manager;

    let parent = app.get_webview_window("main").ok_or(BackupError::Dialog)?;
    let builder = rfd::AsyncFileDialog::new()
        .set_parent(&parent)
        .set_title(dialog.prompt);
    let selected = if let Some(name) = dialog.default_name {
        builder.set_file_name(name).save_file().await
    } else {
        builder
            .add_filter("未尽备份（JSON）", &["json"])
            .pick_file()
            .await
    };
    Ok(selected.map(|file| file.path().to_path_buf()))
}

#[cfg(not(any(target_os = "macos", windows)))]
async fn choose_path(_app: &AppHandle, dialog: FileDialog) -> Result<Option<PathBuf>, BackupError> {
    let _ = (dialog.prompt, dialog.default_name);
    Err(BackupError::Dialog)
}

async fn save_path(
    app: &AppHandle,
    prompt: &'static str,
    suffix: &str,
) -> Result<Option<PathBuf>, BackupError> {
    choose_path(
        app,
        FileDialog {
            prompt,
            default_name: Some(format!(
                "未尽-{}.{suffix}",
                Local::now().format("%Y%m%d-%H%M%S")
            )),
        },
    )
    .await
}

fn new_private_file(path: &Path) -> Result<File, BackupError> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::AlreadyExists {
            BackupError::FileExists
        } else {
            error.into()
        }
    })
}

struct StagedFile(PathBuf);

impl StagedFile {
    fn create(final_path: &Path) -> Result<(Self, File), BackupError> {
        let path = final_path.with_file_name(format!(".weijin-{}.tmp", Uuid::new_v4()));
        let file = new_private_file(&path)?;
        Ok((Self(path), file))
    }

    fn publish(self, path: &Path) -> Result<(), BackupError> {
        match fs::hard_link(&self.0, path) {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                return Err(BackupError::FileExists);
            }
            Err(_) => {} // File systems without hard-link support still use exclusive creation.
        }
        let mut source = File::open(&self.0)?;
        let mut output = new_private_file(path)?;
        if let Err(error) = std::io::copy(&mut source, &mut output).and_then(|_| output.sync_all())
        {
            drop(output);
            let _ = fs::remove_file(path);
            return Err(error.into());
        }
        Ok(())
    }
}

impl Drop for StagedFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

async fn write_new(path: PathBuf, bytes: Vec<u8>) -> Result<(), BackupError> {
    tauri::async_runtime::spawn_blocking(move || {
        let (staged, mut file) = StagedFile::create(&path)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        drop(file);
        staged.publish(&path)
    })
    .await
    .map_err(|_| BackupError::Invalid)?
}

async fn read_snapshot(path: PathBuf) -> Result<Snapshot, BackupError> {
    tauri::async_runtime::spawn_blocking(move || {
        if !fs::metadata(&path)?.is_file() {
            return Err(BackupError::Invalid);
        }
        let file = File::open(path)?;
        let mut bytes = Vec::new();
        file.take(MAX_BACKUP_BYTES + 1).read_to_end(&mut bytes)?;
        Snapshot::decode(&bytes)
    })
    .await
    .map_err(|_| BackupError::Invalid)?
}

pub(super) struct ReviewedBackup {
    token: String,
    snapshot: Snapshot,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ExportedFile {
    file_name: String,
    items: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BackupPreview {
    token: String,
    file_name: String,
    can_restore_here: bool,
    summary: BackupSummary,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RestoreTarget {
    CurrentLibrary,
    SeparateDatabase,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RestoredBackup {
    items: usize,
    file_name: Option<String>,
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned())
}

fn command_error(error: BackupError) -> CommandError {
    let code = match error {
        BackupError::Io(_) => "backup_io_error",
        BackupError::Storage(_) | BackupError::Sql(_) => "backup_storage_error",
        BackupError::Invalid => "backup_invalid",
        BackupError::Unsupported => "backup_unsupported",
        BackupError::TooLarge => "backup_too_large",
        BackupError::LibraryNotEmpty => "backup_library_not_empty",
        BackupError::PreviewExpired => "backup_preview_expired",
        BackupError::FileExists => "backup_destination_exists",
        BackupError::Dialog => "backup_dialog_error",
    };
    CommandError::sync_error(code, &error.to_string())
}

#[tauri::command]
pub(crate) async fn export_bookmark_file(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Option<ExportedFile>, CommandError> {
    let _lock = state.backup.lock().await;
    let Some(path) = save_path(&app, "导出浏览器书签", "html")
        .await
        .map_err(command_error)?
    else {
        return Ok(None);
    };
    let (html, items) = state
        .database
        .export_bookmarks()
        .await
        .map_err(command_error)?;
    let result = ExportedFile {
        file_name: file_name(&path),
        items,
    };
    write_new(path, html.into_bytes())
        .await
        .map_err(command_error)?;
    Ok(Some(result))
}

#[tauri::command]
pub(crate) async fn export_local_backup(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Option<ExportedFile>, CommandError> {
    let _lock = state.backup.lock().await;
    let Some(path) = save_path(&app, "创建本地备份", "weijin.json")
        .await
        .map_err(command_error)?
    else {
        return Ok(None);
    };
    let snapshot = state
        .database
        .backup_snapshot()
        .await
        .map_err(command_error)?;
    let result = ExportedFile {
        file_name: file_name(&path),
        items: snapshot.summary().items,
    };
    let bytes = snapshot.encode().map_err(command_error)?;
    write_new(path, bytes).await.map_err(command_error)?;
    Ok(Some(result))
}

#[tauri::command]
pub(crate) async fn preview_local_backup(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Option<BackupPreview>, CommandError> {
    let mut reviewed = state.backup.lock().await;
    *reviewed = None;
    let Some(path) = choose_path(
        &app,
        FileDialog {
            prompt: "选择未尽备份",
            default_name: None,
        },
    )
    .await
    .map_err(command_error)?
    else {
        return Ok(None);
    };
    let name = file_name(&path);
    let snapshot = read_snapshot(path).await.map_err(command_error)?;
    let scratch = Database::in_memory()
        .await
        .map_err(|error| command_error(error.into()))?;
    scratch
        .restore_snapshot(&snapshot)
        .await
        .map_err(command_error)?;
    let token = Uuid::new_v4().to_string();
    let preview = BackupPreview {
        token: token.clone(),
        file_name: name,
        can_restore_here: state
            .database
            .library_setup()
            .await
            .map_err(|error| command_error(error.into()))?
            == LibrarySetup::Empty,
        summary: snapshot.summary(),
    };
    *reviewed = Some(ReviewedBackup { token, snapshot });
    Ok(Some(preview))
}

async fn restore_separate(path: &Path, snapshot: &Snapshot) -> Result<(), BackupError> {
    let (staged, file) = StagedFile::create(path)?;
    drop(file);
    let db = Database::connect(&staged.0).await?;
    let result = db.restore_snapshot(snapshot).await;
    db.close_for_backup().await;
    result?;
    staged.publish(path)
}

#[tauri::command]
pub(crate) async fn restore_local_backup(
    app: AppHandle,
    state: State<'_, AppState>,
    token: String,
    target: RestoreTarget,
) -> Result<Option<RestoredBackup>, CommandError> {
    let mut guard = state.backup.lock().await;
    let reviewed = guard
        .as_ref()
        .filter(|preview| preview.token == token)
        .ok_or_else(|| command_error(BackupError::PreviewExpired))?;
    let name = match target {
        RestoreTarget::CurrentLibrary => {
            state
                .database
                .restore_snapshot(&reviewed.snapshot)
                .await
                .map_err(command_error)?;
            None
        }
        RestoreTarget::SeparateDatabase => {
            let Some(path) = save_path(&app, "保存独立恢复数据库", "sqlite3")
                .await
                .map_err(command_error)?
            else {
                return Ok(None);
            };
            restore_separate(&path, &reviewed.snapshot)
                .await
                .map_err(command_error)?;
            Some(file_name(&path))
        }
    };
    let restored = RestoredBackup {
        items: reviewed.snapshot.summary().items,
        file_name: name,
    };
    *guard = None;
    Ok(Some(restored))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn isolated_recovery_creates_a_new_openable_database_and_does_not_overwrite() {
        let dir = std::env::temp_dir().join(format!("weijin-recovery-{}", Uuid::new_v4()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("recovered.sqlite3");
        let source = Database::in_memory().await.unwrap();
        let original = source.backup_snapshot().await.unwrap();
        restore_separate(&path, &original).await.unwrap();
        let opened = Database::connect(&path).await.unwrap();
        assert_eq!(opened.backup_snapshot().await.unwrap().summary().items, 0);
        opened.close_for_backup().await;
        let before = fs::read(&path).unwrap();
        assert!(matches!(
            restore_separate(&path, &original).await,
            Err(BackupError::FileExists)
        ));
        assert_eq!(fs::read(&path).unwrap(), before);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
