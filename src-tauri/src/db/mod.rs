mod connection;
mod error;
pub mod operations;

pub use connection::storage_path;
pub use error::{Result, VaultError};

use rusqlite::Connection;
use secrecy::SecretBox as Secret;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

pub const IDLE_TIMEOUT: Duration = Duration::from_secs(5 * 60);

pub struct Vault {
    inner: Mutex<VaultInner>,
}

struct VaultInner {
    path: PathBuf,
    connection: Option<Connection>,
    last_activity: Instant,
}

impl Vault {
    pub fn new<P: Into<PathBuf>>(path: P) -> Self {
        Self {
            inner: Mutex::new(VaultInner {
                path: path.into(),
                connection: None,
                last_activity: Instant::now(),
            }),
        }
    }

    fn inner(&self) -> Result<MutexGuard<'_, VaultInner>> {
        self.inner.lock().map_err(|_| VaultError::LockUnavailable)
    }

    pub fn unlock(&self, master_password: Secret<String>) -> Result<()> {
        let mut inner = self.inner()?;
        if inner.connection.is_some() {
            return Ok(());
        }

        let connection = connection::open_existing_storage(&inner.path, master_password)?;
        inner.connection = Some(connection);
        inner.last_activity = Instant::now();
        Ok(())
    }

    pub fn lock(&self) -> Result<()> {
        self.inner()?.connection = None;
        Ok(())
    }

    pub fn lock_if_idle(&self) -> Result<bool> {
        let mut inner = self.inner()?;
        if inner.connection.is_some() && inner.last_activity.elapsed() >= IDLE_TIMEOUT {
            inner.connection = None;
            return Ok(true);
        }
        Ok(false)
    }

    fn with_connection<T>(&self, operation: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let mut inner = self.inner()?;
        if inner.last_activity.elapsed() >= IDLE_TIMEOUT {
            inner.connection = None;
            return Err(VaultError::Locked);
        }

        let result = {
            let connection = inner.connection.as_ref().ok_or(VaultError::Locked)?;
            operation(connection)
        };
        inner.last_activity = Instant::now();
        result
    }

    pub fn list_services(&self) -> Result<Vec<operations::ServiceSummary>> {
        self.with_connection(operations::list_services)
    }

    pub fn get_password(&self, id: i64) -> Result<operations::PasswordEntry> {
        self.with_connection(|connection| operations::get_password(connection, id))
    }

    pub fn add_password(&self, site: &str, login: &str, password: &str) -> Result<i64> {
        self.with_connection(|connection| {
            operations::add_password(connection, site, login, password)
        })
    }

    pub fn delete_password(&self, id: i64) -> Result<()> {
        self.with_connection(|connection| operations::delete_password(connection, id))
    }
}

impl Drop for Vault {
    fn drop(&mut self) {
        if let Ok(inner) = self.inner.get_mut() {
            inner.connection = None;
        }
    }
}

pub fn create_new_vault<P: Into<PathBuf>>(
    path: P,
    master_password: Secret<String>,
) -> Result<Vault> {
    let path = path.into();
    connection::create_new_storage(&path, master_password)?;
    Ok(Vault::new(path))
}
