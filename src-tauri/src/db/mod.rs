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

#[cfg(test)]
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(5 * 60);

pub struct Vault {
    inner: Mutex<VaultInner>,
}

struct VaultInner {
    path: PathBuf,
    connection: Option<Connection>,
    last_activity: Instant,
    idle_timeout: Duration,
}

impl Vault {
    pub fn new<P: Into<PathBuf>>(path: P, idle_timeout: Duration) -> Self {
        Self {
            inner: Mutex::new(VaultInner {
                path: path.into(),
                connection: None,
                last_activity: Instant::now(),
                idle_timeout,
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

    pub fn set_idle_timeout(&self, timeout: Duration) -> Result<()> {
        let mut inner = self.inner()?;
        inner.idle_timeout = timeout;
        inner.last_activity = Instant::now();
        Ok(())
    }

    pub fn lock_if_idle(&self) -> Result<bool> {
        let mut inner = self.inner()?;
        if inner.connection.is_some() && inner.last_activity.elapsed() >= inner.idle_timeout {
            inner.connection = None;
            return Ok(true);
        }
        Ok(false)
    }

    fn with_connection<T>(&self, operation: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let mut inner = self.inner()?;
        if inner.last_activity.elapsed() >= inner.idle_timeout {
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

    pub fn touch(&self) -> Result<()> {
        self.with_connection(|_| Ok(()))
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
    idle_timeout: Duration,
) -> Result<Vault> {
    let path = path.into();
    connection::create_new_storage(&path, master_password)?;
    Ok(Vault::new(path, idle_timeout))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secret(password: &str) -> Secret<String> {
        Secret::new(Box::new(password.to_string()))
    }

    #[test]
    fn lock_closes_access_to_the_connection() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("lock.db");
        let vault = create_new_vault(
            path.as_path(),
            secret("correct horse battery staple"),
            IDLE_TIMEOUT,
        )?;
        vault.unlock(secret("correct horse battery staple"))?;
        vault.add_password("example.com", "user", "secret")?;
        assert_eq!(vault.list_services()?.len(), 1);

        vault.lock()?;
        assert!(matches!(vault.list_services(), Err(VaultError::Locked)));
        assert!(matches!(vault.get_password(1), Err(VaultError::Locked)));

        vault.unlock(secret("correct horse battery staple"))?;
        assert_eq!(vault.list_services()?.len(), 1);
        Ok(())
    }

    #[test]
    fn idle_vault_is_locked_and_rejects_operations() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("idle.db");
        let vault = create_new_vault(
            path.as_path(),
            secret("correct horse battery staple"),
            IDLE_TIMEOUT,
        )?;
        vault.unlock(secret("correct horse battery staple"))?;
        vault.inner()?.last_activity = Instant::now() - IDLE_TIMEOUT;

        assert!(vault.lock_if_idle()?);
        assert!(!vault.lock_if_idle()?);
        assert!(matches!(vault.list_services(), Err(VaultError::Locked)));
        Ok(())
    }
}
