//! Adapter between the kernel's requests and the view.

use std::ffi::OsStr;
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use fuser::{
    BackgroundSession, Config, Errno, FileAttr, FileHandle, FileType, Filesystem, FopenFlags,
    Generation, INodeNo, LockOwner, Mode, MountOption, OpenAccMode, OpenFlags, Owner, RenameFlags,
    ReplyAttr, ReplyCreate, ReplyData, ReplyDirectory, ReplyEmpty, ReplyEntry, ReplyOpen,
    ReplyStatfs, ReplyWrite, Request, SecurityContext, SetAttr, TimeOrNow, WriteFlags,
};
use rustix::fs::{Timespec, Timestamps, UTIME_NOW, UTIME_OMIT};

use super::{Attributes, Changes, Existing, Handle, View, kind_of, lock};
use crate::view::document::read_at;

struct Adapter(Arc<View>);

const NEW: Generation = Generation(0);

fn permission_bits(mode: Mode) -> u32 {
    u32::from(mode.bits())
}

fn time_spec(time: Option<TimeOrNow>) -> io::Result<Timespec> {
    let special = |tv_nsec| Timespec { tv_sec: 0, tv_nsec };
    Ok(match time {
        None => special(UTIME_OMIT),
        Some(TimeOrNow::Now) => special(UTIME_NOW),
        Some(TimeOrNow::SpecificTime(time)) => {
            // Times before 1970 are of no use in a work tree.
            let since = time.duration_since(UNIX_EPOCH).unwrap_or_default();
            Timespec {
                tv_sec: i64::try_from(since.as_secs()).map_err(io::Error::other)?,
                tv_nsec: since.subsec_nanos().into(),
            }
        }
    })
}

impl Attributes {
    fn to_reply(&self, inode: u64) -> io::Result<FileAttr> {
        let mut attributes = FileAttr::try_from(&self.metadata)?;
        attributes.ino = INodeNo(inode);
        attributes.size = self.size;
        attributes.blocks = self.size.div_ceil(512);
        if self.metadata.is_dir() {
            // "Not counted". The real number would tell of hidden directories.
            attributes.nlink = 1;
        }
        if let Some(modified) = self.modified {
            attributes.mtime = modified;
            attributes.ctime = SystemTime::now();
        }
        Ok(attributes)
    }
}

impl Adapter {
    /// Describes a path to the kernel, which then holds a reference to it.
    fn introduce(&self, path: &Path) -> io::Result<(Attributes, FileAttr)> {
        let known = lock(&self.0.nodes).inode(path);
        let attributes = match known {
            // An open file can be ahead of what is on disk.
            Some(inode) => {
                self.0.existing(path)?;
                self.0.attributes(inode)?
            }
            None => self.0.attributes_at(path)?,
        };
        let inode = lock(&self.0.nodes).refer(path);
        let reply = attributes.to_reply(inode)?;
        Ok((attributes, reply))
    }

    fn answer_entry(&self, path: io::Result<std::path::PathBuf>, reply: ReplyEntry) {
        match path.and_then(|path| self.introduce(&path)) {
            Ok((attributes, file)) => reply.entry_with_ttls(
                &attributes.lifetime,
                &attributes.lifetime.max(NAME_LIFETIME),
                &file,
                NEW,
            ),
            Err(error) => reply.error(error.into()),
        }
    }
}

fn answer(result: io::Result<()>, reply: ReplyEmpty) {
    match result {
        Ok(()) => reply.ok(),
        Err(error) => reply.error(error.into()),
    }
}

fn answer_attributes(inode: u64, result: io::Result<Attributes>, reply: ReplyAttr) {
    match result.and_then(|found| Ok((found.lifetime, found.to_reply(inode)?))) {
        Ok((lifetime, attributes)) => reply.attr(&lifetime, &attributes),
        Err(error) => reply.error(error.into()),
    }
}

fn wants_write(flags: OpenFlags) -> bool {
    match flags.acc_mode() {
        OpenAccMode::O_RDONLY => false,
        OpenAccMode::O_WRONLY | OpenAccMode::O_RDWR => true,
    }
}

/// Whether every write goes to the end, wherever that is by then.
fn appends(flags: OpenFlags) -> bool {
    let bits = u32::from_ne_bytes(flags.0.to_ne_bytes());
    rustix::fs::OFlags::from_bits_retain(bits).contains(rustix::fs::OFlags::APPEND)
}

/// How long a name may be remembered whose attributes may not.
const NAME_LIFETIME: Duration = Duration::from_secs(1);

impl Filesystem for Adapter {
    fn destroy(&self) {
        self.0.save_all();
    }

    fn lookup(&self, _: &Request, parent: INodeNo, name: &OsStr, reply: ReplyEntry) {
        self.answer_entry(self.0.child(parent.0, name), reply);
    }

    fn forget(&self, _: &Request, ino: INodeNo, nlookup: u64) {
        lock(&self.0.nodes).forget(ino.0, nlookup);
    }

    fn getattr(&self, _: &Request, ino: INodeNo, _: Option<FileHandle>, reply: ReplyAttr) {
        answer_attributes(ino.0, self.0.attributes(ino.0), reply);
    }

    fn setattr(
        &self,
        _: &Request,
        ino: INodeNo,
        changes: SetAttr,
        _: Option<FileHandle>,
        _: bool,
        reply: ReplyAttr,
    ) {
        let times = if changes.atime.is_none() && changes.mtime.is_none() {
            Ok(None)
        } else {
            time_spec(changes.atime).and_then(|last_access| {
                let last_modification = time_spec(changes.mtime)?;
                Ok(Some(Timestamps { last_access, last_modification }))
            })
        };
        let result = times.and_then(|times| {
            let changes = Changes {
                mode: changes.mode.map(permission_bits),
                owner: (changes.uid, changes.gid),
                size: changes.size,
                times,
            };
            self.0.change(ino.0, &changes)
        });
        answer_attributes(ino.0, result, reply);
    }

    fn readlink(&self, _: &Request, ino: INodeNo, reply: ReplyData) {
        match self.0.path_of(ino.0).and_then(|path| self.0.link_target(&path)) {
            Ok(target) => reply.data(target.as_os_str().as_encoded_bytes()),
            Err(error) => reply.error(error.into()),
        }
    }

    fn mknod(
        &self,
        _: &Request,
        parent: INodeNo,
        name: &OsStr,
        kind: FileType,
        mode: Mode,
        _: Mode,
        _: u32,
        _: Owner,
        _: &[SecurityContext<'_>],
        reply: ReplyEntry,
    ) {
        let kind = match kind {
            FileType::NamedPipe => rustix::fs::FileType::Fifo,
            FileType::Socket => rustix::fs::FileType::Socket,
            FileType::RegularFile => rustix::fs::FileType::RegularFile,
            FileType::CharDevice
            | FileType::BlockDevice
            | FileType::Directory
            | FileType::Symlink => return reply.error(Errno::EPERM),
        };
        let created = self.0.child(parent.0, name).and_then(|path| {
            self.0.make_special(&path, permission_bits(mode), kind)?;
            Ok(path)
        });
        self.answer_entry(created, reply);
    }

    fn mkdir(
        &self,
        _: &Request,
        parent: INodeNo,
        name: &OsStr,
        mode: Mode,
        _: Mode,
        _: Owner,
        _: &[SecurityContext<'_>],
        reply: ReplyEntry,
    ) {
        let created = self.0.child(parent.0, name).and_then(|path| {
            self.0.make_directory(&path, permission_bits(mode))?;
            Ok(path)
        });
        self.answer_entry(created, reply);
    }

    fn unlink(&self, _: &Request, parent: INodeNo, name: &OsStr, reply: ReplyEmpty) {
        answer(self.0.child(parent.0, name).and_then(|path| self.0.remove_file(&path)), reply);
    }

    fn rmdir(&self, _: &Request, parent: INodeNo, name: &OsStr, reply: ReplyEmpty) {
        answer(self.0.child(parent.0, name).and_then(|path| self.0.remove_directory(&path)), reply);
    }

    fn symlink(
        &self,
        _: &Request,
        parent: INodeNo,
        link_name: &OsStr,
        target: &Path,
        _: Owner,
        _: &[SecurityContext<'_>],
        reply: ReplyEntry,
    ) {
        let created = self.0.child(parent.0, link_name).and_then(|path| {
            self.0.make_link(&path, target)?;
            Ok(path)
        });
        self.answer_entry(created, reply);
    }

    fn rename(
        &self,
        _: &Request,
        parent: INodeNo,
        name: &OsStr,
        newparent: INodeNo,
        newname: &OsStr,
        flags: RenameFlags,
        _: Option<Owner>,
        reply: ReplyEmpty,
    ) {
        let existing = if flags.is_empty() {
            Existing::Replace
        } else if flags == RenameFlags::RENAME_NOREPLACE {
            Existing::Keep
        } else {
            return reply.error(Errno::EINVAL);
        };
        let result = self.0.child(parent.0, name).and_then(|from| {
            let to = self.0.child(newparent.0, newname)?;
            self.0.rename(&from, &to, existing)
        });
        answer(result, reply);
    }

    fn link(
        &self,
        _: &Request,
        ino: INodeNo,
        newparent: INodeNo,
        newname: &OsStr,
        reply: ReplyEntry,
    ) {
        let created = self.0.path_of(ino.0).and_then(|from| {
            let to = self.0.child(newparent.0, newname)?;
            self.0.hard_link(&from, &to)?;
            Ok(to)
        });
        self.answer_entry(created, reply);
    }

    fn open(&self, _: &Request, ino: INodeNo, flags: OpenFlags, _: bool, reply: ReplyOpen) {
        match self.0.open(ino.0, wants_write(flags), appends(flags)) {
            Ok((handle, keep)) => {
                let flags = if keep { FopenFlags::FOPEN_KEEP_CACHE } else { FopenFlags::empty() };
                reply.opened(FileHandle(handle), flags);
            }
            Err(error) => reply.error(error.into()),
        }
    }

    fn create(
        &self,
        _: &Request,
        parent: INodeNo,
        name: &OsStr,
        mode: Mode,
        _: Mode,
        flags: OpenFlags,
        _: bool,
        _: Owner,
        _: &[SecurityContext<'_>],
        reply: ReplyCreate,
    ) {
        let created = self.0.child(parent.0, name).and_then(|path| {
            let (inode, handle) = self.0.create(&path, permission_bits(mode), appends(flags))?;
            let attributes = self.0.attributes(inode)?;
            Ok((attributes.lifetime, attributes.to_reply(inode)?, handle))
        });
        match created {
            Ok((lifetime, file, handle)) => {
                reply.created_with_ttls(
                    &lifetime,
                    &lifetime.max(NAME_LIFETIME),
                    &file,
                    NEW,
                    FileHandle(handle),
                    FopenFlags::empty(),
                );
            }
            Err(error) => reply.error(error.into()),
        }
    }

    fn read(
        &self,
        _: &Request,
        _: INodeNo,
        fh: FileHandle,
        offset: u64,
        size: u32,
        _: OpenFlags,
        _: Option<LockOwner>,
        reply: ReplyData,
    ) {
        let result = usize::try_from(size).map_err(io::Error::other).and_then(|size| {
            match self.0.handle(fh.0)? {
                Handle::Document { document, .. } => lock(&document).read(offset, size),
                Handle::File { file, .. } => read_at(&file, offset, size),
                Handle::Directory(_) => Err(io::ErrorKind::IsADirectory.into()),
            }
        });
        match result {
            Ok(data) => reply.data(&data),
            Err(error) => reply.error(error.into()),
        }
    }

    fn write(
        &self,
        _: &Request,
        _: INodeNo,
        fh: FileHandle,
        offset: u64,
        data: &[u8],
        write_flags: WriteFlags,
        _: OpenFlags,
        _: Option<LockOwner>,
        reply: ReplyWrite,
    ) {
        let cached = write_flags.contains(WriteFlags::FUSE_WRITE_CACHE);
        let result =
            self.0.handle(fh.0).and_then(|handle| self.0.write(&handle, offset, data, cached));
        match result.and_then(|()| u32::try_from(data.len()).map_err(io::Error::other)) {
            Ok(size) => reply.written(size),
            Err(error) => reply.error(error.into()),
        }
    }

    fn flush(&self, _: &Request, ino: INodeNo, fh: FileHandle, _: LockOwner, reply: ReplyEmpty) {
        let result = self.0.handle(fh.0).and_then(|handle| match handle {
            Handle::Document { document, .. } => {
                self.0.save_on_request(ino.0, &mut lock(&document))
            }
            Handle::File { .. } | Handle::Directory(_) => Ok(()),
        });
        answer(result, reply);
    }

    fn release(
        &self,
        _: &Request,
        _: INodeNo,
        fh: FileHandle,
        _: OpenFlags,
        _: Option<LockOwner>,
        _: bool,
        reply: ReplyEmpty,
    ) {
        let handle = lock(&self.0.handles).remove(&fh.0);
        answer(
            match handle {
                Some(Handle::Document { inode, .. }) => self.0.close_document(inode),
                Some(Handle::File { .. } | Handle::Directory(_)) | None => Ok(()),
            },
            reply,
        );
    }

    fn fsync(&self, _: &Request, ino: INodeNo, fh: FileHandle, _: bool, reply: ReplyEmpty) {
        let result = self.0.handle(fh.0).and_then(|handle| match handle {
            Handle::Document { document, .. } => {
                let mut document = lock(&document);
                self.0.save_on_request(ino.0, &mut document)?;
                document.file.sync_data()
            }
            Handle::File { file, .. } => file.sync_data(),
            Handle::Directory(_) => Ok(()),
        });
        answer(result, reply);
    }

    fn opendir(&self, _: &Request, ino: INodeNo, _: OpenFlags, reply: ReplyOpen) {
        match self.0.path_of(ino.0).and_then(|path| self.0.list(&path)) {
            Ok(list) => {
                let handle = self.0.remember(Handle::Directory(Arc::new(list)));
                reply.opened(FileHandle(handle), FopenFlags::empty());
            }
            Err(error) => reply.error(error.into()),
        }
    }

    fn readdir(
        &self,
        _: &Request,
        ino: INodeNo,
        fh: FileHandle,
        offset: u64,
        mut reply: ReplyDirectory,
    ) {
        let list = match self.0.handle(fh.0) {
            Ok(Handle::Directory(list)) => list,
            Ok(Handle::Document { .. } | Handle::File { .. }) => {
                return reply.error(Errno::ENOTDIR);
            }
            Err(error) => return reply.error(error.into()),
        };
        let dots = [".", ".."].map(|name| (ino.0, FileType::Directory, OsStr::new(name)));
        let entries = dots.into_iter().chain(
            list.iter().map(|entry| (entry.inode, kind_of(entry.kind), entry.name.as_ref())),
        );
        for (position, (inode, kind, name)) in (1..).zip(entries) {
            if position > offset && reply.add(INodeNo(inode), position, kind, name) {
                break;
            }
        }
        reply.ok();
    }

    fn releasedir(&self, _: &Request, _: INodeNo, fh: FileHandle, _: OpenFlags, reply: ReplyEmpty) {
        lock(&self.0.handles).remove(&fh.0);
        reply.ok();
    }

    fn statfs(&self, _: &Request, _: INodeNo, reply: ReplyStatfs) {
        match rustix::fs::statvfs(&self.0.private) {
            Ok(disk) => reply.statfs(
                disk.f_blocks,
                disk.f_bfree,
                disk.f_bavail,
                disk.f_files,
                disk.f_ffree,
                u32::try_from(disk.f_bsize).unwrap_or(4096),
                255,
                u32::try_from(disk.f_frsize).unwrap_or(4096),
            ),
            Err(error) => reply.error(io::Error::from(error).into()),
        }
    }
}

fn settings(unmounts_itself: bool) -> Config {
    let mut config = Config::default();
    config.mount_options = vec![
        MountOption::FSName("work".to_owned()),
        MountOption::DefaultPermissions,
        MountOption::NoDev,
        MountOption::NoSuid,
    ];
    if unmounts_itself {
        config.mount_options.push(MountOption::AutoUnmount);
    }
    config.n_threads = Some(8);
    config.clone_fd = true;
    config
}

/// Mounts a view. It ends when the returned session is dropped.
///
/// # Errors
/// When FUSE is not available or refuses the mount point.
pub fn mount(view: &Arc<View>, target: &Path) -> Result<BackgroundSession> {
    let attempt = |unmounts_itself| {
        fuser::spawn_mount(Adapter(Arc::clone(view)), target, &settings(unmounts_itself))
    };
    let session = attempt(true)
        .or_else(|error| {
            // Before fuse3 3.15, only root's mounts can end with a killed
            // process. `release_stale` clears what such a process left.
            if error.kind() == io::ErrorKind::InvalidInput { attempt(false) } else { Err(error) }
        })
        .with_context(|| {
            format!(
                "cannot mount at {}; FUSE needs /dev/fuse and the fuse3 package",
                target.display()
            )
        })?;
    let waiting = Arc::downgrade(view);
    std::thread::spawn(move || {
        while let Some(view) = waiting.upgrade() {
            view.save_waiting();
            drop(view);
            std::thread::sleep(super::UNSAVED / 2);
        }
    });
    Ok(session)
}

/// Unmounts a view whose process was killed.
///
/// # Errors
/// When the directory stays unusable.
pub fn release_stale(target: &Path) -> Result<()> {
    const PATIENCE: u32 = 40;
    let is_stale = || {
        std::fs::metadata(target).is_err_and(|error| {
            error.raw_os_error() == Some(rustix::io::Errno::NOTCONN.raw_os_error())
        })
    };
    // The helper of the killed process may be unmounting at this moment, so
    // only the result counts, not whether this attempt had anything to do.
    for _ in 0..PATIENCE {
        if !is_stale() {
            return Ok(());
        }
        std::process::Command::new("fusermount3")
            .args(["-u", "-z", "-q", "--"])
            .arg(target)
            .status()
            .context("cannot start fusermount3")?;
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    bail!("{} is left from an earlier run and cannot be unmounted", target.display())
}
