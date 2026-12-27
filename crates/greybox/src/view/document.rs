//! An open file of the real checkout, in its translated form.

use std::fs::{File, Metadata};
use std::io;
use std::os::unix::fs::{FileExt, MetadataExt};
use std::time::SystemTime;

/// Identifies one version of a file on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    file: (u64, u64),
    size: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}

impl From<&Metadata> for Stamp {
    fn from(metadata: &Metadata) -> Self {
        Self {
            file: (metadata.dev(), metadata.ino()),
            size: metadata.size(),
            modified: (metadata.mtime(), metadata.mtime_nsec()),
            changed: (metadata.ctime(), metadata.ctime_nsec()),
        }
    }
}

/// How the content of an open file is held.
#[derive(Debug)]
pub enum Body {
    /// Translated text, written back as a whole.
    Memory {
        /// The content the sandbox sees.
        bytes: Vec<u8>,
        /// When the sandbox last changed it, until it is written back.
        dirty_since: Option<SystemTime>,
    },
    /// Read and written directly, without translation.
    Direct,
}

/// One open file, shared by all of its handles.
#[derive(Debug)]
pub struct Document {
    pub file: File,
    pub writable: bool,
    pub body: Body,
    /// The version on disk that `body` was read from or written to.
    pub stamp: Stamp,
    /// Largest text that is held in memory.
    pub max_text: usize,
}

fn position(offset: u64) -> io::Result<usize> {
    usize::try_from(offset).map_err(io::Error::other)
}

impl Document {
    pub fn is_dirty(&self) -> bool {
        matches!(
            self.body,
            Body::Memory {
                dirty_since: Some(_),
                ..
            }
        )
    }

    /// The size and, for unsaved content, the time of its last change.
    pub fn extent(&self) -> io::Result<(u64, Option<SystemTime>)> {
        match &self.body {
            Body::Memory { bytes, dirty_since } => Ok((
                u64::try_from(bytes.len()).map_err(io::Error::other)?,
                *dirty_since,
            )),
            Body::Direct => Ok((self.file.metadata()?.len(), None)),
        }
    }

    pub fn read(&self, offset: u64, size: usize) -> io::Result<Vec<u8>> {
        match &self.body {
            Body::Memory { bytes, .. } => {
                let start = position(offset)?.min(bytes.len());
                let end = start.saturating_add(size).min(bytes.len());
                Ok(bytes.get(start..end).unwrap_or_default().to_vec())
            }
            Body::Direct => read_at(&self.file, offset, size),
        }
    }

    pub fn write(&mut self, offset: u64, data: &[u8]) -> io::Result<()> {
        let start = position(offset)?;
        let end = start.saturating_add(data.len());
        if end > self.max_text {
            self.release_memory()?;
        }
        match &mut self.body {
            Body::Memory { bytes, dirty_since } => {
                if bytes.len() < end {
                    bytes.resize(end, 0);
                }
                if let Some(target) = bytes.get_mut(start..end) {
                    target.copy_from_slice(data);
                }
                *dirty_since = Some(SystemTime::now());
                Ok(())
            }
            Body::Direct => self.file.write_all_at(data, offset),
        }
    }

    pub fn resize(&mut self, size: u64) -> io::Result<()> {
        let length = position(size)?;
        if length > self.max_text {
            self.release_memory()?;
        } else if length == 0 {
            self.body = Body::Memory {
                bytes: Vec::new(),
                dirty_since: None,
            };
        }
        match &mut self.body {
            Body::Memory { bytes, dirty_since } => {
                bytes.resize(length, 0);
                *dirty_since = Some(SystemTime::now());
                Ok(())
            }
            Body::Direct => self.file.set_len(size),
        }
    }

    /// Too large for text: from now on the file on disk is the content.
    fn release_memory(&mut self) -> io::Result<()> {
        if let Body::Memory { bytes, .. } = &self.body {
            overwrite(&self.file, bytes)?;
            self.body = Body::Direct;
        }
        Ok(())
    }
}

/// Replaces the content of a file and keeps the file itself.
pub fn overwrite(file: &File, bytes: &[u8]) -> io::Result<()> {
    file.write_all_at(bytes, 0)?;
    file.set_len(u64::try_from(bytes.len()).map_err(io::Error::other)?)
}

/// Reads up to `size` bytes, fewer only at the end of the file.
pub fn read_at(file: &File, offset: u64, size: usize) -> io::Result<Vec<u8>> {
    let mut buffer = vec![0; size];
    let mut filled = 0;
    while let Some(space) = buffer.get_mut(filled..).filter(|space| !space.is_empty()) {
        let start = offset + u64::try_from(filled).map_err(io::Error::other)?;
        match file.read_at(space, start) {
            Ok(0) => break,
            Ok(count) => filled += count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    buffer.truncate(filled);
    Ok(buffer)
}
