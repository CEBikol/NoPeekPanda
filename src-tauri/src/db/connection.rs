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
        || matches!(storage_name, "." | "..")
        || storage_name.ends_with(['.', ' '])
        || storage_name
            .chars()
            .any(|character| character.is_control() || matches!(character, '/' | '\\' | ':'))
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

    let cipher_status = conn.query_row("PRAGMA cipher_status", [], |row| {
        Ok(match row.get_ref(0)? {
            rusqlite::types::ValueRef::Integer(value) => value == 1,
            rusqlite::types::ValueRef::Text(value) => value == b"1",
            _ => false,
        })
    })?;
    if !cipher_status {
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
    reserve_new_file(&temporary_path)?;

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
    if let Err(error) = export_result {
        let _ = fs::remove_file(&temporary_path);
        return Err(error);
    }
    if let Err(error) = detach_result {
        let _ = fs::remove_file(&temporary_path);
        return Err(VaultError::Database(error));
    }

    let migration_result = (|| -> Result<Connection> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&temporary_path, fs::Permissions::from_mode(0o600))?;
        }

        let migrated = open_with_format(&temporary_path, master_password, CipherFormat::Current)?;
        drop(migrated);
        fs::OpenOptions::new()
            .write(true)
            .open(&temporary_path)?
            .sync_all()?;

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::operations;

    const PASSWORD: &str = "correct horse battery staple";
    const PLAINTEXT_PASSWORD: &str = "not-present-in-the-vault-file";

    fn secret(password: &str) -> Secret<String> {
        Secret::new(Box::new(password.to_string()))
    }

    fn create_legacy_storage(path: &Path) -> Result<()> {
        let connection = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE,
        )?;
        setup_encryption(&connection, &secret(PASSWORD), CipherFormat::Legacy)?;
        connection.execute_batch(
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
        operations::add_password(
            &connection,
            "legacy.example",
            "legacy-user",
            PLAINTEXT_PASSWORD,
        )?;
        verify_integrity(&connection)?;
        Ok(())
    }

    fn contains_bytes(buffer: &[u8], needle: &[u8]) -> bool {
        buffer.windows(needle.len()).any(|window| window == needle)
    }

    #[test]
    fn creates_encrypted_current_storage() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("current.db");
        let connection = create_new_storage(&path, secret(PASSWORD))?;
        operations::add_password(
            &connection,
            "example.com",
            "user@example.com",
            PLAINTEXT_PASSWORD,
        )?;

        assert_eq!(storage_version(&connection)?, CURRENT_STORAGE_VERSION);
        let kdf_iter =
            connection.query_row("PRAGMA kdf_iter", [], |row| row.get::<_, String>(0))?;
        assert_eq!(kdf_iter, CURRENT_KDF_ITER.to_string());
        let secure_delete =
            connection.query_row("PRAGMA secure_delete", [], |row| row.get::<_, u32>(0))?;
        assert_eq!(secure_delete, 1);
        drop(connection);

        let encrypted = fs::read(&path)?;
        assert!(!contains_bytes(&encrypted, PLAINTEXT_PASSWORD.as_bytes()));
        assert!(!contains_bytes(&encrypted, b"user@example.com"));

        let reopened = open_with_format(&path, &secret(PASSWORD), CipherFormat::Current)?;
        let entry = operations::get_password(&reopened, 1)?;
        assert_eq!(entry.site, "example.com");
        assert_eq!(entry.password, PLAINTEXT_PASSWORD);
        Ok(())
    }

    #[test]
    fn migrates_legacy_storage_without_losing_entries() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("legacy.db");
        create_legacy_storage(&path)?;

        let migrated = open_existing_storage(&path, secret(PASSWORD))?;
        assert_eq!(storage_version(&migrated)?, CURRENT_STORAGE_VERSION);
        let kdf_iter = migrated.query_row("PRAGMA kdf_iter", [], |row| row.get::<_, String>(0))?;
        assert_eq!(kdf_iter, CURRENT_KDF_ITER.to_string());
        let entry = operations::get_password(&migrated, 1)?;
        assert_eq!(entry.site, "legacy.example");
        assert_eq!(entry.login, "legacy-user");
        assert_eq!(entry.password, PLAINTEXT_PASSWORD);
        drop(migrated);

        assert!(!auxiliary_path(&path, MIGRATION_SUFFIX).exists());
        assert!(!auxiliary_path(&path, BACKUP_SUFFIX).exists());
        let current = open_with_format(&path, &secret(PASSWORD), CipherFormat::Current)?;
        assert_eq!(operations::list_services(&current)?.len(), 1);
        drop(current);
        assert!(open_with_format(&path, &secret(PASSWORD), CipherFormat::Legacy).is_err());
        Ok(())
    }

    #[test]
    fn rejects_wrong_password_and_preserves_original() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("wrong-password.db");
        create_legacy_storage(&path)?;
        let original = fs::read(&path)?;

        let result = open_existing_storage(&path, secret("definitely incorrect"));
        assert!(matches!(
            result,
            Err(VaultError::InvalidPasswordOrCorrupted)
        ));
        assert_eq!(fs::read(&path)?, original);

        let legacy = open_with_format(&path, &secret(PASSWORD), CipherFormat::Legacy)?;
        assert_eq!(operations::list_services(&legacy)?.len(), 1);
        Ok(())
    }

    #[test]
    fn does_not_overwrite_an_existing_file() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("existing.db");
        fs::write(&path, b"existing contents")?;

        let result = create_new_storage(&path, secret(PASSWORD));
        assert!(matches!(result, Err(VaultError::AlreadyExists)));
        assert_eq!(fs::read(&path)?, b"existing contents");
        Ok(())
    }

    #[test]
    fn rejects_paths_outside_the_vault_directory() {
        let directory = Path::new("/vaults");
        for name in [
            "../outside",
            "/absolute/path",
            "folder/nested",
            "folder\\nested",
            ".",
            "..",
            "name ",
            "C:drive",
            "CON",
            "LPT1",
        ] {
            assert!(storage_path(directory, name).is_err(), "accepted {name:?}");
        }

        assert!(storage_path(directory, "Мой сейф").is_ok());
        assert!(storage_path(directory, "vault-1_test (main)").is_ok());
        assert!(storage_path(directory, ".hidden").is_ok());
        assert!(storage_path(directory, "Old vault #1!").is_ok());
    }

    #[test]
    fn recovers_interrupted_legacy_migration() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("interrupted.db");
        create_legacy_storage(&path)?;
        fs::rename(&path, auxiliary_path(&path, BACKUP_SUFFIX))?;
        fs::write(
            auxiliary_path(&path, MIGRATION_SUFFIX),
            b"partial migration",
        )?;

        let migrated = open_existing_storage(&path, secret(PASSWORD))?;
        let entry = operations::get_password(&migrated, 1)?;
        assert_eq!(entry.password, PLAINTEXT_PASSWORD);
        assert_eq!(storage_version(&migrated)?, CURRENT_STORAGE_VERSION);
        assert!(!auxiliary_path(&path, MIGRATION_SUFFIX).exists());
        assert!(!auxiliary_path(&path, BACKUP_SUFFIX).exists());
        Ok(())
    }

    #[test]
    fn rejects_corrupted_storage() -> Result<()> {
        use std::io::{Seek, SeekFrom, Write};

        let directory = tempfile::tempdir()?;
        let path = directory.path().join("corrupted.db");
        let connection = create_new_storage(&path, secret(PASSWORD))?;
        operations::add_password(&connection, "example.com", "user", "secret")?;
        drop(connection);

        let mut file = fs::OpenOptions::new().write(true).open(&path)?;
        file.seek(SeekFrom::Start(128))?;
        file.write_all(&[0xA5, 0x5A, 0xFF, 0x00])?;
        drop(file);

        let result = open_existing_storage(&path, secret(PASSWORD));
        assert!(matches!(
            result,
            Err(VaultError::InvalidPasswordOrCorrupted)
        ));
        Ok(())
    }
}
