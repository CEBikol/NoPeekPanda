use db::{Vault, VaultError};
use secrecy::SecretBox as Secret;
use serde::Serialize;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{Emitter, Manager, State};
use tauri_plugin_clipboard_manager::ClipboardExt;
use tauri_plugin_updater::UpdaterExt;
use zeroize::Zeroizing;

mod db;
mod search;
pub mod utils;

use utils::settings;

const MIN_MASTER_PASSWORD_CHARS: usize = 12;
const AUTO_LOCK_POLL_INTERVAL: Duration = Duration::from_secs(30);

struct AppState {
    vault: Arc<Mutex<Option<Vault>>>,
}

type SharedVault = Arc<Mutex<Option<Vault>>>;

#[derive(Serialize)]
struct UpdateInfo {
    version: String,
    body: Option<String>,
}

#[tauri::command]
async fn get_settings() -> Result<settings::AppSettings, String> {
    settings::AppSettings::load().map_err(|_| "Failed to load settings".to_string())
}

#[tauri::command]
async fn update_settings(
    theme: String,
    vault_folder_path: String,
    auto_lock_seconds: u64,
    clipboard_clear_seconds: u64,
    state: State<'_, AppState>,
) -> Result<(), String> {
    if !matches!(theme.as_str(), "latte" | "frappe" | "macchiato" | "mocha") {
        return Err("Invalid theme".to_string());
    }
    settings::validate_timeouts(auto_lock_seconds, clipboard_clear_seconds)?;

    let mut settings =
        settings::AppSettings::load().map_err(|_| "Failed to load settings".to_string())?;
    settings.theme = theme;
    settings.vault_folder_path = vault_folder_path;
    settings.auto_lock_seconds = auto_lock_seconds;
    settings.clipboard_clear_seconds = clipboard_clear_seconds;
    settings
        .save()
        .map_err(|_| "Failed to save settings".to_string())?;

    let slot = state
        .vault
        .lock()
        .map_err(|_| VaultError::LockUnavailable.to_string())?;
    if let Some(vault) = slot.as_ref() {
        vault
            .set_idle_timeout(Duration::from_secs(auto_lock_seconds))
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

#[tauri::command]
async fn create_vault(storage_name: String, password: String) -> Result<(), String> {
    validate_new_master_password(&password)?;
    let password = Secret::new(Box::new(password));

    tauri::async_runtime::spawn_blocking(move || -> Result<(), String> {
        let settings =
            settings::AppSettings::load().map_err(|_| "Failed to load settings".to_string())?;
        if settings.vault_folder_path.is_empty() {
            return Err("Vault directory is not configured".to_string());
        }

        let vault_dir = PathBuf::from(&settings.vault_folder_path);
        let storage_path =
            db::storage_path(&vault_dir, &storage_name).map_err(|error| error.to_string())?;
        db::create_new_vault(
            storage_path,
            password,
            Duration::from_secs(settings.auto_lock_seconds),
        )
        .map(|_| ())
        .map_err(|error| match error {
            VaultError::AlreadyExists => "Storage with this name already exists".to_string(),
            _ => error.to_string(),
        })
    })
    .await
    .map_err(|_| "Internal error".to_string())?
}

#[tauri::command]
async fn populate_list() -> Result<Vec<String>, String> {
    tauri::async_runtime::spawn_blocking(|| -> Result<Vec<String>, String> {
        let settings =
            settings::AppSettings::load().map_err(|_| "Failed to load settings".to_string())?;
        if settings.vault_folder_path.is_empty() {
            return Ok(Vec::new());
        }

        let vault_dir = PathBuf::from(&settings.vault_folder_path);
        std::fs::create_dir_all(&vault_dir)
            .map_err(|_| "Failed to create vault directory".to_string())?;

        let mut storages: Vec<String> = std::fs::read_dir(&vault_dir)
            .map_err(|_| "Failed to read vault directory".to_string())?
            .filter_map(|entry| {
                let entry = entry.ok()?;
                if !entry.file_type().ok()?.is_file() {
                    return None;
                }

                let path = entry.path();
                if path.extension().is_some_and(|extension| extension == "db") {
                    path.file_name()
                        .and_then(|name| name.to_str())
                        .map(|name| name.trim_end_matches(".db").to_string())
                } else {
                    None
                }
            })
            .collect();
        storages.sort_unstable();
        Ok(storages)
    })
    .await
    .map_err(|_| "Internal error".to_string())?
}

#[tauri::command]
async fn open_vault(
    storage_name: String,
    master_password: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    if master_password.is_empty() {
        return Err("Invalid master password or corrupted storage".to_string());
    }

    let master_password = Secret::new(Box::new(master_password));
    let shared = state.vault.clone();
    tauri::async_runtime::spawn_blocking(move || -> Result<(), String> {
        let settings =
            settings::AppSettings::load().map_err(|_| "Failed to load settings".to_string())?;
        if settings.vault_folder_path.is_empty() {
            return Err("Vault directory is not configured".to_string());
        }

        let vault_dir = PathBuf::from(&settings.vault_folder_path);
        let storage_path =
            db::storage_path(&vault_dir, &storage_name).map_err(|error| error.to_string())?;
        let mut slot = shared
            .lock()
            .map_err(|_| VaultError::LockUnavailable.to_string())?;
        let vault = Vault::new(
            storage_path,
            Duration::from_secs(settings.auto_lock_seconds),
        );
        vault
            .unlock(master_password)
            .map_err(|error| error.to_string())?;
        *slot = Some(vault);
        Ok(())
    })
    .await
    .map_err(|_| "Internal error".to_string())?
}

#[tauri::command]
async fn close_vault(state: State<'_, AppState>) -> Result<(), String> {
    let shared = state.vault.clone();
    tauri::async_runtime::spawn_blocking(move || {
        close_shared_vault(&shared).map_err(|error| error.to_string())
    })
    .await
    .map_err(|_| "Internal error".to_string())?
}

#[tauri::command]
async fn list_services(
    state: State<'_, AppState>,
) -> Result<Vec<db::operations::ServiceSummary>, String> {
    with_vault(state, Vault::list_services).await
}

#[tauri::command]
async fn search_services(
    state: State<'_, AppState>,
    query: String,
) -> Result<Vec<db::operations::ServiceSummary>, String> {
    if query.len() > 256 {
        return Err("Search query is too long".to_string());
    }
    with_vault(state, move |vault| {
        let services = vault.list_services()?;
        Ok(search::filter_services(services, &query))
    })
    .await
}

#[tauri::command]
async fn touch_vault(state: State<'_, AppState>) -> Result<(), String> {
    with_vault(state, Vault::touch).await
}

#[tauri::command]
async fn add_password(
    site: String,
    login: String,
    password: String,
    state: State<'_, AppState>,
) -> Result<i64, String> {
    with_vault(state, move |vault| {
        vault.add_password(&site, &login, &password)
    })
    .await
}

#[tauri::command]
async fn delete_password(state: State<'_, AppState>, id: i64) -> Result<(), String> {
    with_vault(state, move |vault| vault.delete_password(id)).await
}

#[tauri::command]
async fn get_password(
    state: State<'_, AppState>,
    id: i64,
) -> Result<db::operations::PasswordEntry, String> {
    with_vault(state, move |vault| vault.get_password(id)).await
}

#[tauri::command]
async fn copy_password(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    id: i64,
) -> Result<(), String> {
    let shared = state.vault.clone();
    let clipboard_app = app.clone();
    let copied_password =
        tauri::async_runtime::spawn_blocking(move || -> Result<Zeroizing<String>, String> {
            let slot = shared
                .lock()
                .map_err(|_| VaultError::LockUnavailable.to_string())?;
            let vault = slot
                .as_ref()
                .ok_or_else(|| VaultError::Locked.to_string())?;
            let entry = vault.get_password(id).map_err(|error| error.to_string())?;
            clipboard_app
                .clipboard()
                .write_secret(entry.password.as_str())
                .map_err(|error| error.to_string())?;
            Ok(Zeroizing::new(entry.password.clone()))
        })
        .await
        .map_err(|_| "Internal error".to_string())??;

    let clipboard_clear_seconds = settings::AppSettings::load()
        .map_err(|_| "Failed to load settings".to_string())?
        .clipboard_clear_seconds;

    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(clipboard_clear_seconds)).await;
        let _ = tauri::async_runtime::spawn_blocking(move || {
            let Ok(current) = app.clipboard().read_text() else {
                return;
            };
            let current = Zeroizing::new(current);
            if current.as_str() == copied_password.as_str() {
                let _ = app.clipboard().clear();
            }
        })
        .await;
    });
    Ok(())
}

#[tauri::command]
async fn check_update(app: tauri::AppHandle) -> Result<Option<UpdateInfo>, String> {
    let updater = app
        .updater()
        .map_err(|error| format!("Не удалось инициализировать обновления: {error}"))?;

    match updater.check().await {
        Ok(Some(update)) => Ok(Some(UpdateInfo {
            version: update.version.clone(),
            body: update.body.clone(),
        })),
        Ok(None) => Ok(None),
        Err(error) => Err(format!("Ошибка проверки обновлений: {error}")),
    }
}

#[tauri::command]
async fn install_update(app: tauri::AppHandle, expected_version: String) -> Result<(), String> {
    let updater = app
        .updater()
        .map_err(|error| format!("Не удалось инициализировать обновления: {error}"))?;

    match updater.check().await {
        Ok(Some(update)) if update.version == expected_version => {
            update
                .download_and_install(|_, _| {}, || {})
                .await
                .map_err(|error| format!("Ошибка установки: {error}"))?;

            #[cfg(not(target_os = "windows"))]
            {
                app.restart()
            }

            #[cfg(target_os = "windows")]
            {
                Ok(())
            }
        }
        Ok(Some(_)) => Err("Доступная версия изменилась. Повторите проверку.".to_string()),
        Ok(None) => Err("Нет доступных обновлений".to_string()),
        Err(error) => Err(format!("Ошибка проверки обновлений: {error}")),
    }
}

#[tauri::command]
fn get_os() -> &'static str {
    std::env::consts::OS
}

fn validate_new_master_password(password: &str) -> Result<(), String> {
    if password.chars().count() < MIN_MASTER_PASSWORD_CHARS {
        return Err("Master password must contain at least 12 characters".to_string());
    }
    if password.len() > 1_024 {
        return Err("Master password is too long".to_string());
    }
    Ok(())
}

async fn with_vault<T, F>(state: State<'_, AppState>, operation: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce(&Vault) -> db::Result<T> + Send + 'static,
{
    let shared = state.vault.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let slot = shared
            .lock()
            .map_err(|_| VaultError::LockUnavailable.to_string())?;
        let vault = slot
            .as_ref()
            .ok_or_else(|| VaultError::Locked.to_string())?;
        operation(vault).map_err(|error| error.to_string())
    })
    .await
    .map_err(|_| "Internal error".to_string())?
}

fn close_shared_vault(shared: &SharedVault) -> db::Result<()> {
    let vault = shared
        .lock()
        .map_err(|_| VaultError::LockUnavailable)?
        .take();
    if let Some(vault) = vault {
        vault.lock()?;
    }
    Ok(())
}

fn lock_idle_vault(shared: &SharedVault) -> bool {
    let Ok(slot) = shared.lock() else {
        return false;
    };
    let Some(vault) = slot.as_ref() else {
        return false;
    };
    vault.lock_if_idle().unwrap_or(false)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() -> Result<(), tauri::Error> {
    tauri::Builder::default()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(AppState {
            vault: Arc::new(Mutex::new(None)),
        })
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .setup(|app| {
            let shared = app.state::<AppState>().vault.clone();
            let app_handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let mut interval = tokio::time::interval(AUTO_LOCK_POLL_INTERVAL);
                loop {
                    interval.tick().await;
                    if lock_idle_vault(&shared) {
                        let _ = app_handle.emit("vault-locked", ());
                    }
                }
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            if matches!(event, tauri::WindowEvent::CloseRequested { .. }) {
                let shared = window.state::<AppState>().vault.clone();
                let _ = close_shared_vault(&shared);
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_settings,
            update_settings,
            create_vault,
            populate_list,
            open_vault,
            close_vault,
            list_services,
            search_services,
            touch_vault,
            check_update,
            install_update,
            get_os,
            get_password,
            copy_password,
            add_password,
            delete_password
        ])
        .run(tauri::generate_context!())
}
