//! Inode numbers for paths of the view.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub const ROOT: u64 = 1;

#[derive(Debug)]
struct Node {
    /// `None` once the path has been deleted or taken over.
    path: Option<PathBuf>,
    lookups: u64,
}

/// The inodes the kernel knows about.
#[derive(Debug)]
pub struct Nodes {
    by_inode: HashMap<u64, Node>,
    by_path: HashMap<PathBuf, u64>,
    next: u64,
}

impl Default for Nodes {
    fn default() -> Self {
        let root = Node {
            path: Some(PathBuf::new()),
            lookups: 1,
        };
        Self {
            by_inode: HashMap::from([(ROOT, root)]),
            by_path: HashMap::from([(PathBuf::new(), ROOT)]),
            next: ROOT + 1,
        }
    }
}

impl Nodes {
    pub fn path(&self, inode: u64) -> Option<&Path> {
        self.by_inode
            .get(&inode)
            .and_then(|node| node.path.as_deref())
    }

    pub fn inode(&self, path: &Path) -> Option<u64> {
        self.by_path.get(path).copied()
    }

    /// Returns the inode of a path and counts one more reference to it.
    pub fn refer(&mut self, path: &Path) -> u64 {
        if let Some(inode) = self.inode(path) {
            if let Some(node) = self.by_inode.get_mut(&inode) {
                node.lookups += 1;
            }
            return inode;
        }
        let inode = self.next;
        self.next += 1;
        self.by_path.insert(path.to_owned(), inode);
        self.by_inode.insert(
            inode,
            Node {
                path: Some(path.to_owned()),
                lookups: 1,
            },
        );
        inode
    }

    pub fn forget(&mut self, inode: u64, count: u64) {
        let Some(node) = self.by_inode.get_mut(&inode) else {
            return;
        };
        node.lookups = node.lookups.saturating_sub(count);
        if node.lookups == 0
            && inode != ROOT
            && let Some(node) = self.by_inode.remove(&inode)
            && let Some(path) = node.path
        {
            self.by_path.remove(&path);
        }
    }

    /// Separates an inode from its path, because the path is gone.
    pub fn detach(&mut self, path: &Path) {
        if let Some(inode) = self.by_path.remove(path)
            && let Some(node) = self.by_inode.get_mut(&inode)
        {
            node.path = None;
        }
    }

    /// Follows a rename, for a directory with everything below it.
    pub fn rename(&mut self, from: &Path, to: &Path, is_directory: bool) {
        self.detach(to);
        let moved: Vec<PathBuf> = if is_directory {
            self.by_path
                .keys()
                .filter(|path| path.starts_with(from))
                .cloned()
                .collect()
        } else {
            vec![from.to_owned()]
        };
        for old in moved {
            let Ok(rest) = old.strip_prefix(from) else {
                continue;
            };
            let new = if rest.as_os_str().is_empty() {
                to.to_owned()
            } else {
                to.join(rest)
            };
            if let Some(inode) = self.by_path.remove(&old) {
                self.by_path.insert(new.clone(), inode);
                if let Some(node) = self.by_inode.get_mut(&inode) {
                    node.path = Some(new);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::Nodes;

    #[test]
    fn a_renamed_directory_takes_its_content_along() {
        let mut nodes = Nodes::default();
        let file = nodes.refer(Path::new("a/b/c"));
        let other = nodes.refer(Path::new("ab"));
        nodes.rename(Path::new("a"), Path::new("z"), true);
        assert_eq!(nodes.path(file), Some(Path::new("z/b/c")));
        assert_eq!(nodes.path(other), Some(Path::new("ab")));
    }

    #[test]
    fn a_replaced_file_keeps_its_inode_without_a_path() {
        let mut nodes = Nodes::default();
        let old = nodes.refer(Path::new("a"));
        let new = nodes.refer(Path::new("b"));
        nodes.rename(Path::new("b"), Path::new("a"), false);
        assert_eq!(nodes.path(old), None);
        assert_eq!(nodes.inode(Path::new("a")), Some(new));
        nodes.forget(old, 1);
        assert_eq!(nodes.inode(Path::new("a")), Some(new));
    }
}
