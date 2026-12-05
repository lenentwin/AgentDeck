use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use rusqlite::{Connection, OptionalExtension, params};

#[derive(Clone, Debug)]
pub struct Session {
    pub id: String,
    pub title: String,
    pub thread: Option<String>,
    pub account: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persists_thread_binding_and_pages_in_order() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let database = folder.path().join("test.sqlite3");
        let db = Storage::open(&database)?;
        db.add_project(folder.path())?;
        let session = db.create_session(folder.path())?;
        db.bind(&session.id, Some("thread-id"), "profile-id")?;
        for number in 0..(PAGE + 4) {
            db.add(
                &session.id,
                &Entry::new("user", "You", format!("Message {number}")),
            )?;
        }
        drop(db);

        let db = Storage::open(&database)?;
        let loaded = db.sessions(folder.path())?.remove(0);
        assert_eq!(loaded.thread.as_deref(), Some("thread-id"));
        assert_eq!(loaded.account.as_deref(), Some("profile-id"));
        assert_eq!(loaded.title, "Message 0");
        let recent = db.page(&loaded.id, i64::MAX)?;
        assert_eq!(recent.len(), PAGE);
        assert_eq!(recent[0].1.body, "Message 4");
        let older = db.page(&loaded.id, recent[0].0)?;
        assert_eq!(older.len(), 4);
        assert_eq!(older[3].1.body, "Message 3");
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub kind: String,
    pub title: String,
    pub body: String,
}

impl Entry {
    pub fn new(kind: &str, title: impl Into<String>, body: impl Into<String>) -> Self {
        Self {
            kind: kind.into(),
            title: title.into(),
            body: body.into(),
        }
    }
}

pub const PAGE: usize = 32;

pub struct Storage(Connection);

impl Storage {
    pub fn open(path: &Path) -> Result<Self> {
        let db = Connection::open(path)?;
        db.execute_batch(
            "PRAGMA foreign_keys=ON;
             PRAGMA journal_mode=WAL;
             CREATE TABLE IF NOT EXISTS projects (
                root TEXT PRIMARY KEY, touched INTEGER NOT NULL DEFAULT (unixepoch())
             );
             CREATE TABLE IF NOT EXISTS sessions (
                id TEXT PRIMARY KEY, root TEXT NOT NULL REFERENCES projects(root),
                title TEXT NOT NULL, thread TEXT, account TEXT, touched INTEGER NOT NULL DEFAULT (unixepoch())
             );
             CREATE TABLE IF NOT EXISTS entries (
                id INTEGER PRIMARY KEY, session TEXT NOT NULL REFERENCES sessions(id),
                kind TEXT NOT NULL, title TEXT NOT NULL, body TEXT NOT NULL
             );
             CREATE INDEX IF NOT EXISTS entries_session ON entries(session, id DESC);
             CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);",
        )?;
        Ok(Self(db))
    }

    pub fn projects(&self) -> Result<Vec<PathBuf>> {
        let mut query = self
            .0
            .prepare("SELECT root FROM projects ORDER BY touched DESC, root")?;
        Ok(query
            .query_map([], |row| row.get::<_, String>(0).map(PathBuf::from))?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn add_project(&self, root: &Path) -> Result<()> {
        self.0.execute(
            "INSERT INTO projects(root) VALUES(?1)
             ON CONFLICT(root) DO UPDATE SET touched=unixepoch()",
            [root
                .to_str()
                .context("Project path is not representable as UTF-8")?],
        )?;
        Ok(())
    }

    pub fn sessions(&self, root: &Path) -> Result<Vec<Session>> {
        let mut query = self.0.prepare(
            "SELECT id, title, thread, account FROM sessions WHERE root=?1 ORDER BY touched DESC, rowid DESC",
        )?;
        Ok(query
            .query_map([root.to_string_lossy().as_ref()], |row| {
                Ok(Session {
                    id: row.get(0)?,
                    title: row.get(1)?,
                    thread: row.get(2)?,
                    account: row.get(3)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn create_session(&self, root: &Path) -> Result<Session> {
        let id = uuid::Uuid::new_v4().to_string();
        self.0.execute(
            "INSERT INTO sessions(id,root,title) VALUES (?1,?2,'New task')",
            params![id, root.to_string_lossy().as_ref()],
        )?;
        Ok(Session {
            id,
            title: "New task".into(),
            thread: None,
            account: None,
        })
    }

    pub fn bind(&self, session: &str, thread: Option<&str>, account: &str) -> Result<()> {
        self.0.execute(
            "UPDATE sessions SET thread=?1,account=?2 WHERE id=?3",
            params![thread, account, session],
        )?;
        Ok(())
    }

    pub fn add(&self, session: &str, entry: &Entry) -> Result<()> {
        let tx = self.0.unchecked_transaction()?;
        tx.execute(
            "INSERT INTO entries(session,kind,title,body) VALUES(?1,?2,?3,?4)",
            params![session, entry.kind, entry.title, entry.body],
        )?;
        if entry.kind == "user" {
            let title = entry.body.split_whitespace().collect::<Vec<_>>().join(" ");
            let title: String = title.chars().take(55).collect();
            tx.execute(
                "UPDATE sessions SET title=CASE WHEN title='New task' THEN ?1 ELSE title END,
                 touched=unixepoch() WHERE id=?2",
                params![title, session],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn page(&self, session: &str, before: i64) -> Result<Vec<(i64, Entry)>> {
        let mut query = self.0.prepare(
            "SELECT id,kind,title,body FROM entries WHERE session=?1 AND id<?2
             ORDER BY id DESC LIMIT ?3",
        )?;
        let mut rows: Vec<_> = query
            .query_map(params![session, before, PAGE as i64], |row| {
                Ok((
                    row.get(0)?,
                    Entry::new(
                        &row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                    ),
                ))
            })?
            .collect::<rusqlite::Result<_>>()?;
        rows.reverse();
        Ok(rows)
    }

    pub fn setting(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .0
            .query_row("SELECT value FROM settings WHERE key=?1", [key], |r| {
                r.get(0)
            })
            .optional()?)
    }

    pub fn set(&self, key: &str, value: &str) -> Result<()> {
        self.0.execute(
            "INSERT INTO settings(key,value) VALUES(?1,?2)
             ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            [key, value],
        )?;
        Ok(())
    }
}
