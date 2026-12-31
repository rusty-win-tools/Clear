use anyhow::{Result, bail, ensure};
use rusty_clear_engine::{bytes, scan, storage};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    path::{Component, Path, PathBuf, Prefix},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
};
use windows_sys::Win32::{
    Storage::FileSystem::GetDriveTypeW,
    System::WindowsProgramming::{DRIVE_FIXED, DRIVE_REMOVABLE},
};

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    Volumes,
    ValidateInput {
        paths: Vec<PathBuf>,
    },
    Scan {
        path: PathBuf,
    },
    Compare {
        mib: u64,
    },
    Poll,
    Cancel,
    Browse {
        area: Area,
        folder: u32,
        query: String,
        page: usize,
        ascending: bool,
    },
    Toggle {
        id: u32,
        revision: u64,
    },
    Reveal {
        id: u32,
        revision: u64,
    },
    Clear,
    Check,
    Recycle {
        ticket: u64,
        owner: isize,
        confirmed: bool,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Area {
    Map,
    Largest,
    Copies,
    Review,
}

enum Outcome {
    Scanned(scan::Tree, bool),
    Compared(scan::Matches, u64),
}

struct Job {
    stop: Arc<AtomicBool>,
    progress: Arc<Mutex<String>>,
    handle: JoinHandle<Result<Outcome>>,
}

#[derive(Default)]
pub struct Engine {
    current: Option<Arc<scan::Tree>>,
    fixed: bool,
    copies: Option<(scan::Matches, u64)>,
    selected: BTreeSet<u32>,
    job: Option<Job>,
    revision: u64,
    checked: Option<u64>,
}

fn local_disk(path: &Path) -> Result<bool> {
    let Some(raw) = path.to_str() else {
        bail!("Use a Unicode path.")
    };
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        bail!("Choose a local folder.");
    };
    let Prefix::Disk(letter) = prefix.kind() else {
        bail!("Network and device paths are not scanned.");
    };
    ensure!(
        path.is_absolute()
            && raw.as_bytes().get(2) == Some(&b'\\')
            && !raw[3..].contains([':', '/', '*', '?', '|', '<', '>', '"'])
            && !raw.chars().any(char::is_control)
            && !raw[3..].split('\\').any(|part| part.ends_with([' ', '.'])),
        "Choose an absolute local folder."
    );
    let root = [letter as u16, 58, 92, 0];
    match unsafe { GetDriveTypeW(root.as_ptr()) } {
        DRIVE_FIXED => Ok(true),
        DRIVE_REMOVABLE => Ok(false),
        _ => bail!("Choose a fixed or removable local drive."),
    }
}

impl Engine {
    fn start(
        &mut self,
        work: impl FnOnce(&scan::Progress<'_>) -> Result<Outcome> + Send + 'static,
    ) -> Result<Value> {
        let stop = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(Mutex::new("Preparing…".to_owned()));
        let (cancel, status) = (stop.clone(), progress.clone());
        let handle = thread::Builder::new().spawn(move || {
            work(&scan::Progress {
                cancel: &cancel,
                update: &|message| *status.lock().unwrap() = message,
            })
        })?;
        self.job = Some(Job {
            stop,
            progress,
            handle,
        });
        Ok(json!({}))
    }

    fn poll(&mut self) -> Result<Value> {
        let Some(job) = self.job.as_ref() else {
            bail!("No scan is in progress.")
        };
        if !job.handle.is_finished() {
            return Ok(json!({"busy":true, "message":*job.progress.lock().unwrap()}));
        }
        let job = self.job.take().unwrap();
        let outcome = job
            .handle
            .join()
            .map_err(|_| anyhow::anyhow!("The scan stopped unexpectedly."))?;
        if job.stop.load(Ordering::Relaxed) {
            return Ok(json!({"busy":false, "cancelled":true}));
        }
        let mut retained = 0;
        self.checked = None;
        self.revision += 1;
        match outcome? {
            Outcome::Scanned(tree, fixed) => {
                self.current = Some(Arc::new(tree));
                self.fixed = fixed;
                self.copies = None;
            }
            Outcome::Compared(matches, mib) => {
                for group in &matches.groups {
                    if group.iter().all(|id| self.selected.contains(id)) {
                        self.selected.remove(&group[0]);
                        retained += 1;
                    }
                }
                self.copies = Some((matches, mib));
            }
        }
        Ok(
            json!({"busy":false, "cancelled":false, "retained":retained, "selected":self.selected.len()}),
        )
    }

    fn changed(&self, tree: &scan::Tree) -> Result<Vec<u32>> {
        ensure!(
            self.fixed && local_disk(&tree.root)?,
            "This is no longer a fixed drive."
        );
        ensure!(
            (1..=500).contains(&self.selected.len()),
            "Review between 1 and 500 files."
        );
        let mut changed = Vec::new();
        for &id in &self.selected {
            let retained = self.copies.as_ref().is_none_or(|(matches, _)| {
                matches.lookup.get(&id).is_none_or(|&group| {
                    matches.groups[group]
                        .iter()
                        .any(|other| !self.selected.contains(other) && tree.verify(*other).is_ok())
                })
            });
            if !retained || tree.verify(id).is_err() || tree.path(id).to_str().is_none() {
                changed.push(id);
            }
        }
        Ok(changed)
    }

    fn recycle(
        &mut self,
        ticket: u64,
        confirmed: bool,
        owner: isize,
        send: impl FnOnce(isize, &scan::Tree, &[u32]) -> Result<String, String>,
    ) -> Result<Value> {
        ensure!(
            self.checked.take() == Some(ticket) && confirmed && owner != 0,
            "Recheck the complete list and confirm the move."
        );
        let tree = self
            .current
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("Scan a folder first."))?;
        ensure!(
            self.changed(tree)?.is_empty(),
            "A file or its retained copy changed. Recheck before proceeding."
        );
        let ids: Vec<_> = self.selected.iter().copied().collect();
        let result = send(owner, tree, &ids);
        // A shell cancellation can still move a subset. Never reuse stale indices.
        let data =
            json!({"root":tree.root, "ok":result.is_ok(),"message":result.unwrap_or_else(|e|e)});
        self.selected.clear();
        self.copies = None;
        self.current = None;
        self.revision += 1;
        Ok(data)
    }

    pub fn handle(&mut self, request: &Value) -> Result<Value> {
        use Request::*;
        let command = serde_json::from_value::<Request>(request.clone())?;
        match command {
            Poll => return self.poll(),
            Cancel => {
                if let Some(job) = &self.job {
                    job.stop.store(true, Ordering::Relaxed);
                }
                return Ok(json!({}));
            }
            Browse {
                area,
                folder,
                query,
                page,
                ascending,
            } => return self.browse(area, folder, &query, page, ascending),
            _ => ensure!(
                self.job.is_none(),
                "Wait for the current scan or cancel it first."
            ),
        }
        if let Volumes = command {
            return Ok(json!(
                storage::volumes()
                    .into_iter()
                    .map(|v| json!({
                        "path":v.path,"total":bytes(v.total),"free":bytes(v.free),"fixed":v.fixed,
                        "percent":100. * (v.total.saturating_sub(v.free) as f64) / v.total as f64
                    }))
                    .collect::<Vec<_>>()
            ));
        }
        if let ValidateInput { paths } = command {
            let [path]: [PathBuf; 1] = paths
                .try_into()
                .map_err(|_| anyhow::anyhow!("Choose one folder."))?;
            ensure!(
                path.as_os_str().len() <= 4096,
                "The selected path is too long."
            );
            local_disk(&path)?;
            scan::validate_root(&path)?;
            return Ok(json!({"path":path}));
        }
        if let Scan { path } = command {
            ensure!(
                self.selected.is_empty(),
                "Clear your review list before starting another scan."
            );
            return self.start(move |p| {
                let fixed = local_disk(&path)?;
                scan::validate_root(&path)?;
                Ok(Outcome::Scanned(scan::Tree::scan(path, p)?, fixed))
            });
        }
        let tree = self
            .current
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("Scan a folder first."))?;
        match command {
            Compare { mib } => {
                ensure!(matches!(mib, 1 | 10 | 100), "Choose 1, 10 or 100 MiB.");
                let tree = tree.clone();
                self.start(move |p| {
                    local_disk(&tree.root)?;
                    Ok(Outcome::Compared(
                        scan::duplicates(&tree, mib << 20, p)?,
                        mib,
                    ))
                })
            }
            Reveal { id, revision } => {
                ensure!(
                    revision == self.revision && id > 0 && (id as usize) < tree.nodes.len(),
                    "Refresh the file list."
                );
                let path = tree.path(id);
                local_disk(&path)?;
                scan::check_path(&path)?;
                Ok(json!({"path":path}))
            }
            Toggle { id, revision } => {
                ensure!(
                    revision == self.revision,
                    "The list changed. Refresh before marking."
                );
                self.checked = None;
                if !self.selected.remove(&id) {
                    ensure!(
                        self.fixed
                            && tree
                                .nodes
                                .get(id as usize)
                                .is_some_and(|n| !n.protected && !n.folder),
                        "Only unprotected files on fixed disks can be added."
                    );
                    ensure!(
                        self.selected.len() < 500,
                        "Review at most 500 files at a time."
                    );
                    if let Some((copies, _)) = &self.copies
                        && let Some(&group) = copies.lookup.get(&id)
                    {
                        ensure!(
                            copies.groups[group]
                                .iter()
                                .any(|&other| other != id && !self.selected.contains(&other)),
                            "Keep at least one file in each copy set."
                        );
                    }
                    self.selected.insert(id);
                }
                Ok(json!({}))
            }
            Clear => {
                self.selected.clear();
                self.checked = None;
                Ok(json!({}))
            }
            Check => {
                self.checked = None;
                let changed = self.changed(tree)?;
                self.revision += 1;
                self.checked = changed.is_empty().then_some(self.revision);
                let paths: Vec<_> = self
                    .selected
                    .iter()
                    .map(|&id| tree.path(id).display().to_string())
                    .collect();
                Ok(json!({"changed":changed,"ticket":self.checked,"paths":paths}))
            }
            Recycle {
                ticket,
                owner,
                confirmed,
            } => self.recycle(ticket, confirmed, owner, storage::recycle),
            _ => unreachable!(),
        }
    }

    fn browse(
        &self,
        area: Area,
        folder: u32,
        query: &str,
        page: usize,
        ascending: bool,
    ) -> Result<Value> {
        const PAGE: usize = 40;
        let Some(tree) = &self.current else {
            return Ok(json!({"loaded":false}));
        };
        ensure!(
            tree.nodes.get(folder as usize).is_some_and(|n| n.folder),
            "Unknown folder."
        );
        let copies = self.copies.as_ref().map(|(matches, _)| matches);
        let ids: Box<dyn Iterator<Item = u32> + '_> = match area {
            Area::Map => Box::new(tree.contents(folder).iter().copied()),
            Area::Largest => Box::new(tree.largest.iter().copied()),
            Area::Copies => Box::new(
                copies
                    .into_iter()
                    .flat_map(|m| m.groups.iter().flatten().copied()),
            ),
            Area::Review => Box::new(self.selected.iter().copied()),
        };
        let query = query.trim().to_lowercase();
        let mut ids: Vec<_> = ids
            .filter(|&id| {
                query.is_empty()
                    || tree
                        .node(id)
                        .name
                        .to_string_lossy()
                        .to_lowercase()
                        .contains(&query)
            })
            .collect();
        if ascending && matches!(area, Area::Map | Area::Largest) {
            ids.reverse();
        }
        let page = page.min(ids.len().saturating_sub(1) / PAGE);
        let rows: Vec<_> = ids.iter().skip(page * PAGE).take(PAGE).map(|&id| {
            let n = tree.node(id);
            json!({
                "id":id, "name":n.name.to_string_lossy(), "path":tree.path(id).to_string_lossy(),
                "parent":n.parent, "folder":n.folder, "size":bytes(n.size), "bytes":n.size, "files":n.files,
                "eligible":self.fixed && !n.protected && !n.folder, "selected":self.selected.contains(&id),
                "group":copies.and_then(|m| m.lookup.get(&id).map(|i| i + 1))
            })
        }).collect();
        let planned = self
            .selected
            .iter()
            .fold(0_u64, |sum, &id| sum.saturating_add(tree.node(id).size));
        let node = tree.node(folder);
        Ok(json!({
            "loaded":true, "root":tree.root, "revision":self.revision,"ticket":self.checked,
            "path":tree.path(folder).to_string_lossy(), "parent":node.parent,
            "size":bytes(node.size), "bytes":node.size, "files":node.files, "elapsed":tree.elapsed,
            "limited":tree.limited, "skipped":tree.skipped, "selected":self.selected.len(),
            "planned":bytes(planned), "count":ids.len(), "page":page, "more":(page+1)*PAGE < ids.len(),
            "rows":rows, "copies":self.copies.as_ref().map(|(m, mib)| json!({
                "sets":m.groups.len(), "size":bytes(m.redundant), "skipped":m.skipped, "mib":mib
            }))
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_remote_and_relative_roots_before_enumeration() {
        for root in [
            r"\\example.invalid\share",
            r"C:relative",
            r"C:\folder\..\elsewhere",
            r"C:\folder\path:stream",
            r"C:\folder.\name",
        ] {
            assert!(local_disk(Path::new(root)).is_err());
        }
    }

    #[test]
    fn reviewing_input_requires_one_real_folder_and_does_not_start_a_scan() {
        let root = std::env::current_dir()
            .unwrap()
            .join(format!("clear-input-fixture-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let file = root.join("item.txt");
        std::fs::write(&file, b"fixture").unwrap();
        let mut engine = Engine::default();
        for paths in [json!([]), json!([file]), json!([root, root])] {
            assert!(
                engine
                    .handle(&json!({"op":"validate_input","paths":paths}))
                    .is_err()
            );
        }
        assert_eq!(
            engine
                .handle(&json!({"op":"validate_input","paths":[root]}))
                .unwrap()["path"],
            json!(root)
        );
        assert!(engine.current.is_none() && engine.job.is_none());
        std::fs::remove_file(file).unwrap();
        std::fs::remove_dir(root).unwrap();
    }

    #[test]
    fn review_preserves_a_copy_and_rechecks_the_original_file() {
        let root = std::env::current_dir()
            .unwrap()
            .join(format!("clear-fixture-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        for name in ["a.txt", "b.txt"] {
            std::fs::write(root.join(name), b"same").unwrap();
        }
        let p = scan::Progress {
            cancel: &AtomicBool::new(false),
            update: &|_| {},
        };
        let tree = scan::Tree::scan(root.clone(), &p).unwrap();
        let copies = scan::duplicates(&tree, 1, &p).unwrap();
        let mut engine = Engine {
            current: Some(Arc::new(tree)),
            fixed: true,
            copies: Some((copies, 1)),
            ..Engine::default()
        };
        let result = engine.browse(Area::Copies, 0, "A.TXT", 0, false).unwrap();
        assert_eq!(result["count"], 1);
        let id = result["rows"][0]["id"].as_u64().unwrap();
        engine
            .handle(&json!({"op":"toggle", "id":id,"revision":0}))
            .unwrap();
        assert!(
            engine
                .handle(&json!({"op":"toggle", "id":3-id,"revision":0}))
                .is_err()
        );
        assert!(
            engine
                .handle(&json!({"op":"toggle", "id":u32::MAX,"revision":0}))
                .is_err()
        );
        let ticket = engine.handle(&json!({"op":"check"})).unwrap()["ticket"]
            .as_u64()
            .unwrap();
        std::fs::write(root.join("b.txt"), b"changed").unwrap();
        assert!(
            engine
                .recycle(ticket, true, 1, |_, _, _| panic!("no retained copy"))
                .is_err()
        );
        assert!(
            engine
                .recycle(ticket, true, 1, |_, _, _| panic!("replayed review"))
                .is_err()
        );
        std::fs::write(root.join("a.txt"), b"changed").unwrap();
        assert_eq!(
            engine.handle(&json!({"op":"check"})).unwrap()["changed"],
            json!([id])
        );
        for name in ["a.txt", "b.txt"] {
            std::fs::remove_file(root.join(name)).unwrap();
        }
        std::fs::remove_dir(root).unwrap();
    }

    #[test]
    fn cancelling_shell_invalidates_the_whole_checked_selection() {
        let root = std::env::current_dir()
            .unwrap()
            .join(format!("clear-recycle-fixture-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("example.txt"), b"fixture").unwrap();
        let tree = scan::Tree::scan(
            root.clone(),
            &scan::Progress {
                cancel: &AtomicBool::new(false),
                update: &|_| {},
            },
        )
        .unwrap();
        let mut engine = Engine {
            current: Some(Arc::new(tree)),
            fixed: true,
            selected: BTreeSet::from([1]),
            ..Engine::default()
        };
        let ticket = engine.handle(&json!({"op":"check"})).unwrap()["ticket"]
            .as_u64()
            .unwrap();
        assert!(
            engine
                .recycle(ticket, false, 1, |_, _, _| panic!("unconfirmed"))
                .is_err()
        );
        let ticket = engine.handle(&json!({"op":"check"})).unwrap()["ticket"]
            .as_u64()
            .unwrap();
        let result = engine
            .recycle(ticket, true, 1, |_, _, ids| {
                assert_eq!(ids, &[1]);
                Err("Cancelled".into())
            })
            .unwrap();
        assert_eq!(result["ok"], false);
        assert!(engine.current.is_none() && engine.selected.is_empty());
        assert_eq!(std::fs::read(root.join("example.txt")).unwrap(), b"fixture");
        std::fs::remove_file(root.join("example.txt")).unwrap();
        std::fs::remove_dir(root).unwrap();
    }
}
