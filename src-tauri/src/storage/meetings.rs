use std::path::Path;

use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ValueRef};
use rusqlite::{Connection, Row, params};
use serde::Serialize;

use super::StorageError;
use crate::capture::Report;

/// Each entry upgrades the database by one `user_version`. Never edit a released entry.
const MIGRATIONS: [&str; 4] = [
    "CREATE TABLE IF NOT EXISTS meetings (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        title TEXT NOT NULL,
        mode TEXT NOT NULL,
        state TEXT NOT NULL,
        error TEXT,
        created_at INTEGER NOT NULL DEFAULT (unixepoch())
    );",
    "CREATE TABLE segments (
        meeting_id INTEGER NOT NULL REFERENCES meetings (id) ON DELETE CASCADE,
        track TEXT NOT NULL,
        start_s REAL NOT NULL,
        end_s REAL NOT NULL,
        text TEXT NOT NULL,
        PRIMARY KEY (meeting_id, track, start_s)
    );",
    "CREATE TABLE gaps (
        meeting_id INTEGER NOT NULL REFERENCES meetings (id) ON DELETE CASCADE,
        track TEXT NOT NULL,
        start_s REAL NOT NULL,
        len_s REAL NOT NULL
    );
    ALTER TABLE meetings ADD COLUMN overflows INTEGER NOT NULL DEFAULT 0;",
    "ALTER TABLE meetings ADD COLUMN phrases TEXT NOT NULL DEFAULT '';",
];

fn migrate(db: &mut Connection) -> Result<(), StorageError> {
    let version: u32 = db.pragma_query_value(None, "user_version", |row| row.get(0))?;
    let Some(pending) = MIGRATIONS.get(version as usize..) else {
        return Err(StorageError::NewerDatabase);
    };
    let change = db.transaction()?;
    for migration in pending {
        change.execute_batch(migration)?;
    }
    change.pragma_update(None, "user_version", MIGRATIONS.len() as u32)?;
    change.commit()?;
    Ok(())
}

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

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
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
    /// Seconds since 1970.
    pub created_at: i64,
}

impl Meeting {
    fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get("id")?,
            title: row.get("title")?,
            mode: row.get("mode")?,
            state: row.get("state")?,
            error: row.get("error")?,
            created_at: row.get("created_at")?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Track {
    Mic,
    System,
}

impl Track {
    pub fn dir_name(self) -> &'static str {
        match self {
            Self::Mic => "mic",
            Self::System => "system",
        }
    }
}

impl Track {
    fn as_str(self) -> &'static str {
        self.dir_name()
    }
}

impl FromSql for Track {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        match value.as_str()? {
            "mic" => Ok(Self::Mic),
            "system" => Ok(Self::System),
            other => Err(FromSqlError::Other(format!("unknown track {other}").into())),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct Segment {
    pub track: Track,
    #[serde(rename = "start_s")]
    pub start: f64,
    #[serde(rename = "end_s")]
    pub end: f64,
    pub text: String,
}

pub struct MeetingStore {
    db: Connection,
}

impl MeetingStore {
    pub fn open(path: &Path) -> Result<Self, StorageError> {
        let mut db = Connection::open(path)?;
        migrate(&mut db)?;
        db.pragma_update(None, "journal_mode", "WAL")?;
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

    /// All meetings, newest first.
    pub fn meetings(&self) -> Result<Vec<Meeting>, StorageError> {
        let mut query = self.db.prepare("SELECT * FROM meetings ORDER BY id DESC")?;
        let meetings = query
            .query_map([], Meeting::from_row)?
            .collect::<Result<_, _>>()?;
        Ok(meetings)
    }

    /// Takes back a meeting whose recording never started.
    pub fn delete_unrecorded(&self, id: i64) -> Result<(), StorageError> {
        self.db.execute(
            "DELETE FROM meetings WHERE id = ?1 AND state = 'recording'",
            [id],
        )?;
        Ok(())
    }

    /// Stores what is known to be missing from a recording.
    pub fn save_report(&self, id: i64, track: Track, report: &Report) -> Result<(), StorageError> {
        for gap in &report.gaps {
            // Gaps count samples at 16 kHz.
            self.db.execute(
                "INSERT INTO gaps (meeting_id, track, start_s, len_s) VALUES (?1, ?2, ?3, ?4)",
                params![
                    id,
                    track.as_str(),
                    gap.start as f64 / 16_000.0,
                    gap.len as f64 / 16_000.0
                ],
            )?;
        }
        self.db.execute(
            "UPDATE meetings SET overflows = overflows + ?1 WHERE id = ?2",
            params![report.overflows as i64, id],
        )?;
        Ok(())
    }

    /// Names and terms to listen for. None of them may contain a line break.
    pub fn set_phrases(&self, id: i64, phrases: &[String]) -> Result<(), StorageError> {
        self.db.execute(
            "UPDATE meetings SET phrases = ?1 WHERE id = ?2",
            params![phrases.join("\n"), id],
        )?;
        Ok(())
    }

    pub fn phrases(&self, id: i64) -> Result<Vec<String>, StorageError> {
        let joined: String =
            self.db
                .query_row("SELECT phrases FROM meetings WHERE id = ?1", [id], |row| {
                    row.get(0)
                })?;
        Ok(joined.lines().map(str::to_owned).collect())
    }

    pub fn lost_seconds(&self, id: i64) -> Result<f64, StorageError> {
        let seconds = self.db.query_row(
            "SELECT total(len_s) FROM gaps WHERE meeting_id = ?1",
            [id],
            |row| row.get(0),
        )?;
        Ok(seconds)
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

    /// Stores a segment. One that starts where a stored one of the track does replaces it.
    pub fn add_segment(&self, id: i64, segment: &Segment) -> Result<(), StorageError> {
        self.db.execute(
            "INSERT OR REPLACE INTO segments (meeting_id, track, start_s, end_s, text)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                id,
                segment.track.as_str(),
                segment.start,
                segment.end,
                segment.text
            ],
        )?;
        Ok(())
    }

    /// The segments of all tracks in the order they were spoken.
    pub fn segments(&self, id: i64) -> Result<Vec<Segment>, StorageError> {
        let mut query = self
            .db
            .prepare("SELECT * FROM segments WHERE meeting_id = ?1 ORDER BY start_s, track")?;
        let segments = query
            .query_map([id], |row| {
                Ok(Segment {
                    track: row.get("track")?,
                    start: row.get("start_s")?,
                    end: row.get("end_s")?,
                    text: row.get("text")?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(segments)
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
