//! A track is a directory of numbered files of 16 kHz mono signed 16-bit little-endian
//! samples. They have no header, so a chunk that was cut off is still readable.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use super::StorageError;

/// Samples in a full chunk: 30 seconds.
pub const CHUNK_SAMPLES: usize = 30 * 16_000;

const EXTENSION: &str = "pcm";

pub trait ChunkFile: Write {
    /// Makes what was written survive a power loss.
    fn sync(&mut self) -> io::Result<()>;
}

pub trait ChunkFiles {
    fn create(&mut self, index: usize) -> io::Result<Box<dyn ChunkFile>>;
}

impl ChunkFile for File {
    fn sync(&mut self) -> io::Result<()> {
        self.sync_data()
    }
}

struct Directory(PathBuf);

impl ChunkFiles for Directory {
    fn create(&mut self, index: usize) -> io::Result<Box<dyn ChunkFile>> {
        let file = File::create_new(chunk_path(&self.0, index))?;
        Ok(Box::new(file))
    }
}

fn chunk_path(dir: &Path, index: usize) -> PathBuf {
    dir.join(format!("{index:06}.{EXTENSION}"))
}

/// Appends the audio of one track. After a failed write it stays failed.
pub struct TrackWriter {
    files: Box<dyn ChunkFiles>,
    current: Option<Box<dyn ChunkFile>>,
    next_index: usize,
    filled: usize,
    failure: Option<io::ErrorKind>,
}

impl TrackWriter {
    pub fn create(dir: &Path) -> Result<Self, StorageError> {
        fs::create_dir_all(dir)?;
        Ok(Self::with_files(Directory(dir.to_owned())))
    }

    pub fn with_files(files: impl ChunkFiles + 'static) -> Self {
        Self {
            files: Box::new(files),
            current: None,
            next_index: 0,
            filled: 0,
            failure: None,
        }
    }

    /// Hands the samples to the operating system, so that they survive a crash of the app.
    pub fn append(&mut self, samples: &[i16]) -> Result<(), StorageError> {
        if let Some(kind) = self.failure {
            return Err(io::Error::from(kind).into());
        }
        self.write(samples).map_err(|error| {
            self.failure = Some(error.kind());
            error.into()
        })
    }

    pub fn sync(&mut self) -> Result<(), StorageError> {
        if let Some(file) = &mut self.current {
            file.sync()?;
        }
        Ok(())
    }

    fn write(&mut self, mut samples: &[i16]) -> io::Result<()> {
        while !samples.is_empty() {
            let file = match &mut self.current {
                Some(file) if self.filled < CHUNK_SAMPLES => file,
                current => {
                    if let Some(full) = current {
                        full.sync()?;
                    }
                    let file = self.files.create(self.next_index)?;
                    self.next_index += 1;
                    self.filled = 0;
                    current.insert(file)
                }
            };
            let (now, rest) = samples.split_at(samples.len().min(CHUNK_SAMPLES - self.filled));
            let bytes: Vec<u8> = now.iter().flat_map(|sample| sample.to_le_bytes()).collect();
            file.write_all(&bytes)?;
            self.filled += now.len();
            samples = rest;
        }
        Ok(())
    }
}

pub struct Chunk {
    pub samples: Vec<i16>,
    /// Samples of silence added at the end because audio was lost.
    pub padded: usize,
}

/// Reads a track one chunk at a time. Every chunk but the last is filled up to full
/// length, so that lost audio does not move what follows it to an earlier time.
pub fn read_chunks(
    dir: &Path,
) -> Result<impl Iterator<Item = Result<Chunk, StorageError>>, StorageError> {
    let count = chunk_count(dir)?;
    let dir = dir.to_owned();
    Ok((0..count).map(move |index| read_chunk(&dir, index, index + 1 == count)))
}

/// The number of samples [`read_chunks`] gives for a track.
pub fn track_samples(dir: &Path) -> Result<usize, StorageError> {
    let Some(last) = chunk_count(dir)?.checked_sub(1) else {
        return Ok(0);
    };
    let bytes = fs::metadata(chunk_path(dir, last))?.len();
    Ok(last * CHUNK_SAMPLES + (bytes / 2) as usize)
}

fn chunk_count(dir: &Path) -> Result<usize, StorageError> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(error.into()),
    };
    let mut count = 0;
    for entry in entries {
        let path = entry?.path();
        // Only the names `chunk_path` makes: a stray number would read as hours of silence.
        if let Some(index) = path
            .file_stem()
            .and_then(|stem| stem.to_str()?.parse::<usize>().ok())
            && index < 1_000_000
            && path == chunk_path(dir, index)
        {
            count = count.max(index + 1);
        }
    }
    Ok(count)
}

fn read_chunk(dir: &Path, index: usize, last: bool) -> Result<Chunk, StorageError> {
    let bytes = match fs::read(chunk_path(dir, index)) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(error) => return Err(error.into()),
    };
    // A trailing odd byte is half a sample from an interrupted write.
    let (pairs, _) = bytes.as_chunks::<2>();
    let mut samples: Vec<i16> = pairs.iter().map(|pair| i16::from_le_bytes(*pair)).collect();
    let padded = if last {
        0
    } else {
        CHUNK_SAMPLES.saturating_sub(samples.len())
    };
    samples.resize(samples.len() + padded, 0);
    Ok(Chunk { samples, padded })
}
