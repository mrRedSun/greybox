//! The live view: which file a path stands for, and what it contains.

mod document;
mod fuse;
mod nodes;

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs::{File, Metadata, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use rustix::fs::{AtFlags, CWD, Timestamps};
use rustix::io::Errno;

use crate::content::{Inspection, inspect};
use crate::names::{self, Location, moved};
use crate::project::Project;
use crate::state::{Journal, State};
use crate::tree::Place;

use document::{Body, Document, MOST_IN_MEMORY, Nature, Origin, Stamp, overwrite, read_at};
use nodes::Nodes;

pub use fuse::{mount, release_stale};

/// How long the kernel may rely on what it knows. The real checkout can
/// change from outside, and an append that relies on an old size would damage a
/// file. The sandbox's own files cannot change, but a rename can put a file of
/// the checkout in their place.
const SHARED_LIFETIME: Duration = Duration::ZERO;
const PRIVATE_LIFETIME: Duration = Duration::from_secs(1);

/// How long a change may stay in memory while the file is open.
const UNSAVED: Duration = Duration::from_secs(1);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The file behind a path of the view.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Site {
    /// A file of the checkout, by its real path relative to the root.
    Shared(PathBuf),
    /// A file of the checkout that is shown with other content.
    Replaced(PathBuf),
    /// A file that only the sandbox has, by its absolute path.
    Private(PathBuf),
}

/// What the view shows for a file of the checkout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shown {
    /// `locked` text has an alias of its own and would not translate back.
    Text {
        length: u64,
        locked: bool,
    },
    Direct,
    Hidden,
}

/// The content of a file of the checkout, ready to be shown.
#[derive(Debug)]
enum Loaded {
    Text { bytes: Vec<u8>, locked: bool },
    Direct,
    Hidden,
}

impl Loaded {
    fn summary(&self) -> io::Result<Shown> {
        Ok(match self {
            Self::Text { bytes, locked } => Shown::Text { length: length(bytes)?, locked: *locked },
            Self::Direct => Shown::Direct,
            Self::Hidden => Shown::Hidden,
        })
    }
}

#[derive(Debug, Clone)]
struct Listed {
    inode: u64,
    kind: std::fs::FileType,
    name: std::ffi::OsString,
}

#[derive(Debug, Clone)]
enum Handle {
    Document { inode: u64, document: Arc<Mutex<Document>>, append: bool },
    File { inode: u64, file: Arc<File> },
    Directory(Arc<Vec<Listed>>),
}

#[derive(Debug)]
struct Attributes {
    metadata: Metadata,
    size: u64,
    modified: Option<std::time::SystemTime>,
    lifetime: Duration,
}

/// Changes to a file's attributes, as far as the view supports them.
#[derive(Debug, Default)]
struct Changes {
    mode: Option<u32>,
    owner: (Option<u32>, Option<u32>),
    size: Option<u64>,
    times: Option<Timestamps>,
}

/// What an open document finds at its path when it is saved.
#[derive(Debug)]
enum Counterpart {
    /// The version that the document was read from.
    Known(PathBuf),
    /// Another version, which the user wrote in the meantime.
    Changed(PathBuf, File),
    /// Nothing, because the user deleted the file in the meantime.
    Deleted(PathBuf),
    /// The sandbox deleted the file or moved it out of the checkout.
    Unnamed,
}

/// A file of the checkout that is shown with the content of another one.
#[derive(Debug)]
struct StandIn {
    path: PathBuf,
    with: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Existing {
    Replace,
    Keep,
}

/// Open documents by inode, with the number of their handles.
type Documents = HashMap<u64, (usize, Arc<Mutex<Document>>)>;

/// The translated view of one project.
#[derive(Debug)]
pub struct View {
    project: Project,
    location: Location,
    private: PathBuf,
    /// Where versions go that would be lost when two programs save at once.
    rescued: PathBuf,
    journal: Journal,
    stand_ins: Mutex<Vec<StandIn>>,
    /// Held while a file of the checkout gets another name, so that no save
    /// takes the new file at a path for the old one.
    nodes: Mutex<Nodes>,
    facts: Mutex<HashMap<PathBuf, (Stamp, Shown)>>,
    /// Text that would not read back as written, because it has a real term.
    verbatim: Mutex<HashMap<PathBuf, (Stamp, Vec<u8>)>>,
    /// Files that were shown as text. They stay text when they grow or get
    /// bytes that are not text.
    texts: Mutex<HashSet<PathBuf>>,
    documents: Mutex<Documents>,
    handles: Mutex<HashMap<u64, Handle>>,
    /// Real directories that the sandbox removed, but that still hold files
    /// it cannot see.
    removed: Mutex<HashSet<PathBuf>>,
    next: AtomicU64,
}

fn length(bytes: &[u8]) -> io::Result<u64> {
    u64::try_from(bytes.len()).map_err(io::Error::other)
}

fn present(result: io::Result<Metadata>) -> io::Result<Option<Metadata>> {
    match result {
        Ok(metadata) => Ok(Some(metadata)),
        Err(error)
            if matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) =>
        {
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

fn open_with(path: &Path, writable: bool) -> io::Result<File> {
    OpenOptions::new().read(true).write(writable).open(path)
}

impl View {
    /// Prepares a view of `project` that appears at `location.shown`.
    pub fn new(project: Project, location: Location, state: &State, journal: Journal) -> Self {
        let stand_in = |replacement: &greybox_core::Replacement| StandIn {
            path: PathBuf::from(&replacement.path),
            with: PathBuf::from(&replacement.with),
        };
        Self {
            stand_ins: Mutex::new(project.config.files.replace.iter().map(stand_in).collect()),
            project,
            location,
            private: state.private(),
            rescued: state.rescued(),
            journal,
            nodes: Mutex::default(),
            facts: Mutex::default(),
            verbatim: Mutex::default(),
            texts: Mutex::default(),
            documents: Mutex::default(),
            handles: Mutex::default(),
            removed: Mutex::default(),
            next: AtomicU64::new(1),
        }
    }

    fn real(&self, path: &Path) -> PathBuf {
        self.project.tree.root().join(path)
    }

    fn path_of(&self, inode: u64) -> io::Result<PathBuf> {
        lock(&self.nodes).path(inode).map(Path::to_owned).ok_or_else(|| Errno::NOENT.into())
    }

    fn child(&self, parent: u64, name: &OsStr) -> io::Result<PathBuf> {
        Ok(self.path_of(parent)?.join(name))
    }

    fn max_text(&self) -> u64 {
        self.project.config.files.max_text_bytes
    }

    fn stand_in(&self, path: &Path) -> Option<PathBuf> {
        lock(&self.stand_ins)
            .iter()
            .find(|stand_in| stand_in.path == path)
            .map(|stand_in| self.real(&stand_in.with))
    }

    // --- Content -----------------------------------------------------------

    fn load(&self, path: &Path, file: &mut File) -> io::Result<(Stamp, Loaded)> {
        let stamp = Stamp::from(&file.metadata()?);
        let kept = lock(&self.verbatim).get(path).filter(|(known, _)| *known == stamp).cloned();
        if let Some((_, bytes)) = kept {
            return Ok((stamp, Loaded::Text { bytes, locked: false }));
        }
        let lexicon = &self.project.lexicon;
        let size = file.metadata()?.len();
        let was_text = size <= MOST_IN_MEMORY && lock(&self.texts).contains(path);
        let inspection = if was_text {
            Inspection::Text(read_at(file, 0, usize::try_from(size).map_err(io::Error::other)?)?)
        } else {
            inspect(file, lexicon, self.max_text())?
        };
        let loaded = match inspection {
            Inspection::Text(real) => {
                let shown = lexicon.disguise_bytes(&real);
                if lexicon.find_real(&shown).is_some() {
                    Loaded::Hidden
                } else {
                    let locked = lexicon.restore_bytes(&shown) != real;
                    if locked {
                        self.journal.note(&format!(
                            "{} contains an alias of its own, so the sandbox could only read it",
                            path.display()
                        ));
                    }
                    lock(&self.texts).insert(path.to_owned());
                    Loaded::Text { bytes: shown, locked }
                }
            }
            Inspection::Plain => Loaded::Direct,
            Inspection::Telling => Loaded::Hidden,
        };
        lock(&self.facts).insert(path.to_owned(), (stamp, loaded.summary()?));
        Ok((stamp, loaded))
    }

    fn shown(&self, path: &Path, metadata: &Metadata) -> io::Result<Shown> {
        let stamp = Stamp::from(metadata);
        let known = lock(&self.facts).get(path).filter(|(known, _)| *known == stamp).copied();
        if let Some((_, shown)) = known {
            return Ok(shown);
        }
        self.load(path, &mut open_with(&self.real(path), false)?)?.1.summary()
    }

    /// Whether a file of the checkout can only be read, see [`Shown::Text`].
    fn is_locked(&self, real: &Path) -> io::Result<bool> {
        match present(std::fs::symlink_metadata(self.real(real)))? {
            Some(metadata) if metadata.is_file() => {
                Ok(matches!(self.shown(real, &metadata)?, Shown::Text { locked: true, .. }))
            }
            Some(_) | None => Ok(false),
        }
    }

    /// Remembers what was just written to a file of the checkout.
    fn settle(&self, path: &Path, stamp: Stamp, shown: &[u8], nature: Nature) -> io::Result<()> {
        let lexicon = &self.project.lexicon;
        let state = match nature {
            Nature::Text => {
                let tells = lexicon.find_real(shown).is_some();
                if tells {
                    self.journal.note(&format!("real term written to {}", path.display()));
                }
                if tells || lexicon.disguise_bytes(&lexicon.restore_bytes(shown)) != shown {
                    lock(&self.verbatim).insert(path.to_owned(), (stamp, shown.to_owned()));
                } else {
                    lock(&self.verbatim).remove(path);
                }
                // A character that is only cut off may be completed later.
                let invalid = std::str::from_utf8(shown).is_err_and(|e| e.error_len().is_some());
                if invalid && lexicon.contains_alias(shown) {
                    self.journal.note(&format!(
                        "{} is not valid UTF-8, but names in it were translated back; check it",
                        path.display()
                    ));
                }
                lock(&self.texts).insert(path.to_owned());
                Shown::Text { length: length(shown)?, locked: false }
            }
            Nature::Binary => {
                lock(&self.verbatim).remove(path);
                lock(&self.texts).remove(path);
                Shown::Direct
            }
        };
        lock(&self.facts).insert(path.to_owned(), (stamp, state));
        self.rules_changed(path);
        Ok(())
    }

    fn translated_back<'a>(&self, shown: &'a [u8], nature: Nature) -> Cow<'a, [u8]> {
        match nature {
            Nature::Text => self.project.lexicon.restore_bytes(shown).into(),
            Nature::Binary => shown.into(),
        }
    }

    fn rules_changed(&self, path: &Path) {
        if path.file_name() == Some(OsStr::new(".gitignore"))
            && let Some(directory) = path.parent()
        {
            self.project.tree.reload(directory);
        }
    }

    /// Finds what a changed document is about to replace.
    fn counterpart(&self, inode: u64, document: &Document) -> io::Result<Counterpart> {
        let nodes = lock(&self.nodes);
        let real = nodes
            .path(inode)
            .and_then(|path| self.real_path(path))
            .filter(|real| self.project.tree.place(real, false) == Place::Shared);
        let Some(real) = real else {
            return Ok(Counterpart::Unnamed);
        };
        let path = self.real(&real);
        Ok(match present(std::fs::symlink_metadata(&path))?.filter(Metadata::is_file) {
            Some(found) if Stamp::from(&found).has_same_content(&document.stamp) => {
                Counterpart::Known(real)
            }
            Some(_) => Counterpart::Changed(real, open_with(&path, true)?),
            None if document.file.metadata()?.nlink() > 0 => Counterpart::Known(real),
            None => Counterpart::Deleted(real),
        })
    }

    /// Keeps a version that would be lost otherwise, and notes where.
    fn rescue(&self, real: &Path, whose: &str, version: &[u8]) -> io::Result<PathBuf> {
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&self.rescued)?;
        let time = std::time::UNIX_EPOCH.elapsed().map_err(io::Error::other)?.as_millis();
        let number = self.next.fetch_add(1, Ordering::Relaxed);
        let name = real.file_name().unwrap_or_default().to_string_lossy();
        let target = self.rescued.join(format!("{time}-{number}-{name}"));
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&target)?
            .write_all(version)?;
        self.journal.note(&format!(
            "{} was changed inside and outside at the same moment; {whose} version is in {}",
            real.display(),
            target.display()
        ));
        Ok(target)
    }

    fn save(&self, inode: u64, document: &mut Document) -> io::Result<()> {
        if !document.is_dirty() {
            return Ok(());
        }
        let counterpart = self.counterpart(inode, document)?;
        let Body::Memory { bytes, dirty_since } = &mut document.body else {
            return Ok(());
        };
        let nature = Nature::of(document.origin, bytes);
        let content = self.translated_back(bytes, nature);
        let real = match counterpart {
            Counterpart::Known(real) => Some(real),
            Counterpart::Unnamed => None,
            Counterpart::Changed(real, file) => {
                let size = usize::try_from(file.metadata()?.len()).map_err(io::Error::other)?;
                self.rescue(&real, "the outside", &read_at(&file, 0, size)?)?;
                document.file = file;
                Some(real)
            }
            Counterpart::Deleted(real) => {
                if let Some(refuge) = &document.refuge {
                    std::fs::write(refuge, &content)?;
                } else {
                    document.refuge = Some(self.rescue(&real, "the sandbox's", &content)?);
                }
                *dirty_since = None;
                return Ok(());
            }
        };
        let written = overwrite(&document.file, &content);
        // Also after a failure, which may have touched the file.
        document.stamp = Stamp::from(&document.file.metadata()?);
        written?;
        *dirty_since = None;
        document.refused = false;
        match real {
            Some(real) => self.settle(&real, document.stamp, bytes, nature),
            None => Ok(()),
        }
    }

    /// Saves for a program that waits for the result.
    fn save_on_request(&self, inode: u64, document: &mut Document) -> io::Result<()> {
        let result = self.save(inode, document);
        document.refused = result.is_err();
        result
    }

    /// Saves after a handle was closed. If that fails or has failed, the
    /// content on disk is worth more than a later attempt, which could
    /// overwrite what the user has repaired.
    fn save_finally(&self, inode: u64, document: &mut Document) -> io::Result<()> {
        let result = if document.refused {
            Err(io::Error::other("saving failed, and the program was told"))
        } else {
            self.save(inode, document)
        };
        result.inspect_err(|error| {
            document.discard();
            let path = self.real_of(inode).unwrap_or_default();
            self.journal.note(&format!("{} could not be saved: {error}", path.display()));
        })
    }

    // --- Paths -------------------------------------------------------------

    fn real_path(&self, path: &Path) -> Option<PathBuf> {
        names::real_path(&self.project.lexicon, path)
    }

    fn has_hidden_content(&self, real: &Path) -> io::Result<bool> {
        if self.stand_in(real).is_some() {
            return Ok(false);
        }
        match present(std::fs::symlink_metadata(self.real(real)))? {
            Some(metadata) if metadata.is_file() => {
                Ok(self.shown(real, &metadata)? == Shown::Hidden)
            }
            Some(_) | None => Ok(false),
        }
    }

    /// Finds the file behind a path of the view.
    fn locate(&self, path: &Path) -> io::Result<Option<(Site, Metadata)>> {
        let stored = self.private.join(path);
        let own = present(std::fs::symlink_metadata(&stored))?;
        let Some(real) = self.real_path(path) else {
            return Ok(own.map(|metadata| (Site::Private(stored), metadata)));
        };
        if let Some(metadata) = own
            && (self.project.tree.place(&real, metadata.is_dir()) != Place::Shared
                || self.has_hidden_content(&real)?)
        {
            return Ok(Some((Site::Private(stored), metadata)));
        }
        if lock(&self.removed).contains(&real) {
            return Ok(None);
        }
        let Some(metadata) = present(std::fs::symlink_metadata(self.real(&real)))? else {
            return Ok(None);
        };
        match self.project.tree.place(&real, metadata.is_dir()) {
            Place::Shared => {}
            place @ (Place::Hidden | Place::Ignored) => {
                self.project.tree.conceal_known(&real, place, metadata.is_dir());
                return Ok(None);
            }
        }
        if metadata.is_file() {
            if self.stand_in(&real).is_some() {
                return Ok(Some((Site::Replaced(real), metadata)));
            }
            if self.shown(&real, &metadata)? == Shown::Hidden {
                return Ok(None);
            }
        }
        Ok(Some((Site::Shared(real), metadata)))
    }

    fn existing(&self, path: &Path) -> io::Result<(Site, Metadata)> {
        self.locate(path)?.ok_or_else(|| Errno::NOENT.into())
    }

    /// Decides where something new at a path of the view is stored.
    fn destination(&self, path: &Path, is_directory: bool) -> io::Result<Site> {
        match self.real_path(path) {
            Some(real) => {
                if self.stand_in(&real).is_some() {
                    return Ok(Site::Replaced(real));
                }
                if self.project.tree.place(&real, is_directory) == Place::Shared
                    && !self.has_hidden_content(&real)?
                {
                    return Ok(Site::Shared(real));
                }
            }
            None => self.journal.note(&format!("real term in the new name {}", path.display())),
        }
        let stored = self.private.join(path);
        if let Some(parent) = stored.parent() {
            std::fs::create_dir_all(parent)?;
        }
        Ok(Site::Private(stored))
    }

    fn on_disk(&self, site: &Site) -> io::Result<PathBuf> {
        match site {
            Site::Shared(real) => Ok(self.real(real)),
            Site::Private(stored) => Ok(stored.clone()),
            Site::Replaced(_) => Err(Errno::ACCESS.into()),
        }
    }

    // --- Attributes --------------------------------------------------------

    fn attributes_at(&self, path: &Path) -> io::Result<Attributes> {
        let (site, metadata) = self.existing(path)?;
        let plain = |lifetime, metadata: Metadata| Attributes {
            size: metadata.len(),
            metadata,
            modified: None,
            lifetime,
        };
        Ok(match site {
            Site::Private(_) => plain(PRIVATE_LIFETIME, metadata),
            Site::Replaced(real) => {
                let extent = match self.stand_in(&real) {
                    Some(file) => std::fs::metadata(file)?.len(),
                    None => metadata.len(),
                };
                Attributes { size: extent, ..plain(SHARED_LIFETIME, metadata) }
            }
            Site::Shared(real) => {
                let extent = if metadata.is_file() {
                    match self.shown(&real, &metadata)? {
                        Shown::Text { length, .. } => length,
                        Shown::Direct | Shown::Hidden => metadata.len(),
                    }
                } else if metadata.is_symlink() {
                    length(self.link_target(path)?.as_os_str().as_encoded_bytes())?
                } else {
                    metadata.len()
                };
                Attributes { size: extent, ..plain(SHARED_LIFETIME, metadata) }
            }
        })
    }

    fn document(&self, inode: u64) -> Option<Arc<Mutex<Document>>> {
        lock(&self.documents).get(&inode).map(|(_, document)| Arc::clone(document))
    }

    fn open_file(&self, inode: u64) -> Option<Arc<File>> {
        lock(&self.handles).values().find_map(|handle| match handle {
            Handle::File { inode: owner, file } if *owner == inode => Some(Arc::clone(file)),
            Handle::File { .. } | Handle::Document { .. } | Handle::Directory(_) => None,
        })
    }

    /// The real path of an inode that has an open document.
    fn real_of(&self, inode: u64) -> Option<PathBuf> {
        self.path_of(inode).ok().and_then(|path| self.real_path(&path))
    }

    fn attributes(&self, inode: u64) -> io::Result<Attributes> {
        if let Some(document) = self.document(inode) {
            let document = lock(&document);
            let metadata = document.file.metadata()?;
            let on_disk = self
                .real_of(inode)
                .and_then(|real| std::fs::metadata(self.real(&real)).ok())
                .map(|metadata| Stamp::from(&metadata));
            let opened = Stamp::from(&metadata);
            let current = on_disk.is_none_or(|disk| {
                disk.is_same_file(&opened)
                    && (matches!(document.body, Body::Direct) || document.stamp == disk)
            });
            if document.is_dirty() || current {
                let (size, modified) = document.extent()?;
                return Ok(Attributes { metadata, size, modified, lifetime: SHARED_LIFETIME });
            }
        }
        match self.path_of(inode) {
            Ok(path) => self.attributes_at(&path),
            Err(error) => {
                let metadata = self.open_file(inode).ok_or(error)?.metadata()?;
                Ok(Attributes {
                    size: metadata.len(),
                    metadata,
                    modified: None,
                    lifetime: SHARED_LIFETIME,
                })
            }
        }
    }

    fn change(&self, inode: u64, changes: &Changes) -> io::Result<Attributes> {
        if let Some(size) = changes.size {
            self.resize(inode, size)?;
        }
        if changes.mode.is_some() || changes.owner != (None, None) || changes.times.is_some() {
            let path = self.path_of(inode)?;
            let (site, metadata) = self.existing(&path)?;
            let file = self.on_disk(&site)?;
            if changes.times.is_some() {
                self.save_open(inode)?;
            }
            let before = Stamp::from(&std::fs::symlink_metadata(&file)?);
            if changes.owner != (None, None) {
                std::os::unix::fs::lchown(&file, changes.owner.0, changes.owner.1)?;
            }
            if let Some(mode) = changes.mode
                && !metadata.is_symlink()
            {
                std::fs::set_permissions(&file, std::fs::Permissions::from_mode(mode))?;
            }
            if let Some(times) = &changes.times {
                rustix::fs::utimensat(CWD, &file, times, AtFlags::SYMLINK_NOFOLLOW)?;
            }
            self.restamp(inode, &site, before)?;
        }
        self.attributes(inode)
    }

    /// Notes that only attributes changed, so that known content stays valid.
    fn restamp(&self, inode: u64, site: &Site, before: Stamp) -> io::Result<()> {
        let Site::Shared(real) = site else {
            return Ok(());
        };
        let now = Stamp::from(&std::fs::symlink_metadata(self.real(real))?);
        // Only what was up to date before is up to date now.
        if let Some((known, _)) = lock(&self.verbatim).get_mut(real)
            && *known == before
        {
            *known = now;
        }
        if let Some(document) = self.document(inode) {
            let mut document = lock(&document);
            if document.stamp == before {
                document.stamp = now;
            }
        }
        Ok(())
    }

    fn resize(&self, inode: u64, size: u64) -> io::Result<()> {
        // An open document is saved when it is closed, or after a moment, so
        // that a program that rewrites a file does not leave it empty.
        if let Some(document) = self.document(inode) {
            let mut document = lock(&document);
            if document.writable && !document.broken {
                self.freshen(inode, &mut document)?;
                return document.resize(size);
            }
        }
        let path = match (self.path_of(inode), self.open_file(inode)) {
            (Ok(path), _) => path,
            (Err(_), Some(file)) => return file.set_len(size),
            (Err(error), None) => return Err(error),
        };
        match self.existing(&path)?.0 {
            Site::Private(stored) => OpenOptions::new().write(true).open(stored)?.set_len(size),
            Site::Replaced(_) => Err(Errno::ACCESS.into()),
            Site::Shared(real) => {
                let document = self.open_document(inode, &real, true)?;
                let resized = lock(&document).resize(size);
                resized.and(self.close_document(inode, &document))
            }
        }
    }

    // --- Open files --------------------------------------------------------

    fn remember(&self, handle: Handle) -> u64 {
        let number = self.next.fetch_add(1, Ordering::Relaxed);
        lock(&self.handles).insert(number, handle);
        number
    }

    fn handle(&self, number: u64) -> io::Result<Handle> {
        lock(&self.handles).get(&number).cloned().ok_or_else(|| Errno::BADF.into())
    }

    fn document_from(&self, real: &Path, mut file: File, writable: bool) -> io::Result<Document> {
        let (stamp, loaded) = self.load(real, &mut file)?;
        let origin = match &loaded {
            Loaded::Text { bytes, .. } if !bytes.is_empty() => Origin::Text,
            Loaded::Text { .. } | Loaded::Direct | Loaded::Hidden => Origin::New,
        };
        let body = match loaded {
            Loaded::Text { locked: true, .. } if writable => return Err(Errno::ACCESS.into()),
            Loaded::Text { bytes, .. } => Body::Memory { bytes, dirty_since: None },
            Loaded::Direct => Body::Direct,
            Loaded::Hidden => return Err(Errno::NOENT.into()),
        };
        Ok(Document {
            file,
            writable,
            body,
            origin,
            stamp,
            refused: false,
            broken: false,
            refuge: None,
        })
    }

    /// Reads an unchanged document again if the file has changed on disk, so
    /// that a change from outside is not overwritten with older content.
    fn freshen(&self, inode: u64, document: &mut Document) -> io::Result<()> {
        if document.is_dirty() {
            return Ok(());
        }
        let Some(real) = self.real_of(inode) else {
            return Ok(());
        };
        let Some(metadata) = present(std::fs::metadata(self.real(&real)))? else {
            return Ok(());
        };
        if Stamp::from(&metadata) != document.stamp {
            let writable = document.writable;
            let file = open_with(&self.real(&real), writable)?;
            *document = self.document_from(&real, file, writable)?;
        }
        Ok(())
    }

    fn open_document(
        &self,
        inode: u64,
        real: &Path,
        writable: bool,
    ) -> io::Result<Arc<Mutex<Document>>> {
        let mut documents = lock(&self.documents);
        // Whoever opens a file whose changes were given up starts anew.
        if let Some((count, shared)) =
            documents.get_mut(&inode).filter(|(_, shared)| !lock(shared).broken)
        {
            let mut document = lock(shared);
            self.freshen(inode, &mut document)?;
            if writable && !document.writable {
                if self.is_locked(real)? {
                    return Err(Errno::ACCESS.into());
                }
                document.file = open_with(&self.real(real), true)?;
                document.writable = true;
            }
            drop(document);
            *count += 1;
            return Ok(Arc::clone(shared));
        }
        let file = open_with(&self.real(real), writable)?;
        let document = self.document_from(real, file, writable)?;
        let document = Arc::new(Mutex::new(document));
        documents.insert(inode, (1, Arc::clone(&document)));
        Ok(document)
    }

    fn close_document(&self, inode: u64, closed: &Arc<Mutex<Document>>) -> io::Result<()> {
        let mut documents = lock(&self.documents);
        let Some((count, document)) =
            documents.get_mut(&inode).filter(|(_, open)| Arc::ptr_eq(open, closed))
        else {
            return Ok(());
        };
        *count -= 1;
        if *count > 0 {
            let document = Arc::clone(document);
            drop(documents);
            return self.save_finally(inode, &mut lock(&document));
        }
        // Saved before anyone can open the file again and read it from disk.
        let result = self.save_finally(inode, &mut lock(document));
        documents.remove(&inode);
        result
    }

    fn save_open(&self, inode: u64) -> io::Result<()> {
        self.document(inode).map_or(Ok(()), |document| self.save(inode, &mut lock(&document)))
    }

    fn read(&self, handle: &Handle, offset: u64, size: usize) -> io::Result<Vec<u8>> {
        match handle {
            Handle::Document { inode, document, .. } => {
                let mut document = lock(document);
                // What is read without translation may have become text.
                if matches!(document.body, Body::Direct)
                    && Stamp::from(&document.file.metadata()?) != document.stamp
                {
                    self.freshen(*inode, &mut document)?;
                }
                document.read(offset, size)
            }
            Handle::File { file, .. } => read_at(file, offset, size),
            Handle::Directory(_) => Err(io::ErrorKind::IsADirectory.into()),
        }
    }

    fn write(&self, handle: &Handle, offset: u64, data: &[u8], cached: bool) -> io::Result<()> {
        match handle {
            Handle::Document { inode, document, append } => {
                let mut document = lock(document);
                self.freshen(*inode, &mut document)?;
                let offset = if *append && !cached { document.end()? } else { offset };
                document.write(offset, data)
            }
            Handle::File { file, .. } => {
                std::os::unix::fs::FileExt::write_all_at(&**file, data, offset)
            }
            Handle::Directory(_) => Err(io::ErrorKind::IsADirectory.into()),
        }
    }

    /// Saves changes that have been waiting for a while.
    fn save_waiting(&self) {
        let open: Vec<_> = lock(&self.documents)
            .iter()
            .map(|(inode, (_, document))| (*inode, Arc::clone(document)))
            .collect();
        for (inode, document) in open {
            let mut document = lock(&document);
            if document.unsaved_for() >= UNSAVED && !document.refused {
                // A failure is reported when the program closes the file.
                self.save(inode, &mut document).unwrap_or_default();
            }
        }
    }

    /// Gives open files a new home after a rename between the checkout and
    /// the private storage.
    fn rehouse(&self, path: &Path) -> io::Result<()> {
        let Some(inode) = self.known_inode(path) else {
            return Ok(());
        };
        let open: Vec<u64> = lock(&self.handles)
            .iter()
            .filter(|(_, handle)| match handle {
                Handle::Document { inode: owner, .. } | Handle::File { inode: owner, .. } => {
                    *owner == inode
                }
                Handle::Directory(_) => false,
            })
            .map(|(number, _)| *number)
            .collect();
        if open.is_empty() {
            return Ok(());
        }
        lock(&self.documents).remove(&inode);
        let site = self.existing(path)?.0;
        for number in open {
            let handle = match &site {
                Site::Shared(real) => {
                    let document = self
                        .open_document(inode, real, true)
                        .or_else(|_| self.open_document(inode, real, false))?;
                    Handle::Document { inode, document, append: false }
                }
                Site::Private(stored) | Site::Replaced(stored) => {
                    let file = open_with(stored, true).or_else(|_| open_with(stored, false))?;
                    Handle::File { inode, file: Arc::new(file) }
                }
            };
            lock(&self.handles).insert(number, handle);
        }
        Ok(())
    }

    fn known_inode(&self, path: &Path) -> Option<u64> {
        lock(&self.nodes).inode(path)
    }

    /// Saves everything that is still open, before the view ends.
    pub fn save_all(&self) {
        let open: Vec<u64> = lock(&self.documents).keys().copied().collect();
        for inode in open {
            if let Err(error) = self.save_open(inode) {
                self.journal.note(&format!("an open file could not be saved: {error}"));
            }
        }
    }

    fn open(&self, inode: u64, writable: bool, append: bool) -> io::Result<(u64, bool)> {
        let path = self.path_of(inode)?;
        Ok(match self.existing(&path)?.0 {
            Site::Shared(real) => {
                let document = self.open_document(inode, &real, writable)?;
                (self.remember(Handle::Document { inode, document, append }), false)
            }
            Site::Replaced(real) => {
                let file = self.stand_in(&real).ok_or(Errno::NOENT)?;
                if writable {
                    return Err(Errno::ACCESS.into());
                }
                let file = Arc::new(File::open(file)?);
                (self.remember(Handle::File { inode, file }), false)
            }
            Site::Private(stored) => {
                let file = Arc::new(match open_with(&stored, writable) {
                    // A file may allow writing without allowing reading.
                    Err(error) if writable && error.kind() == io::ErrorKind::PermissionDenied => {
                        OpenOptions::new().write(true).open(&stored)?
                    }
                    result => result?,
                });
                (self.remember(Handle::File { inode, file }), true)
            }
        })
    }

    fn create(&self, path: &Path, mode: u32, append: bool) -> io::Result<(u64, u64)> {
        let mut options = OpenOptions::new();
        options.read(true).write(true).mode(mode);
        match self.destination(path, false)? {
            Site::Shared(real) => {
                let file = options.create_new(true).open(self.real(&real))?;
                file.set_permissions(std::fs::Permissions::from_mode(mode))?;
                self.project.tree.pin(&real);
                let document = Arc::new(Mutex::new(self.document_from(&real, file, true)?));
                let inode = lock(&self.nodes).renew(path);
                lock(&self.documents).insert(inode, (1, Arc::clone(&document)));
                Ok((inode, self.remember(Handle::Document { inode, document, append })))
            }
            Site::Private(stored) => {
                let file = options.create(true).truncate(false).open(&stored)?;
                file.set_permissions(std::fs::Permissions::from_mode(mode))?;
                let inode = lock(&self.nodes).renew(path);
                Ok((inode, self.remember(Handle::File { inode, file: Arc::new(file) })))
            }
            Site::Replaced(_) => Err(Errno::ACCESS.into()),
        }
    }

    // --- Directories -------------------------------------------------------

    fn list(&self, path: &Path) -> io::Result<Vec<Listed>> {
        let (site, _) = self.existing(path)?;
        let mut entries: Vec<(std::ffi::OsString, std::fs::FileType)> = Vec::new();
        let mut seen: HashSet<std::ffi::OsString> = HashSet::new();
        let mut directories = vec![(self.private.join(path), true)];
        if let Site::Shared(real) = &site {
            directories.push((self.real(real), false));
        }
        for (directory, own) in directories {
            let listing = match std::fs::read_dir(&directory) {
                Ok(listing) => listing,
                Err(error) if own && error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error),
            };
            for entry in listing {
                let entry = entry?;
                let name = if own {
                    Some(entry.file_name())
                } else {
                    names::shown_name(&self.project.lexicon, &entry.file_name()).map(Into::into)
                };
                let Some(name) = name.filter(|name| !seen.contains(name)) else {
                    continue;
                };
                // Everything in a private directory is private; elsewhere
                // each entry decides for itself.
                if matches!(site, Site::Private(_)) {
                    entries.push((name, entry.file_type()?));
                    continue;
                }
                match self.locate(&path.join(&name)) {
                    Ok(Some((_, metadata))) => {
                        seen.insert(name.clone());
                        entries.push((name, metadata.file_type()));
                    }
                    Ok(None) => {}
                    Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {}
                    Err(error) => return Err(error),
                }
            }
        }
        let nodes = lock(&self.nodes);
        Ok(entries
            .into_iter()
            .map(|(name, kind)| {
                let inode = nodes.inode(&path.join(&name)).unwrap_or(u64::MAX);
                Listed { inode, kind, name }
            })
            .collect())
    }

    fn make_directory(&self, path: &Path, mode: u32) -> io::Result<()> {
        let mut builder = std::fs::DirBuilder::new();
        builder.mode(mode);
        match self.destination(path, true)? {
            Site::Shared(real) => {
                if lock(&self.removed).remove(&real) {
                    return Ok(());
                }
                builder.create(self.real(&real))?;
                self.project.tree.pin(&real);
                Ok(())
            }
            Site::Private(stored) => builder.create(stored),
            Site::Replaced(_) => Err(Errno::EXIST.into()),
        }
    }

    fn remove_directory(&self, path: &Path) -> io::Result<()> {
        let (site, metadata) = self.existing(path)?;
        if !metadata.is_dir() {
            return Err(Errno::NOTDIR.into());
        }
        if !self.list(path)?.is_empty() {
            return Err(Errno::NOTEMPTY.into());
        }
        let real = match &site {
            Site::Shared(real) => Some(real.as_path()),
            Site::Private(_) | Site::Replaced(_) => None,
        };
        self.remove_emptied(path, real)?;
        lock(&self.nodes).detach(path);
        Ok(())
    }

    /// Removes a directory in which the sandbox sees nothing any more.
    fn remove_emptied(&self, path: &Path, real: Option<&Path>) -> io::Result<()> {
        // Only empty directories can be left in the private counterpart.
        let stored = self.private.join(path);
        if stored.is_dir() {
            std::fs::remove_dir_all(stored)?;
        }
        if let Some(real) = real {
            match std::fs::remove_dir(self.real(real)) {
                Err(error) if error.kind() == io::ErrorKind::DirectoryNotEmpty => {
                    self.journal.note(&format!(
                        "{} was removed in the sandbox but still holds files it could not see",
                        real.display()
                    ));
                    lock(&self.removed).insert(real.to_owned());
                }
                result => result?,
            }
        }
        Ok(())
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        let (site, _) = self.existing(path)?;
        let mut nodes = lock(&self.nodes);
        std::fs::remove_file(self.on_disk(&site)?)?;
        nodes.detach(path);
        drop(nodes);
        if let Site::Shared(real) = site {
            lock(&self.facts).remove(&real);
            lock(&self.verbatim).remove(&real);
            self.rules_changed(&real);
        }
        Ok(())
    }

    // --- Links and renames -------------------------------------------------

    fn link_target(&self, path: &Path) -> io::Result<PathBuf> {
        let (site, _) = self.existing(path)?;
        let target = std::fs::read_link(self.on_disk(&site)?)?;
        match site {
            Site::Private(_) => Ok(target),
            Site::Shared(_) | Site::Replaced(_) => self
                .location
                .shown_target(&self.project.lexicon, &target)
                .ok_or_else(|| Errno::NOENT.into()),
        }
    }

    fn make_link(&self, path: &Path, target: &Path) -> io::Result<()> {
        match self.destination(path, false)? {
            Site::Shared(real) => {
                let target =
                    self.location.real_target(&self.project.lexicon, target).ok_or(Errno::INVAL)?;
                std::os::unix::fs::symlink(target, self.real(&real))?;
                self.project.tree.pin(&real);
                Ok(())
            }
            Site::Private(stored) => std::os::unix::fs::symlink(target, stored),
            Site::Replaced(_) => Err(Errno::EXIST.into()),
        }
    }

    fn hard_link(&self, from: &Path, to: &Path) -> io::Result<()> {
        let (source, _) = self.existing(from)?;
        match (&source, &self.destination(to, false)?) {
            (Site::Shared(from), Site::Shared(to)) => {
                std::fs::hard_link(self.real(from), self.real(to))?;
                self.project.tree.pin(to);
                Ok(())
            }
            (Site::Private(from), Site::Private(to)) => std::fs::hard_link(from, to),
            (Site::Shared(_) | Site::Private(_) | Site::Replaced(_), _) => Err(Errno::XDEV.into()),
        }
    }

    fn rename(&self, from: &Path, to: &Path, existing: Existing) -> io::Result<()> {
        let (source, metadata) = self.existing(from)?;
        if existing == Existing::Keep && self.locate(to)?.is_some() {
            return Err(Errno::EXIST.into());
        }
        let is_directory = metadata.is_dir();
        if let Some(inode) = self.known_inode(from) {
            self.save_open(inode)?;
        }
        let target = self.destination(to, is_directory)?;
        if let Site::Shared(real) = &target
            && self.is_locked(real)?
        {
            return Err(Errno::ACCESS.into());
        }
        match (&source, &target) {
            (Site::Shared(old), Site::Shared(new)) => {
                let mut nodes = lock(&self.nodes);
                std::fs::rename(self.real(old), self.real(new))?;
                nodes.rename(from, to, is_directory);
                drop(nodes);
                self.project.tree.renamed(old, new);
                self.move_knowledge(old, new);
                if is_directory {
                    self.move_private(from, to)?;
                }
            }
            (Site::Private(old), Site::Private(new)) => {
                std::fs::rename(old, new)?;
                lock(&self.nodes).rename(from, to, is_directory);
            }
            (Site::Shared(old), Site::Private(new)) if is_directory => {
                if !self.can_leave(from)? {
                    return Err(Errno::XDEV.into());
                }
                return self.withdraw((from, old), (to, new), metadata.permissions());
            }
            (Site::Shared(old), Site::Private(new)) if metadata.is_symlink() => {
                let link = self.link_target(from)?;
                if present(std::fs::symlink_metadata(new))?.is_some() {
                    std::fs::remove_file(new)?;
                }
                std::os::unix::fs::symlink(link, new)?;
                let mut nodes = lock(&self.nodes);
                std::fs::remove_file(self.real(old))?;
                nodes.rename(from, to, is_directory);
                return Ok(());
            }
            (Site::Shared(_) | Site::Private(_), _) if !metadata.is_file() => {
                return Err(Errno::XDEV.into());
            }
            (Site::Private(old), Site::Shared(new)) => {
                self.publish((from, old), (to, new), metadata.permissions())?;
            }
            (Site::Shared(old), Site::Private(new)) => {
                let mut file = open_with(&self.real(old), false)?;
                match self.load(old, &mut file)?.1 {
                    Loaded::Text { bytes, .. } => std::fs::write(new, bytes)?,
                    Loaded::Direct => {
                        std::fs::copy(self.real(old), new)?;
                    }
                    Loaded::Hidden => return Err(Errno::NOENT.into()),
                }
                std::fs::set_permissions(new, metadata.permissions())?;
                let mut nodes = lock(&self.nodes);
                std::fs::remove_file(self.real(old))?;
                nodes.rename(from, to, is_directory);
                drop(nodes);
                self.rules_changed(old);
            }
            (Site::Replaced(_), _) | (_, Site::Replaced(_)) => return Err(Errno::ACCESS.into()),
        }
        let moved_house = matches!(
            (&source, &target),
            (Site::Private(_), Site::Shared(_)) | (Site::Shared(_), Site::Private(_))
        );
        if moved_house { self.rehouse(to) } else { Ok(()) }
    }

    /// Whether everything in a directory of the checkout can become private.
    fn can_leave(&self, path: &Path) -> io::Result<bool> {
        for entry in self.list(path)? {
            let path = path.join(&entry.name);
            let can_leave = if entry.kind.is_dir() {
                self.can_leave(&path)?
            } else {
                (entry.kind.is_file() || entry.kind.is_symlink())
                    && !matches!(self.existing(&path)?.0, Site::Replaced(_))
            };
            if !can_leave {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Moves a directory out of the checkout. Cargo fills a new directory and
    /// then gives it the ignored name `target`. Both ends are given as shown
    /// and as stored.
    fn withdraw(
        &self,
        (from, real): (&Path, &Path),
        (to, stored): (&Path, &Path),
        permissions: std::fs::Permissions,
    ) -> io::Result<()> {
        match std::fs::create_dir(stored) {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                if std::fs::read_dir(stored)?.next().is_some() {
                    return Err(Errno::NOTEMPTY.into());
                }
            }
            result => result?,
        }
        for entry in self.list(from)? {
            self.rename(&from.join(&entry.name), &to.join(&entry.name), Existing::Replace)?;
        }
        std::fs::set_permissions(stored, permissions)?;
        self.remove_emptied(from, Some(real))?;
        lock(&self.nodes).rename(from, to, true);
        Ok(())
    }

    /// Moves a private file into the checkout, in one step as the sandbox
    /// asked for. Both ends are given as shown and as stored.
    fn publish(
        &self,
        (from, stored): (&Path, &Path),
        (to, real): (&Path, &Path),
        permissions: std::fs::Permissions,
    ) -> io::Result<()> {
        let shown = std::fs::read(stored)?;
        let nature = Nature::of(Origin::New, &shown);
        let target = self.real(real);
        let number = self.next.fetch_add(1, Ordering::Relaxed);
        let temporary = target.with_file_name(format!(".greybox-{}-{number}", std::process::id()));
        let written = std::fs::write(&temporary, self.translated_back(&shown, nature))
            .and_then(|()| std::fs::set_permissions(&temporary, permissions))
            .and_then(|()| {
                let mut nodes = lock(&self.nodes);
                std::fs::rename(&temporary, &target)?;
                nodes.rename(from, to, false);
                Ok(())
            });
        if let Err(error) = written {
            std::fs::remove_file(&temporary)?;
            return Err(error);
        }
        self.project.tree.pin(real);
        self.settle(real, Stamp::from(&std::fs::metadata(&target)?), &shown, nature)?;
        std::fs::remove_file(stored)
    }

    /// Follows a rename in the checkout, of a file or a whole directory.
    fn move_knowledge(&self, old: &Path, new: &Path) {
        lock(&self.facts).retain(|path, _| !path.starts_with(old) && !path.starts_with(new));
        let mut verbatim = lock(&self.verbatim);
        let kept: Vec<_> = verbatim.extract_if(|path, _| path.starts_with(old)).collect();
        for (path, (_, text)) in kept {
            if let Some(path) = moved(&path, old, new)
                && let Ok(metadata) = std::fs::metadata(self.real(&path))
            {
                verbatim.insert(path, (Stamp::from(&metadata), text));
            }
        }
        drop(verbatim);
        let mut texts = lock(&self.texts);
        let kept: Vec<_> = texts.extract_if(|path| path.starts_with(old)).collect();
        texts.remove(new);
        texts.extend(kept.iter().filter_map(|path| moved(path, old, new)));
        drop(texts);
        for stand_in in lock(&self.stand_ins).iter_mut() {
            if let Some(path) = moved(&stand_in.path, old, new) {
                self.journal.note(&format!(
                    "{} moved to {}; correct its path in files.replace",
                    stand_in.path.display(),
                    path.display()
                ));
                stand_in.path = path;
            }
            if let Some(with) = moved(&stand_in.with, old, new) {
                stand_in.with = with;
            }
        }
        self.rules_changed(old);
        self.rules_changed(new);
    }

    /// Moves the private files that lie inside a renamed shared directory.
    fn move_private(&self, from: &Path, to: &Path) -> io::Result<()> {
        let (from, to) = (self.private.join(from), self.private.join(to));
        if !from.is_dir() {
            return Ok(());
        }
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::rename(from, to)
    }

    fn make_special(&self, path: &Path, mode: u32, kind: rustix::fs::FileType) -> io::Result<()> {
        let site = self.destination(path, false)?;
        rustix::fs::mknodat(
            CWD,
            self.on_disk(&site)?,
            kind,
            rustix::fs::Mode::from_raw_mode(mode),
            0,
        )?;
        if let Site::Shared(real) = site {
            self.project.tree.pin(&real);
        }
        Ok(())
    }
}

fn kind_of(kind: std::fs::FileType) -> fuser::FileType {
    if kind.is_dir() {
        fuser::FileType::Directory
    } else if kind.is_symlink() {
        fuser::FileType::Symlink
    } else if kind.is_fifo() {
        fuser::FileType::NamedPipe
    } else if kind.is_socket() {
        fuser::FileType::Socket
    } else if kind.is_char_device() {
        fuser::FileType::CharDevice
    } else if kind.is_block_device() {
        fuser::FileType::BlockDevice
    } else {
        fuser::FileType::RegularFile
    }
}
