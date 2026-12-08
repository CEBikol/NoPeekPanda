use thiserror::Error;

#[derive(Debug, Error)]
pub enum VaultError {
    #[error("Storage not found")]
    NotFound,
    #[error("Storage path is not a regular file")]
    NotAFile,
    #[error("Storage already exists")]
    AlreadyExists,
    #[error("Invalid storage name")]
    InvalidStorageName,
    #[error("Invalid master password or corrupted storage")]
    InvalidPasswordOrCorrupted,
    #[error("Storage integrity check failed: {0}")]
    Integrity(String),
    #[error("Unsupported storage version: {0}")]
    UnsupportedVersion(i32),
    #[error("Invalid password entry")]
    InvalidEntry,
    #[error("Password entry not found")]
    EntryNotFound,
    #[error("Storage migration failed: {0}")]
    Migration(String),
    #[error("Storage lock is unavailable")]
    LockUnavailable,
    #[error("Vault is locked")]
    Locked,
    #[error("Database operation failed")]
    Database(#[from] rusqlite::Error),
    #[error("Storage I/O failed")]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, VaultError>;
