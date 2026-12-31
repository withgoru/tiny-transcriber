//! Recorded audio on disk and the list of meetings.

mod chunks;
mod meetings;

pub use chunks::{CHUNK_SAMPLES, Chunk, ChunkFile, ChunkFiles, TrackWriter, read_chunks};
pub use meetings::{Meeting, MeetingState, MeetingStore, Mode, resume_unfinished};

#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("the disk is full")]
    DiskFull,
    #[error("file error: {0}")]
    Io(std::io::Error),
    #[error("database error: {0}")]
    Database(rusqlite::Error),
    #[error("meeting {id} is not in the state this change needs")]
    WrongState { id: i64 },
}

impl From<std::io::Error> for StorageError {
    fn from(error: std::io::Error) -> Self {
        if error.kind() == std::io::ErrorKind::StorageFull {
            Self::DiskFull
        } else {
            Self::Io(error)
        }
    }
}

impl From<rusqlite::Error> for StorageError {
    fn from(error: rusqlite::Error) -> Self {
        if error.sqlite_error_code() == Some(rusqlite::ErrorCode::DiskFull) {
            Self::DiskFull
        } else {
            Self::Database(error)
        }
    }
}
