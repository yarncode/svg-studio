use rusqlite::{params, Connection};
use std::path::PathBuf;

pub struct AppStore {
    conn: Connection,
}

impl AppStore {
    pub fn open() -> Option<Self> {
        let path = db_path()?;
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let conn = Connection::open(path).ok()?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);",
        )
        .ok()?;
        Some(Self { conn })
    }

    pub fn get(&self, key: &str) -> Option<String> {
        self.conn
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                params![key],
                |row| row.get(0),
            )
            .ok()
    }

    pub fn set(&self, key: &str, value: &str) {
        let _ = self.conn.execute(
            "INSERT INTO settings(key, value) VALUES(?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        );
    }
}

fn db_path() -> Option<PathBuf> {
    if let Some(appdata) = std::env::var_os("APPDATA") {
        return Some(PathBuf::from(appdata).join("svg-studio").join("app.db"));
    }
    if let Some(home) = std::env::var_os("HOME") {
        return Some(
            PathBuf::from(home)
                .join(".config")
                .join("svg-studio")
                .join("app.db"),
        );
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_store_keys() {
        let Some(store) = AppStore::open() else {
            return;
        };
        if let (Ok(key), Ok(value)) = (
            std::env::var("STORE_SET_KEY"),
            std::env::var("STORE_SET_VALUE"),
        ) {
            store.set(&key, &value);
            println!("set {key}={value}");
        }
        if let Ok(key) = std::env::var("STORE_DEL_KEY") {
            let _ = store
                .conn
                .execute("DELETE FROM settings WHERE key = ?1", params![key]);
            println!("deleted {key}");
        }
    }
}
