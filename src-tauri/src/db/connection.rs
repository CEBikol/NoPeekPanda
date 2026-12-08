use super::error::{Result, VaultError};
use rusqlite::{Connection, OpenFlags, params};
use secrecy::{ExposeSecret, SecretBox as Secret};
use std::fs;
use std::path::{Path, PathBuf};

const CURRENT_STORAGE_VERSION: i32 = 2;
const CURRENT_KDF_ITER: u32 = 256_000;
const LEGACY_KDF_ITER: u32 = 64_000;
const MIGRATION_SUFFIX: &str = ".npp-migrating";
const BACKUP_SUFFIX: &str = ".npp-backup";

#[derive(Clone, Copy)]
enum CipherFormat {
    Current,
    Legacy,
}

impl CipherFormat {
    fn kdf_iter(self) -> u32 {
        match self {
            Self::Current => CURRENT_KDF_ITER,
            Self::Legacy => LEGACY_KDF_ITER,
        }
    }
}

pub fn storage_path(vault_dir: &Path, storage_name: &str) -> Result<PathBuf> {
    if storage_name.is_empty()
        || storage_name.len() > 128
        || storage_name.trim() != storage_name
        || storage_name.starts_with('.')
        || storage_name.ends_with(['.', ' '])
        || !storage_name.chars().all(|character| {
            character.is_alphanumeric() || matches!(character, ' ' | '-' | '_' | '.' | '(' | ')')
        })
    {
        return Err(VaultError::InvalidStorageName);
    }

    let base_name = storage_name
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    let windows_reserved = matches!(base_name.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || base_name
            .strip_prefix("COM")
            .or_else(|| base_name.strip_prefix("LPT"))
            .is_some_and(|suffix| {
                matches!(suffix, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9")
            });

    if windows_reserved {
        return Err(VaultError::InvalidStorageName);
    }

    Ok(vault_dir.join(format!("{storage_name}.db")))
}

pub fn create_new_storage<P: AsRef<Path>>(
    path: P,
    master_password: Secret<String>,
) -> Result<Connection> {
    let path = path.as_ref();

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    reserve_new_file(path)?;

    let result = (|| {
        let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        setup_encryption(&conn, &master_password, CipherFormat::Current)?;
        initialize_storage_schema(&conn)?;
        verify_integrity(&conn)?;
        Ok(conn)
    })();

    if result.is_err() {
        let _ = fs::remove_file(path);
    }

    result
}

pub fn open_existing_storage<P: AsRef<Path>>(
    path: P,
    master_password: Secret<String>,
) -> Result<Connection> {
    let path = path.as_ref();
    recover_interrupted_migration(path)?;
    ensure_regular_file(path)?;

    match open_with_format(path, &master_password, CipherFormat::Current) {
        Ok(conn) => {
            remove_interrupted_backup(path)?;
            Ok(conn)
        }
        Err(VaultError::UnsupportedVersion(version)) => {
            Err(VaultError::UnsupportedVersion(version))
        }
        Err(_) => {
            let legacy = open_with_format(path, &master_password, CipherFormat::Legacy)
                .map_err(|_| VaultError::InvalidPasswordOrCorrupted)?;
            migrate_storage(legacy, path, &master_password)
        }
    }
}

fn reserve_new_file(path: &Path) -> Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);

    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }

    options.open(path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::AlreadyExists {
            VaultError::AlreadyExists
        } else {
            VaultError::Io(error)
        }
    })?;
    Ok(())
}

fn ensure_regular_file(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_file() => Ok(()),
        Ok(_) => Err(VaultError::NotAFile),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Err(VaultError::NotFound),
        Err(error) => Err(VaultError::Io(error)),
    }
}

fn open_with_format(
    path: &Path,
    master_password: &Secret<String>,
    format: CipherFormat,
) -> Result<Connection> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    setup_encryption(&conn, master_password, format)?;
    verify_integrity(&conn)?;
    validate_schema(&conn)?;

    let version = storage_version(&conn)?;
    match (format, version) {
        (CipherFormat::Current, CURRENT_STORAGE_VERSION) => {}
        (CipherFormat::Current, 0) => {
            conn.pragma_update(None, "user_version", CURRENT_STORAGE_VERSION)?;
        }
        (CipherFormat::Legacy, 0 | 1) => {}
        (_, version) => return Err(VaultError::UnsupportedVersion(version)),
    }

    Ok(conn)
}

fn setup_encryption(
    conn: &Connection,
    master_password: &Secret<String>,
    format: CipherFormat,
) -> Result<()> {
    conn.pragma_update(None, "key", master_password.expose_secret().as_str())?;
    conn.pragma_update(None, "cipher_page_size", 4096_u32)?;
    conn.pragma_update(None, "kdf_iter", format.kdf_iter())?;
    conn.pragma_update(None, "cipher_hmac_algorithm", "HMAC_SHA512")?;
    conn.pragma_update(None, "cipher_kdf_algorithm", "PBKDF2_HMAC_SHA512")?;
    conn.pragma_update(None, "cipher_memory_security", "ON")?;
    conn.pragma_update(None, "secure_delete", "ON")?;

    let cipher_status = conn.query_row("PRAGMA cipher_status", [], |row| row.get::<_, i32>(0))?;
    if cipher_status != 1 {
        return Err(VaultError::InvalidPasswordOrCorrupted);
    }

    Ok(())
}

fn initialize_storage_schema(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        r#"
        CREATE TABLE passwords (
            id INTEGER PRIMARY KEY,
            site TEXT NOT NULL,
            login TEXT NOT NULL,
            password TEXT NOT NULL
        );
        CREATE INDEX idx_site ON passwords(site);
        "#,
    )?;
    conn.pragma_update(None, "user_version", CURRENT_STORAGE_VERSION)?;
    Ok(())
}

fn validate_schema(conn: &Connection) -> Result<()> {
    conn.execute_batch("SELECT id, site, login, password FROM passwords LIMIT 0;")?;
    Ok(())
}

fn storage_version(conn: &Connection) -> Result<i32> {
    Ok(conn.query_row("PRAGMA user_version", [], |row| row.get(0))?)
}

pub fn verify_integrity(conn: &Connection) -> Result<()> {
    let mut statement = conn.prepare("PRAGMA integrity_check")?;
    let reports = statement
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<std::result::Result<Vec<_>, _>>()?;

    if reports.len() != 1 || reports[0] != "ok" {
        return Err(VaultError::Integrity(reports.join("; ")));
    }

    let mut statement = conn.prepare("PRAGMA cipher_integrity_check")?;
    let reports = statement
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<std::result::Result<Vec<_>, _>>()?;

    if reports.is_empty() {
        Ok(())
    } else {
        Err(VaultError::Integrity(reports.join("; ")))
    }
}

fn migrate_storage(
    legacy: Connection,
    path: &Path,
    master_password: &Secret<String>,
) -> Result<Connection> {
    let temporary_path = auxiliary_path(path, MIGRATION_SUFFIX);
    let backup_path = auxiliary_path(path, BACKUP_SUFFIX);

    if temporary_path.exists() {
        fs::remove_file(&temporary_path)?;
    }
    if backup_path.exists() {
        fs::remove_file(&backup_path)?;
    }

    let temporary = temporary_path
        .to_str()
        .ok_or_else(|| VaultError::Migration("Storage path must be valid UTF-8".to_string()))?;

    let export_result = (|| -> Result<()> {
        legacy.execute(
            "ATTACH DATABASE ?1 AS npp_migration KEY ?2",
            params![temporary, master_password.expose_secret().as_str()],
        )?;
        legacy.execute_batch(&format!(
            r#"
            PRAGMA npp_migration.cipher_page_size = 4096;
            PRAGMA npp_migration.kdf_iter = {CURRENT_KDF_ITER};
            PRAGMA npp_migration.cipher_hmac_algorithm = HMAC_SHA512;
            PRAGMA npp_migration.cipher_kdf_algorithm = PBKDF2_HMAC_SHA512;
            PRAGMA npp_migration.cipher_memory_security = ON;
            PRAGMA npp_migration.secure_delete = ON;
            "#
        ))?;
        legacy.query_row("SELECT sqlcipher_export('npp_migration')", [], |_| Ok(()))?;
        legacy.pragma_update(
            Some("npp_migration"),
            "user_version",
            CURRENT_STORAGE_VERSION,
        )?;
        Ok(())
    })();

    let detach_result = legacy.execute("DETACH DATABASE npp_migration", []);
    drop(legacy);
    export_result?;
    detach_result?;

    let migration_result = (|| -> Result<Connection> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&temporary_path, fs::Permissions::from_mode(0o600))?;
        }

        let migrated = open_with_format(&temporary_path, master_password, CipherFormat::Current)?;
        drop(migrated);
        fs::File::open(&temporary_path)?.sync_all()?;

        fs::rename(path, &backup_path)?;
        if let Err(error) = fs::rename(&temporary_path, path) {
            fs::rename(&backup_path, path)?;
            return Err(VaultError::Io(error));
        }
        fs::remove_file(&backup_path)?;
        open_with_format(path, master_password, CipherFormat::Current)
    })();

    if migration_result.is_err() {
        let _ = fs::remove_file(&temporary_path);
    }

    migration_result
}

fn auxiliary_path(path: &Path, suffix: &str) -> PathBuf {
    let mut value = path.as_os_str().to_os_string();
    value.push(suffix);
    PathBuf::from(value)
}

fn recover_interrupted_migration(path: &Path) -> Result<()> {
    let backup_path = auxiliary_path(path, BACKUP_SUFFIX);
    if !path.exists() && backup_path.is_file() {
        fs::rename(backup_path, path)?;
    }
    Ok(())
}

fn remove_interrupted_backup(path: &Path) -> Result<()> {
    let backup_path = auxiliary_path(path, BACKUP_SUFFIX);
    if backup_path.exists() {
        fs::remove_file(backup_path)?;
    }
    Ok(())
}
