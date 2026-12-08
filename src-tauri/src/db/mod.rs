mod connection;
mod error;
pub mod operations;

pub use connection::storage_path;
pub use error::{Result, VaultError};

use rusqlite::Connection;
use secrecy::SecretBox as Secret;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

pub struct Vault {
    inner: Mutex<VaultInner>,
}

struct VaultInner {
    path: PathBuf,
    connection: Option<Connection>,
}

impl Vault {
    pub fn new<P: Into<PathBuf>>(path: P) -> Self {
        Self {
            inner: Mutex::new(VaultInner {
                path: path.into(),
                connection: None,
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
        Ok(())
    }

    pub fn lock(&self) -> Result<()> {
        self.inner()?.connection = None;
        Ok(())
    }

    pub fn list_services(&self) -> Result<Vec<operations::ServiceSummary>> {
        let inner = self.inner()?;
        let connection = inner.connection.as_ref().ok_or(VaultError::Locked)?;
        operations::list_services(connection)
    }

    pub fn get_password(&self, id: i64) -> Result<operations::PasswordEntry> {
        let inner = self.inner()?;
        let connection = inner.connection.as_ref().ok_or(VaultError::Locked)?;
        operations::get_password(connection, id)
    }

    pub fn add_password(&self, site: &str, login: &str, password: &str) -> Result<i64> {
        let inner = self.inner()?;
        let connection = inner.connection.as_ref().ok_or(VaultError::Locked)?;
        operations::add_password(connection, site, login, password)
    }

    pub fn delete_password(&self, id: i64) -> Result<()> {
        let inner = self.inner()?;
        let connection = inner.connection.as_ref().ok_or(VaultError::Locked)?;
        operations::delete_password(connection, id)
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
