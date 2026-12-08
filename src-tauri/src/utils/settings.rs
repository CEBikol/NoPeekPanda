use anyhow::{Context, Result};
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use tempfile::NamedTempFile;

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct AppSettings {
    pub vault_folder_path: String,
    pub theme: String,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            vault_folder_path: String::new(),
            theme: "mocha".to_string(),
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
