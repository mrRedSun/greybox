//! The live view: which file a path stands for, and what it contains.

mod document;
mod fuse;
mod nodes;

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs::{File, Metadata, OpenOptions};
use std::io;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use greybox_core::{Content, classify};
use rustix::fs::{AtFlags, CWD, RenameFlags, Timestamps};
use rustix::io::Errno;

use crate::content::{Inspection, inspect};
use crate::names::{self, Location};
use crate::project::Project;
use crate::state::Journal;
use crate::tree::Place;

use document::{Body, Document, Stamp, overwrite};
use nodes::Nodes;

pub use fuse::{mount, release_stale};

/// How long the kernel may rely on what it knows. The real checkout can
/// change from outside; the sandbox's own files cannot.
const SHARED_LIFETIME: Duration = Duration::from_secs(1);
const PRIVATE_LIFETIME: Duration = Duration::from_secs(30);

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
    Text(u64),
    Direct,
    Hidden,
}

/// The content of a file of the checkout, ready to be shown.
#[derive(Debug)]
enum Loaded {
    Text(Vec<u8>),
    Direct,
    Hidden,
}

#[derive(Debug, Clone)]
struct Listed {
    inode: u64,
    kind: std::fs::FileType,
    name: std::ffi::OsString,
}

#[derive(Debug, Clone)]
enum Handle {
    Document {
        inode: u64,
        document: Arc<Mutex<Document>>,
    },
    File {
        inode: u64,
        file: Arc<File>,
    },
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
    journal: Journal,
    nodes: Mutex<Nodes>,
    facts: Mutex<HashMap<PathBuf, (Stamp, Shown)>>,
    /// Text that would not read back as written, because it has a real term.
    verbatim: Mutex<HashMap<PathBuf, (Stamp, String)>>,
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
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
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
    pub fn new(project: Project, location: Location, private: PathBuf, journal: Journal) -> Self {
        Self {
            project,
            location,
            private,
            journal,
            nodes: Mutex::default(),
            facts: Mutex::default(),
            verbatim: Mutex::default(),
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
        lock(&self.nodes)
            .path(inode)
            .map(Path::to_owned)
            .ok_or_else(|| Errno::NOENT.into())
    }

    fn child(&self, parent: u64, name: &OsStr) -> io::Result<PathBuf> {
        Ok(self.path_of(parent)?.join(name))
    }

    fn max_text(&self) -> u64 {
        self.project.config.files.max_text_bytes
    }

    fn stand_in(&self, path: &Path) -> Option<PathBuf> {
        self.project
            .config
            .files
            .replace
            .iter()
            .find(|replacement| Path::new(&replacement.path) == path)
            .map(|replacement| self.real(Path::new(&replacement.with)))
    }

    // --- Content -----------------------------------------------------------

    fn load(&self, path: &Path, file: &mut File) -> io::Result<(Stamp, Loaded)> {
        let stamp = Stamp::from(&file.metadata()?);
        if let Some((known, text)) = lock(&self.verbatim).get(path)
            && *known == stamp
        {
            return Ok((stamp, Loaded::Text(text.clone().into_bytes())));
        }
        let lexicon = &self.project.lexicon;
        let loaded = match inspect(file, lexicon, self.max_text())? {
            Inspection::Text(real) => {
                let shown = lexicon.disguise(&real).into_bytes();
                if lexicon.find_real(&shown).is_some() {
                    Loaded::Hidden
                } else {
                    Loaded::Text(shown)
                }
            }
            Inspection::Plain => Loaded::Direct,
            Inspection::Telling => Loaded::Hidden,
        };
        let shown = match &loaded {
            Loaded::Text(bytes) => Shown::Text(length(bytes)?),
            Loaded::Direct => Shown::Direct,
            Loaded::Hidden => Shown::Hidden,
        };
        lock(&self.facts).insert(path.to_owned(), (stamp, shown));
        Ok((stamp, loaded))
    }

    fn shown(&self, path: &Path, metadata: &Metadata) -> io::Result<Shown> {
        let stamp = Stamp::from(metadata);
        if let Some((known, shown)) = lock(&self.facts).get(path)
            && *known == stamp
        {
            return Ok(*shown);
        }
        let (_, loaded) = self.load(path, &mut open_with(&self.real(path), false)?)?;
        Ok(match loaded {
            Loaded::Text(bytes) => Shown::Text(length(&bytes)?),
            Loaded::Direct => Shown::Direct,
            Loaded::Hidden => Shown::Hidden,
        })
    }

    /// Remembers what was just written to a file of the checkout.
    fn settle(&self, path: &Path, stamp: Stamp, shown: &[u8]) -> io::Result<()> {
        let lexicon = &self.project.lexicon;
        let state = match classify(shown, self.max_text()) {
            Content::Text(text) => {
                let tells = lexicon.find_real(shown).is_some();
                if tells || lexicon.disguise(&lexicon.restore(text)) != text {
                    if tells {
                        self.journal
                            .note(&format!("real term written to {}", path.display()));
                    }
                    lock(&self.verbatim).insert(path.to_owned(), (stamp, text.to_owned()));
                } else {
                    lock(&self.verbatim).remove(path);
                }
                Shown::Text(length(shown)?)
            }
            Content::Opaque => Shown::Direct,
        };
        lock(&self.facts).insert(path.to_owned(), (stamp, state));
        self.rules_changed(path);
        Ok(())
    }

    fn translated_back<'a>(&self, shown: &'a [u8]) -> std::borrow::Cow<'a, [u8]> {
        match classify(shown, self.max_text()) {
            Content::Text(text) => self.project.lexicon.restore(text).into_bytes().into(),
            Content::Opaque => shown.into(),
        }
    }

    fn rules_changed(&self, path: &Path) {
        if path.file_name() == Some(OsStr::new(".gitignore"))
            && let Some(directory) = path.parent()
        {
            self.project.tree.reload(directory);
        }
    }

    fn save(&self, inode: u64, document: &mut Document) -> io::Result<()> {
        let Body::Memory {
            bytes,
            dirty_since: dirty_since @ Some(_),
        } = &mut document.body
        else {
            return Ok(());
        };
        overwrite(&document.file, &self.translated_back(bytes))?;
        *dirty_since = None;
        document.stamp = Stamp::from(&document.file.metadata()?);
        let path = lock(&self.nodes).path(inode).map(Path::to_owned);
        if let Some(real) = path.and_then(|path| self.real_path(&path)) {
            self.settle(&real, document.stamp, bytes)?;
        }
        Ok(())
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
        if self.project.tree.place(&real, metadata.is_dir()) != Place::Shared {
            return Ok(None);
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
                if self.project.tree.place(&real, is_directory) == Place::Shared
                    && !self.has_hidden_content(&real)?
                {
                    return Ok(Site::Shared(real));
                }
            }
            None => self
                .journal
                .note(&format!("real term in the new name {}", path.display())),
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
                Attributes {
                    size: extent,
                    ..plain(SHARED_LIFETIME, metadata)
                }
            }
            Site::Shared(real) => {
                let extent = if metadata.is_file() {
                    match self.shown(&real, &metadata)? {
                        Shown::Text(bytes) => bytes,
                        Shown::Direct | Shown::Hidden => metadata.len(),
                    }
                } else if metadata.is_symlink() {
                    length(self.link_target(path)?.as_os_str().as_encoded_bytes())?
                } else {
                    metadata.len()
                };
                Attributes {
                    size: extent,
                    ..plain(SHARED_LIFETIME, metadata)
                }
            }
        })
    }

    fn attributes(&self, inode: u64) -> io::Result<Attributes> {
        let document = lock(&self.documents)
            .get(&inode)
            .map(|(_, document)| Arc::clone(document));
        if let Some(document) = document {
            let document = lock(&document);
            let (size, modified) = document.extent()?;
            let metadata = document.file.metadata()?;
            // An unchanged document may be out of date; the disk decides.
            if document.is_dirty()
                || document.stamp == Stamp::from(&metadata)
                || metadata.nlink() == 0
            {
                return Ok(Attributes {
                    metadata,
                    size,
                    modified,
                    lifetime: SHARED_LIFETIME,
                });
            }
        }
        match self.path_of(inode) {
            Ok(path) => self.attributes_at(&path),
            Err(error) => {
                let open = lock(&self.handles)
                    .values()
                    .find_map(|handle| match handle {
                        Handle::File { inode: owner, file } if *owner == inode => {
                            Some(Arc::clone(file))
                        }
                        Handle::File { .. } | Handle::Document { .. } | Handle::Directory(_) => {
                            None
                        }
                    });
                let metadata = open.ok_or(error)?.metadata()?;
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
            if changes.owner != (None, None) {
                std::os::unix::fs::lchown(&file, changes.owner.0, changes.owner.1)?;
            }
            if let Some(mode) = changes.mode
                && !metadata.is_symlink()
            {
                std::fs::set_permissions(&file, std::fs::Permissions::from_mode(mode))?;
            }
            if let Some(times) = &changes.times {
                self.save_open(inode)?;
                rustix::fs::utimensat(CWD, &file, times, AtFlags::SYMLINK_NOFOLLOW)?;
            }
            self.restamp(inode, &site)?;
        }
        self.attributes(inode)
    }

    /// Notes that only attributes changed, so that known content stays valid.
    fn restamp(&self, inode: u64, site: &Site) -> io::Result<()> {
        let Site::Shared(real) = site else {
            return Ok(());
        };
        let stamp = Stamp::from(&std::fs::symlink_metadata(self.real(real))?);
        if let Some((known, _)) = lock(&self.verbatim).get_mut(real) {
            *known = stamp;
        }
        let document = lock(&self.documents)
            .get(&inode)
            .map(|(_, document)| Arc::clone(document));
        if let Some(document) = document {
            lock(&document).stamp = stamp;
        }
        Ok(())
    }

    fn resize(&self, inode: u64, size: u64) -> io::Result<()> {
        let open = lock(&self.handles)
            .values()
            .find_map(|handle| match handle {
                Handle::File { inode: owner, file } if *owner == inode => Some(Arc::clone(file)),
                Handle::File { .. } | Handle::Document { .. } | Handle::Directory(_) => None,
            });
        let path = match (self.path_of(inode), open) {
            (Ok(path), _) => path,
            (Err(_), Some(file)) => return file.set_len(size),
            (Err(error), None) => {
                let document = lock(&self.documents)
                    .get(&inode)
                    .map(|(_, document)| Arc::clone(document));
                let document = document.ok_or(error)?;
                return lock(&document).resize(size);
            }
        };
        match self.existing(&path)?.0 {
            Site::Private(stored) => OpenOptions::new().write(true).open(stored)?.set_len(size),
            Site::Replaced(_) => Err(Errno::ACCESS.into()),
            Site::Shared(real) => {
                let document = self.open_document(inode, &real, true)?;
                let result = {
                    let mut document = lock(&document);
                    document
                        .resize(size)
                        .and_then(|()| self.save(inode, &mut document))
                };
                self.close_document(inode)?;
                result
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
        lock(&self.handles)
            .get(&number)
            .cloned()
            .ok_or_else(|| Errno::BADF.into())
    }

    fn document_from(&self, real: &Path, mut file: File, writable: bool) -> io::Result<Document> {
        let (stamp, loaded) = self.load(real, &mut file)?;
        let body = match loaded {
            Loaded::Text(bytes) => Body::Memory {
                bytes,
                dirty_since: None,
            },
            Loaded::Direct => Body::Direct,
            Loaded::Hidden => return Err(Errno::NOENT.into()),
        };
        let max_text = usize::try_from(self.max_text()).map_err(io::Error::other)?;
        Ok(Document {
            file,
            writable,
            body,
            stamp,
            max_text,
        })
    }

    fn open_document(
        &self,
        inode: u64,
        real: &Path,
        writable: bool,
    ) -> io::Result<Arc<Mutex<Document>>> {
        let mut documents = lock(&self.documents);
        if let Some((count, shared)) = documents.get_mut(&inode) {
            let mut document = lock(shared);
            let current = Stamp::from(&std::fs::metadata(self.real(real))?);
            let stale = !document.is_dirty() && document.stamp != current;
            if stale || (writable && !document.writable) {
                let writable = writable || document.writable;
                let file = open_with(&self.real(real), writable)?;
                if stale {
                    *document = self.document_from(real, file, writable)?;
                } else {
                    document.file = file;
                    document.writable = true;
                }
            }
            drop(document);
            *count += 1;
            return Ok(Arc::clone(shared));
        }
        let file = open_with(&self.real(real), writable)?;
        let document = Arc::new(Mutex::new(self.document_from(real, file, writable)?));
        documents.insert(inode, (1, Arc::clone(&document)));
        Ok(document)
    }

    fn close_document(&self, inode: u64) -> io::Result<()> {
        let document = {
            let mut documents = lock(&self.documents);
            let Some((count, document)) = documents.get_mut(&inode) else {
                return Ok(());
            };
            let document = Arc::clone(document);
            *count -= 1;
            if *count == 0 {
                self.save(inode, &mut lock(&document))?;
                documents.remove(&inode);
                return Ok(());
            }
            document
        };
        self.save(inode, &mut lock(&document))
    }

    fn save_open(&self, inode: u64) -> io::Result<()> {
        let document = lock(&self.documents)
            .get(&inode)
            .map(|(_, document)| Arc::clone(document));
        document.map_or(Ok(()), |document| self.save(inode, &mut lock(&document)))
    }

    /// Saves everything that is still open, before the view ends.
    pub fn save_all(&self) {
        let open: Vec<u64> = lock(&self.documents).keys().copied().collect();
        for inode in open {
            if let Err(error) = self.save_open(inode) {
                self.journal
                    .note(&format!("an open file could not be saved: {error}"));
            }
        }
    }

    fn open(&self, inode: u64, writable: bool) -> io::Result<(u64, bool)> {
        let path = self.path_of(inode)?;
        Ok(match self.existing(&path)?.0 {
            Site::Shared(real) => {
                let document = self.open_document(inode, &real, writable)?;
                (self.remember(Handle::Document { inode, document }), false)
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

    fn create(&self, path: &Path, mode: u32) -> io::Result<(u64, u64)> {
        let mut options = OpenOptions::new();
        options.read(true).write(true).mode(mode);
        match self.destination(path, false)? {
            Site::Shared(real) => {
                let file = options.create_new(true).open(self.real(&real))?;
                file.set_permissions(std::fs::Permissions::from_mode(mode))?;
                self.project.tree.pin(&real);
                let document = Arc::new(Mutex::new(self.document_from(&real, file, true)?));
                let inode = lock(&self.nodes).refer(path);
                lock(&self.documents).insert(inode, (1, Arc::clone(&document)));
                Ok((inode, self.remember(Handle::Document { inode, document })))
            }
            Site::Private(stored) => {
                let file = options.create(true).truncate(false).open(&stored)?;
                file.set_permissions(std::fs::Permissions::from_mode(mode))?;
                let inode = lock(&self.nodes).refer(path);
                Ok((
                    inode,
                    self.remember(Handle::File {
                        inode,
                        file: Arc::new(file),
                    }),
                ))
            }
            Site::Replaced(_) => Err(Errno::EXIST.into()),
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
        // Only empty directories can be left in the private counterpart.
        let stored = self.private.join(path);
        if stored.is_dir() {
            std::fs::remove_dir_all(stored)?;
        }
        if let Site::Shared(real) = site {
            match std::fs::remove_dir(self.real(&real)) {
                Err(error) if error.kind() == io::ErrorKind::DirectoryNotEmpty => {
                    self.journal.note(&format!(
                        "{} was removed in the sandbox but still holds files it could not see",
                        real.display()
                    ));
                    lock(&self.removed).insert(real);
                }
                result => result?,
            }
        }
        lock(&self.nodes).detach(path);
        Ok(())
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        let (site, _) = self.existing(path)?;
        std::fs::remove_file(self.on_disk(&site)?)?;
        lock(&self.nodes).detach(path);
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
                let target = self
                    .location
                    .real_target(&self.project.lexicon, target)
                    .ok_or(Errno::INVAL)?;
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
        if let Some(inode) = lock(&self.nodes).inode(from) {
            self.save_open(inode)?;
        }
        match (&source, &self.destination(to, is_directory)?) {
            (Site::Shared(old), Site::Shared(new)) => {
                rustix::fs::renameat_with(
                    CWD,
                    self.real(old),
                    CWD,
                    self.real(new),
                    RenameFlags::empty(),
                )?;
                self.project.tree.pin(new);
                self.move_knowledge(old, new);
                if is_directory {
                    self.move_private(from, to)?;
                }
            }
            (Site::Private(old), Site::Private(new)) => std::fs::rename(old, new)?,
            (Site::Shared(_) | Site::Private(_), _) if !metadata.is_file() => {
                return Err(Errno::XDEV.into());
            }
            (Site::Private(old), Site::Shared(new)) => {
                let shown = std::fs::read(old)?;
                self.replace_real(new, &shown, metadata.permissions())?;
                std::fs::remove_file(old)?;
            }
            (Site::Shared(old), Site::Private(new)) => {
                let mut file = open_with(&self.real(old), false)?;
                match self.load(old, &mut file)?.1 {
                    Loaded::Text(shown) => std::fs::write(new, shown)?,
                    Loaded::Direct => {
                        std::fs::copy(self.real(old), new)?;
                    }
                    Loaded::Hidden => return Err(Errno::NOENT.into()),
                }
                std::fs::set_permissions(new, metadata.permissions())?;
                std::fs::remove_file(self.real(old))?;
                self.rules_changed(old);
            }
            (Site::Replaced(_), _) | (_, Site::Replaced(_)) => return Err(Errno::ACCESS.into()),
        }
        lock(&self.nodes).rename(from, to, is_directory);
        Ok(())
    }

    /// Puts content in place in one step, as the sandbox asked for.
    fn replace_real(
        &self,
        real: &Path,
        shown: &[u8],
        permissions: std::fs::Permissions,
    ) -> io::Result<()> {
        let target = self.real(real);
        let number = self.next.fetch_add(1, Ordering::Relaxed);
        let temporary = target.with_file_name(format!(".greybox-{}-{number}", std::process::id()));
        let written = std::fs::write(&temporary, self.translated_back(shown))
            .and_then(|()| std::fs::set_permissions(&temporary, permissions))
            .and_then(|()| std::fs::rename(&temporary, &target));
        if let Err(error) = written {
            std::fs::remove_file(&temporary)?;
            return Err(error);
        }
        self.project.tree.pin(real);
        self.settle(real, Stamp::from(&std::fs::metadata(&target)?), shown)
    }

    fn move_knowledge(&self, old: &Path, new: &Path) {
        lock(&self.facts).remove(old);
        let kept = lock(&self.verbatim).remove(old);
        if let Some((_, text)) = kept
            && let Ok(metadata) = std::fs::metadata(self.real(new))
        {
            lock(&self.verbatim).insert(new.to_owned(), (Stamp::from(&metadata), text));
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
