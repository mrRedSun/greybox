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

impl Stamp {
    pub fn is_same_file(&self, other: &Self) -> bool {
        self.file == other.file
    }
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
        /// When the sandbox first changed it since it was last written back.
        dirty_since: Option<SystemTime>,
    },
    /// Read and written directly, without translation.
    Direct,
}

/// Whether a text may grow without limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// It was text on disk, so it has to be translated back, whatever its size.
    Text,
    /// The sandbox made it. Above the limit it is written without translation.
    New,
}

/// One open file, shared by all of its handles.
#[derive(Debug)]
pub struct Document {
    pub file: File,
    pub writable: bool,
    pub body: Body,
    pub origin: Origin,
    /// The version on disk that `body` was read from or written to.
    pub stamp: Stamp,
}

/// Largest content that is held in memory.
pub const MOST_IN_MEMORY: u64 = 64 * 1024 * 1024;

fn position(offset: u64) -> io::Result<usize> {
    usize::try_from(offset).map_err(io::Error::other)
}

impl Document {
    pub fn is_dirty(&self) -> bool {
        matches!(self.body, Body::Memory { dirty_since: Some(_), .. })
    }

    /// How long the oldest unsaved change has been waiting.
    pub fn unsaved_for(&self) -> std::time::Duration {
        match &self.body {
            Body::Memory { dirty_since: Some(since), .. } => since.elapsed().unwrap_or_default(),
            Body::Memory { dirty_since: None, .. } | Body::Direct => std::time::Duration::ZERO,
        }
    }

    /// The size and, for unsaved content, the time of its last change.
    pub fn extent(&self) -> io::Result<(u64, Option<SystemTime>)> {
        match &self.body {
            Body::Memory { bytes, dirty_since } => {
                Ok((u64::try_from(bytes.len()).map_err(io::Error::other)?, *dirty_since))
            }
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
        self.make_room(end)?;
        match &mut self.body {
            Body::Memory { bytes, dirty_since } => {
                if bytes.len() < end {
                    bytes.resize(end, 0);
                }
                if let Some(target) = bytes.get_mut(start..end) {
                    target.copy_from_slice(data);
                }
                dirty_since.get_or_insert_with(SystemTime::now);
                Ok(())
            }
            Body::Direct => self.file.write_all_at(data, offset),
        }
    }

    pub fn resize(&mut self, size: u64) -> io::Result<()> {
        let length = position(size)?;
        self.make_room(length)?;
        if length == 0 && matches!(self.body, Body::Direct) {
            self.body = Body::Memory { bytes: Vec::new(), dirty_since: None };
        }
        match &mut self.body {
            Body::Memory { bytes, dirty_since } => {
                bytes.resize(length, 0);
                dirty_since.get_or_insert_with(SystemTime::now);
                Ok(())
            }
            Body::Direct => self.file.set_len(size),
        }
    }

    /// Where an append goes.
    pub fn end(&self) -> io::Result<u64> {
        Ok(self.extent()?.0)
    }

    /// Continues on disk when the content becomes too large for memory.
    fn make_room(&mut self, length: usize) -> io::Result<()> {
        if length <= position(MOST_IN_MEMORY)? {
            return Ok(());
        }
        if let Body::Memory { bytes, .. } = &self.body {
            if self.origin == Origin::Text {
                return Err(io::ErrorKind::FileTooLarge.into());
            }
            overwrite(&self.file, bytes)?;
            self.body = Body::Direct;
        }
        Ok(())
    }
}

/// Replaces the content of a file and keeps the file itself.
pub fn overwrite(file: &File, bytes: &[u8]) -> io::Result<()> {
    use rustix::fs::FallocateFlags;
    use rustix::io::Errno;

    // A full disk has to show before the first old byte is overwritten.
    if !bytes.is_empty() {
        let length = u64::try_from(bytes.len()).map_err(io::Error::other)?;
        match rustix::fs::fallocate(file, FallocateFlags::KEEP_SIZE, 0, length) {
            // Not every file system can reserve space.
            Ok(()) | Err(Errno::OPNOTSUPP | Errno::NOSYS) => {}
            Err(error) => return Err(error.into()),
        }
    }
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
