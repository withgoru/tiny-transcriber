use std::path::Path;

use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ValueRef};
use rusqlite::{Connection, Row, params};

use super::StorageError;

const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS meetings (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        title TEXT NOT NULL,
        mode TEXT NOT NULL,
        state TEXT NOT NULL,
        error TEXT,
        created_at INTEGER NOT NULL DEFAULT (unixepoch())
    );
    PRAGMA user_version = 1;
";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    Online,
    InPerson,
}

impl Mode {
    fn as_str(self) -> &'static str {
        match self {
            Self::Online => "online",
            Self::InPerson => "in_person",
        }
    }
}

impl FromSql for Mode {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        match value.as_str()? {
            "online" => Ok(Self::Online),
            "in_person" => Ok(Self::InPerson),
            other => Err(FromSqlError::Other(format!("unknown mode {other}").into())),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MeetingState {
    Recording,
    Transcribing,
    Done,
    Failed,
}

impl MeetingState {
    fn as_str(self) -> &'static str {
        match self {
            Self::Recording => "recording",
            Self::Transcribing => "transcribing",
            Self::Done => "done",
            Self::Failed => "failed",
        }
    }
}

impl FromSql for MeetingState {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        match value.as_str()? {
            "recording" => Ok(Self::Recording),
            "transcribing" => Ok(Self::Transcribing),
            "done" => Ok(Self::Done),
            "failed" => Ok(Self::Failed),
            other => Err(FromSqlError::Other(format!("unknown state {other}").into())),
        }
    }
}

#[derive(Debug)]
pub struct Meeting {
    pub id: i64,
    pub title: String,
    pub mode: Mode,
    pub state: MeetingState,
    pub error: Option<String>,
}

impl Meeting {
    fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get("id")?,
            title: row.get("title")?,
            mode: row.get("mode")?,
            state: row.get("state")?,
            error: row.get("error")?,
        })
    }
}

pub struct MeetingStore {
    db: Connection,
}

impl MeetingStore {
    pub fn open(path: &Path) -> Result<Self, StorageError> {
        let db = Connection::open(path)?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        db.execute_batch(SCHEMA)?;
        Ok(Self { db })
    }

    /// Adds a meeting that is being recorded.
    pub fn create(&self, title: &str, mode: Mode) -> Result<i64, StorageError> {
        self.db.execute(
            "INSERT INTO meetings (title, mode, state) VALUES (?1, ?2, ?3)",
            params![title, mode.as_str(), MeetingState::Recording.as_str()],
        )?;
        Ok(self.db.last_insert_rowid())
    }

    pub fn meeting(&self, id: i64) -> Result<Meeting, StorageError> {
        let meeting = self.db.query_row(
            "SELECT * FROM meetings WHERE id = ?1",
            [id],
            Meeting::from_row,
        )?;
        Ok(meeting)
    }

    /// Meetings whose recording or transcription was not completed, oldest first.
    pub fn unfinished(&self) -> Result<Vec<Meeting>, StorageError> {
        let mut query = self.db.prepare(
            "SELECT * FROM meetings WHERE state IN ('recording', 'transcribing') ORDER BY id",
        )?;
        let meetings = query
            .query_map([], Meeting::from_row)?
            .collect::<Result<_, _>>()?;
        Ok(meetings)
    }

    pub fn finish_recording(&self, id: i64) -> Result<(), StorageError> {
        self.change(
            id,
            MeetingState::Recording,
            MeetingState::Transcribing,
            None,
        )
    }

    pub fn mark_done(&self, id: i64) -> Result<(), StorageError> {
        self.change(id, MeetingState::Transcribing, MeetingState::Done, None)
    }

    pub fn mark_failed(&self, id: i64, error: &str) -> Result<(), StorageError> {
        self.change(
            id,
            MeetingState::Transcribing,
            MeetingState::Failed,
            Some(error),
        )
    }

    pub fn retry(&self, id: i64) -> Result<(), StorageError> {
        self.change(id, MeetingState::Failed, MeetingState::Transcribing, None)
    }

    fn change(
        &self,
        id: i64,
        from: MeetingState,
        to: MeetingState,
        error: Option<&str>,
    ) -> Result<(), StorageError> {
        let changed = self.db.execute(
            "UPDATE meetings SET state = ?1, error = ?2 WHERE id = ?3 AND state = ?4",
            params![to.as_str(), error, id, from.as_str()],
        )?;
        if changed == 0 {
            return Err(StorageError::WrongState { id });
        }
        Ok(())
    }
}

/// Transcribes what an earlier run of the app left unfinished. Call it at startup only:
/// while the app is recording, that meeting is unfinished too.
pub fn resume_unfinished(
    store: &MeetingStore,
    mut transcribe: impl FnMut(&Meeting) -> Result<(), String>,
) -> Result<(), StorageError> {
    for mut meeting in store.unfinished()? {
        if meeting.state == MeetingState::Recording {
            store.finish_recording(meeting.id)?;
            meeting.state = MeetingState::Transcribing;
        }
        match transcribe(&meeting) {
            Ok(()) => store.mark_done(meeting.id)?,
            Err(error) => store.mark_failed(meeting.id, &error)?,
        }
    }
    Ok(())
}
