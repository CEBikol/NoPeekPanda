use super::error::{Result, VaultError};
use rusqlite::{Connection, params};
use serde::Serialize;
use zeroize::Zeroize;

const MAX_SITE_LENGTH: usize = 512;
const MAX_LOGIN_LENGTH: usize = 1_024;
const MAX_PASSWORD_LENGTH: usize = 65_536;

#[derive(Serialize)]
pub struct ServiceSummary {
    pub id: i64,
    pub site: String,
    pub login: String,
}

#[derive(Serialize)]
pub struct PasswordEntry {
    pub id: i64,
    pub site: String,
    pub login: String,
    pub password: String,
}

impl Drop for PasswordEntry {
    fn drop(&mut self) {
        self.password.zeroize();
    }
}

pub fn list_services(conn: &Connection) -> Result<Vec<ServiceSummary>> {
    let mut statement = conn.prepare("SELECT id, site, login FROM passwords ORDER BY site, id")?;
    let rows = statement.query_map([], |row| {
        Ok(ServiceSummary {
            id: row.get(0)?,
            site: row.get(1)?,
            login: row.get(2)?,
        })
    })?;

    let mut services = Vec::new();
    for row in rows {
        services.push(row?);
    }
    Ok(services)
}

pub fn get_password(conn: &Connection, id: i64) -> Result<PasswordEntry> {
    conn.query_row(
        "SELECT id, site, login, password FROM passwords WHERE id = ?1",
        params![id],
        |row| {
            Ok(PasswordEntry {
                id: row.get(0)?,
                site: row.get(1)?,
                login: row.get(2)?,
                password: row.get(3)?,
            })
        },
    )
    .map_err(|error| match error {
        rusqlite::Error::QueryReturnedNoRows => VaultError::EntryNotFound,
        error => VaultError::Database(error),
    })
}

pub fn add_password(conn: &Connection, site: &str, login: &str, password: &str) -> Result<i64> {
    if site.is_empty()
        || login.is_empty()
        || password.is_empty()
        || site.len() > MAX_SITE_LENGTH
        || login.len() > MAX_LOGIN_LENGTH
        || password.len() > MAX_PASSWORD_LENGTH
        || site.chars().any(char::is_control)
        || login.chars().any(char::is_control)
        || password.chars().any(char::is_control)
    {
        return Err(VaultError::InvalidEntry);
    }

    conn.execute(
        "INSERT INTO passwords (site, login, password) VALUES (?1, ?2, ?3)",
        params![site, login, password],
    )?;

    Ok(conn.last_insert_rowid())
}

pub fn delete_password(conn: &Connection, id: i64) -> Result<()> {
    let deleted = conn.execute("DELETE FROM passwords WHERE id = ?1", params![id])?;
    if deleted == 0 {
        return Err(VaultError::EntryNotFound);
    }
    Ok(())
}
