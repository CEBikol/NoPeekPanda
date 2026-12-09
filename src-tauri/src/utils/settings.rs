use anyhow::{Context, Result};
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use tempfile::NamedTempFile;

pub const DEFAULT_AUTO_LOCK_SECONDS: u64 = 300;
pub const DEFAULT_CLIPBOARD_CLEAR_SECONDS: u64 = 30;
pub const MIN_AUTO_LOCK_SECONDS: u64 = 30;
pub const MAX_AUTO_LOCK_SECONDS: u64 = 3_600;
pub const MIN_CLIPBOARD_CLEAR_SECONDS: u64 = 5;
pub const MAX_CLIPBOARD_CLEAR_SECONDS: u64 = 600;

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct AppSettings {
    pub vault_folder_path: String,
    pub theme: String,
    #[serde(default = "default_auto_lock_seconds")]
    pub auto_lock_seconds: u64,
    #[serde(default = "default_clipboard_clear_seconds")]
    pub clipboard_clear_seconds: u64,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            vault_folder_path: String::new(),
            theme: "mocha".to_string(),
            auto_lock_seconds: DEFAULT_AUTO_LOCK_SECONDS,
            clipboard_clear_seconds: DEFAULT_CLIPBOARD_CLEAR_SECONDS,
        }
    }
}

impl AppSettings {
    fn get_config_path() -> Result<PathBuf> {
        let project_dirs = ProjectDirs::from("ru", "CEBikol", "nopeekpanda")
            .context("Failed to determine the application configuration directory")?;
        fs::create_dir_all(project_dirs.config_dir())
            .context("Failed to create the configuration directory")?;
        Ok(project_dirs.config_dir().join("settings.json"))
    }

    pub fn load() -> Result<Self> {
        let config_path = Self::get_config_path()?;
        if !config_path.exists() {
            let settings = Self::default();
            settings.save().context("Failed to save default settings")?;
            return Ok(settings);
        }

        let contents = fs::read(&config_path).context("Failed to read application settings")?;
        serde_json::from_slice(&contents).context("Invalid application settings JSON")
    }

    pub fn save(&self) -> Result<()> {
        let config_path = Self::get_config_path()?;
        let config_dir = config_path
            .parent()
            .context("Configuration path has no parent directory")?;
        let json = serde_json::to_vec_pretty(self).context("Failed to serialize settings")?;

        let mut temporary = NamedTempFile::new_in(config_dir)
            .context("Failed to create a temporary settings file")?;
        temporary
            .write_all(&json)
            .context("Failed to write application settings")?;
        temporary
            .as_file()
            .sync_all()
            .context("Failed to synchronize application settings")?;
        temporary
            .persist(&config_path)
            .context("Failed to replace application settings")?;
        Ok(())
    }
}

const fn default_auto_lock_seconds() -> u64 {
    DEFAULT_AUTO_LOCK_SECONDS
}

const fn default_clipboard_clear_seconds() -> u64 {
    DEFAULT_CLIPBOARD_CLEAR_SECONDS
}

pub fn validate_timeouts(
    auto_lock_seconds: u64,
    clipboard_clear_seconds: u64,
) -> Result<(), String> {
    if !(MIN_AUTO_LOCK_SECONDS..=MAX_AUTO_LOCK_SECONDS).contains(&auto_lock_seconds) {
        return Err(format!(
            "Auto-lock timeout must be between {MIN_AUTO_LOCK_SECONDS} and {MAX_AUTO_LOCK_SECONDS} seconds"
        ));
    }
    if !(MIN_CLIPBOARD_CLEAR_SECONDS..=MAX_CLIPBOARD_CLEAR_SECONDS)
        .contains(&clipboard_clear_seconds)
    {
        return Err(format!(
            "Clipboard timeout must be between {MIN_CLIPBOARD_CLEAR_SECONDS} and {MAX_CLIPBOARD_CLEAR_SECONDS} seconds"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_settings_use_default_timeouts() {
        let settings: AppSettings =
            serde_json::from_str(r#"{"vault_folder_path":"/vaults","theme":"mocha"}"#)
                .expect("legacy settings should deserialize");

        assert_eq!(settings.auto_lock_seconds, DEFAULT_AUTO_LOCK_SECONDS);
        assert_eq!(
            settings.clipboard_clear_seconds,
            DEFAULT_CLIPBOARD_CLEAR_SECONDS
        );
    }

    #[test]
    fn timeout_validation_enforces_bounds() {
        assert!(validate_timeouts(MIN_AUTO_LOCK_SECONDS, MIN_CLIPBOARD_CLEAR_SECONDS).is_ok());
        assert!(validate_timeouts(MAX_AUTO_LOCK_SECONDS, MAX_CLIPBOARD_CLEAR_SECONDS).is_ok());
        assert!(validate_timeouts(MIN_AUTO_LOCK_SECONDS - 1, MIN_CLIPBOARD_CLEAR_SECONDS).is_err());
        assert!(validate_timeouts(MIN_AUTO_LOCK_SECONDS, MIN_CLIPBOARD_CLEAR_SECONDS - 1).is_err());
        assert!(validate_timeouts(MAX_AUTO_LOCK_SECONDS + 1, MAX_CLIPBOARD_CLEAR_SECONDS).is_err());
        assert!(validate_timeouts(MAX_AUTO_LOCK_SECONDS, MAX_CLIPBOARD_CLEAR_SECONDS + 1).is_err());
    }
}
