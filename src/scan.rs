use pulse_ui::bytes;
use std::{
    collections::{HashMap, HashSet},
    ffi::OsStr,
    fs::{self, File, OpenOptions},
    io::{self, Read},
    ops::Range,
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::Instant,
};
use windows_sys::Win32::Storage::FileSystem::*;

const SKIP: u32 = FILE_ATTRIBUTE_REPARSE_POINT
    | FILE_ATTRIBUTE_OFFLINE
    | FILE_ATTRIBUTE_RECALL_ON_OPEN
    | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS;
const RESTRICT: u32 = FILE_ATTRIBUTE_SYSTEM | FILE_ATTRIBUTE_READONLY;
const MAX_NODES: usize = 2_000_000;
const MAX_NAMES: usize = 128 << 20;
type Id = u32;

pub struct Node {
    pub name: Box<OsStr>,
    pub parent: Id,
    pub size: u64,
    pub files: u32,
    pub folder: bool,
    pub protected: bool,
    modified: u64,
    children: Range<Id>,
}

pub struct Tree {
    pub root: PathBuf,
    pub nodes: Vec<Node>,
    pub skipped: u64,
    pub limited: bool,
    pub largest: Vec<Id>,
    children: Vec<Id>,
    pub elapsed: f32,
}

pub struct Progress<'a> {
    pub cancel: &'a AtomicBool,
    pub update: &'a dyn Fn(String),
}
impl Progress<'_> {
    pub fn check(&self) -> io::Result<()> {
        if self.cancel.load(Ordering::Relaxed) {
            Err(io::Error::other("Cancelled."))
        } else {
            Ok(())
        }
    }
}

pub fn restricted(path: &Path) -> bool {
    const PROTECTED: [&str; 9] = [
        "windows",
        "program files",
        "program files (x86)",
        "programdata",
        "system volume information",
        "$recycle.bin",
        "recovery",
        "boot",
        "$windows.~bt",
    ];
    path.components().any(|part| {
        PROTECTED
            .iter()
            .any(|name| part.as_os_str().eq_ignore_ascii_case(name))
    })
}
pub fn check_path(path: &Path) -> io::Result<()> {
    for part in path.ancestors() {
        if fs::symlink_metadata(part)?.file_attributes() & SKIP != 0 {
            return Err(io::Error::other(
                "Links and online-only locations are not followed.",
            ));
        }
    }
    Ok(())
}

impl Tree {
    pub fn node(&self, id: Id) -> &Node {
        &self.nodes[id as usize]
    }
    pub fn path(&self, mut id: Id) -> PathBuf {
        let mut parts = Vec::new();
        while id != 0 {
            let node = self.node(id);
            parts.push(node.name.as_ref());
            id = node.parent;
        }
        let mut p = self.root.clone();
        p.extend(parts.into_iter().rev());
        p
    }
    pub fn contents(&self, id: Id) -> &[Id] {
        let r = &self.node(id).children;
        &self.children[r.start as usize..r.end as usize]
    }
    pub fn scan(root: PathBuf, progress: &Progress<'_>) -> io::Result<Self> {
        let start = Instant::now();
        let mut tick = start;
        check_path(&root)?;
        if !root.is_absolute() || !root.is_dir() {
            return Err(io::Error::other("Choose a local folder."));
        }
        let mut tree = Self {
            nodes: vec![Node {
                name: root.as_os_str().into(),
                parent: 0,
                size: 0,
                files: 0,
                folder: true,
                protected: restricted(&root),
                modified: 0,
                children: 0..0,
            }],
            root,
            skipped: 0,
            limited: false,
            largest: Vec::new(),
            children: Vec::new(),
            elapsed: 0.,
        };
        let mut pending = vec![0];
        let mut names = 0;
        let mut total = 0u64;
        while let Some(parent) = pending.pop() {
            progress.check()?;
            let path = tree.path(parent);
            let items = match fs::read_dir(&path) {
                Ok(it) => it,
                Err(e) if parent == 0 => return Err(e),
                Err(_) => {
                    tree.skipped += 1;
                    continue;
                }
            };
            let protected = tree.node(parent).protected;
            let first = tree.nodes.len() as Id;
            for entry in items {
                progress.check()?;
                if tree.nodes.len() >= MAX_NODES || names >= MAX_NAMES {
                    tree.limited = true;
                    break;
                }
                let Ok((entry, m)) = entry.and_then(|e| e.metadata().map(|m| (e, m))) else {
                    tree.skipped += 1;
                    continue;
                };
                let attributes = m.file_attributes();
                if attributes & SKIP != 0 || !(m.is_dir() || m.is_file()) {
                    tree.skipped += 1;
                    continue;
                }
                let name = entry.file_name().into_boxed_os_str();
                if name.eq_ignore_ascii_case("$Recycle.Bin")
                    || name.eq_ignore_ascii_case("System Volume Information")
                {
                    tree.skipped += 1;
                    continue;
                }
                names += name.len();
                let folder = m.is_dir();
                let id = tree.nodes.len() as Id;
                let size = if folder {
                    pending.push(id);
                    0
                } else {
                    tree.largest.push(id);
                    m.len()
                };
                total = total.saturating_add(size);
                let protected = protected
                    || if folder {
                        restricted(Path::new(&name))
                    } else {
                        attributes & RESTRICT != 0
                    };
                tree.nodes.push(Node {
                    name,
                    parent,
                    size,
                    modified: m.last_write_time(),
                    folder,
                    files: u32::from(!folder),
                    protected,
                    children: 0..0,
                });
                if tree.nodes.len().is_multiple_of(128) && tick.elapsed().as_millis() >= 125 {
                    (progress.update)(format!(
                        "{} files   /   {}   /   {}",
                        tree.largest.len(),
                        bytes(total),
                        path.display()
                    ));
                    tick = Instant::now();
                }
            }
            let end = tree.nodes.len() as Id;
            tree.nodes[parent as usize].children = first..end;
            if tree.limited {
                break;
            }
        }
        progress.check()?;
        (progress.update)(format!("Indexing {} entries", tree.nodes.len()));
        for index in (1..tree.nodes.len()).rev() {
            if index.is_multiple_of(4096) {
                progress.check()?;
            }
            let n = &tree.nodes[index];
            let (parent, amount, count) = (n.parent, n.size, n.files);
            let dir = &mut tree.nodes[parent as usize];
            dir.size = dir.size.saturating_add(amount);
            dir.files += count;
        }
        let by_size = |&id: &Id| (std::cmp::Reverse(tree.nodes[id as usize].size), id);
        tree.largest.sort_unstable_by_key(by_size);
        progress.check()?;
        tree.children = (0..tree.nodes.len() as Id).collect();
        for n in tree
            .nodes
            .iter()
            .filter(|n| n.folder && n.children.len() > 1)
        {
            progress.check()?;
            let r = &n.children;
            tree.children[r.start as usize..r.end as usize].sort_unstable_by_key(by_size);
        }
        tree.elapsed = start.elapsed().as_secs_f32();
        progress.check()?;
        Ok(tree)
    }
    pub fn verify(&self, id: Id) -> io::Result<PathBuf> {
        let path = self.path(id);
        let n = self.node(id);
        check_path(&path)?;
        let m = fs::symlink_metadata(&path)?;
        if n.folder
            || n.protected
            || !m.is_file()
            || m.file_attributes() & RESTRICT != 0
            || m.len() != n.size
            || m.last_write_time() != n.modified
            || restricted(&path)
        {
            return Err(io::Error::other("File changed or protected. Scan again."));
        }
        Ok(path)
    }
}

fn open(tree: &Tree, id: Id) -> io::Result<(File, (u32, u32, u32))> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_SEQUENTIAL_SCAN)
        .open(tree.verify(id)?)?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let m = file.metadata()?;
    if !m.is_file()
        || m.file_attributes() & SKIP != 0
        || m.last_write_time() != tree.node(id).modified
        || m.len() != tree.node(id).size
    {
        return Err(io::Error::other("File changed during scan."));
    }
    Ok((
        file,
        (
            info.dwVolumeSerialNumber,
            info.nFileIndexHigh,
            info.nFileIndexLow,
        ),
    ))
}

fn hash(
    file: &mut File,
    limit: u64,
    scratch: &mut [u8],
    progress: &Progress<'_>,
) -> io::Result<blake3::Hash> {
    let mut reader = file.take(limit);
    let mut hasher = blake3::Hasher::new();
    while reader.limit() > 0 {
        progress.check()?;
        let len = reader.read(scratch)?;
        if len == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "File changed.",
            ));
        }
        hasher.update(&scratch[..len]);
    }
    Ok(hasher.finalize())
}

pub struct Matches {
    pub groups: Vec<Vec<Id>>,
    pub lookup: HashMap<Id, usize>,
    pub skipped: usize,
    pub redundant: u64,
}
pub fn duplicates(tree: &Tree, min: u64, progress: &Progress<'_>) -> io::Result<Matches> {
    let mut result = Matches {
        groups: Vec::new(),
        lookup: HashMap::new(),
        skipped: 0,
        redundant: 0,
    };
    let mut scratch = vec![0; 256 << 10];
    let mut checked = 0;
    let mut tick = Instant::now();
    for group in tree
        .largest
        .chunk_by(|a, b| tree.node(*a).size == tree.node(*b).size)
    {
        let size = tree.node(group[0]).size;
        if size < min {
            break;
        }
        progress.check()?;
        if group.len() < 2 {
            continue;
        }
        let mut seen = HashSet::new();
        let mut prefixes = HashMap::<_, Vec<_>>::new();
        for &id in group {
            progress.check()?;
            if tree.node(id).protected {
                continue;
            }
            checked += 1;
            if tick.elapsed().as_millis() > 125 {
                (progress.update)(format!(
                    "Checking {checked} candidates   /   {} per file",
                    bytes(size)
                ));
                tick = Instant::now();
            }
            let Ok((mut file, key)) = open(tree, id) else {
                result.skipped += 1;
                continue;
            };
            if !seen.insert(key) {
                result.skipped += 1;
                continue;
            }
            match hash(&mut file, size.min(64 << 10), &mut scratch, progress) {
                Ok(value) => prefixes.entry(value).or_default().push(id),
                Err(_) => result.skipped += 1,
            }
        }
        for ids in prefixes.into_values().filter(|v| v.len() > 1) {
            let mut full = HashMap::<_, Vec<_>>::new();
            for id in ids {
                progress.check()?;
                let digest = open(tree, id)
                    .and_then(|(mut file, _)| hash(&mut file, size, &mut scratch, progress));
                match digest {
                    Ok(value) if tree.verify(id).is_ok() => full.entry(value).or_default().push(id),
                    _ => result.skipped += 1,
                }
            }
            for group in full.into_values().filter(|g| g.len() > 1) {
                result.redundant = result
                    .redundant
                    .saturating_add(size.saturating_mul((group.len() - 1) as u64));
                result.groups.push(group);
            }
        }
    }
    progress.check()?;
    result.groups.sort_unstable_by_key(|g| {
        std::cmp::Reverse(tree.node(g[0]).size.saturating_mul((g.len() - 1) as u64))
    });
    for (i, items) in result.groups.iter().enumerate() {
        for &id in items {
            result.lookup.insert(id, i);
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn protection_matches_whole_components_without_changing_unicode_names() {
        assert!(restricted(Path::new(r"C:\PrOgRaM FiLeS (x86)\Test\file")));
        assert!(restricted(Path::new(r"F:\other\BOOT")));
        assert!(!restricted(Path::new("F:\\WindowsApps\\\u{e9}tude")));
    }
    #[test]
    fn branches_size_order_duplicates_and_changed_files() {
        let path = std::env::temp_dir().join(format!(
            "clear-check-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&path).unwrap();
        let data = vec![0x5a; 100_000];
        for name in ["One", "Two"] {
            fs::create_dir(path.join(name)).unwrap();
            fs::write(path.join(name).join("a"), &data).unwrap();
        }
        let mut other = data.clone();
        other[99_999] = 1;
        fs::write(path.join("Two").join("b"), other).unwrap();
        fs::hard_link(path.join("One").join("a"), path.join("linked")).unwrap();
        let progress = Progress {
            cancel: &AtomicBool::new(false),
            update: &|_| {},
        };
        let tree = Tree::scan(path.clone(), &progress).unwrap();
        assert_eq!((tree.node(0).size, tree.node(0).files), (400_000, 4));
        for &id in tree.contents(0) {
            let n = tree.node(id);
            if n.folder {
                assert_eq!(tree.contents(id).len() as u32, n.files);
                assert!(
                    tree.contents(id)
                        .iter()
                        .all(|&child| tree.node(child).parent == id)
                );
            }
        }
        let groups = duplicates(&tree, 1, &progress).unwrap();
        assert_eq!((groups.groups.len(), groups.redundant), (1, 100_000));
        let id = groups.groups[0][0];
        fs::write(tree.path(id), b"changed").unwrap();
        assert!(tree.verify(id).is_err());
        progress.cancel.store(true, Ordering::Relaxed);
        assert!(duplicates(&tree, 1, &progress).is_err());
        fs::remove_file(path.join("linked")).unwrap();
        fs::remove_file(path.join("Two").join("b")).unwrap();
        for name in ["One", "Two"] {
            fs::remove_file(path.join(name).join("a")).unwrap();
            fs::remove_dir(path.join(name)).unwrap();
        }
        fs::remove_dir(path).unwrap();
    }
}
