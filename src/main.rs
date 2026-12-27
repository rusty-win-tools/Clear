#![windows_subsystem = "windows"]
mod map;
mod scan;
mod storage;
use pulse_ui::{self as p, eframe, egui::*, native};
use scan::{Matches, Progress, Tree};
use std::{
    collections::BTreeSet,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

const PAGES: [(&str, &str); 5] = [
    ("\u{eda2}", "Drives"),
    ("\u{e80a}", "Space map"),
    ("\u{e8a5}", "Large files"),
    ("\u{e8c8}", "Duplicates"),
    ("\u{e74d}", "Review"),
];

enum ResultView {
    Drives(Vec<storage::Volume>),
    Scanned(Arc<Tree>, bool),
    Dupes(Matches),
    Recycled(String),
    Error(String),
}
struct Job {
    cancel: Arc<AtomicBool>,
    status: Arc<p::Latest<String>>,
    result: Arc<p::Latest<ResultView>>,
    text: String,
    destructive: bool,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}
enum Action {
    Enter(u32),
    Toggle(u32),
    Reveal(u32),
}
enum Rows {
    Folder(u32),
    Largest,
    List(Vec<u32>),
}
impl Rows {
    fn ids<'a>(&'a self, tree: &'a Tree) -> &'a [u32] {
        match self {
            Self::Folder(id) => tree.contents(*id),
            Self::Largest => &tree.largest,
            Self::List(ids) => ids,
        }
    }
}
struct Clear {
    shell: p::Shell,
    hwnd: isize,
    page: usize,
    volumes: Vec<storage::Volume>,
    job: Option<Job>,
    tree: Option<Arc<Tree>>,
    fixed: bool,
    folder: u32,
    selected: BTreeSet<u32>,
    confirm: bool,
    dupes: Option<Matches>,
    minimum: u64,
    search: String,
    filter: Option<(usize, u32, String)>,
    rows: Rows,
    pending: Option<Instant>,
    filtered: Option<Arc<p::Latest<Vec<u32>>>>,
    generation: u64,
    sort_asc: bool,
}

impl Clear {
    fn new(cc: &eframe::CreationContext<'_>, shell: p::Shell) -> Self {
        let mut app = Self {
            shell,
            hwnd: native::window(cc),
            page: 0,
            volumes: Vec::new(),
            job: None,
            tree: None,
            fixed: false,
            folder: 0,
            selected: BTreeSet::new(),
            confirm: false,
            dupes: None,
            minimum: 1,
            search: String::new(),
            filter: None,
            rows: Rows::List(Vec::new()),
            pending: None,
            filtered: None,
            generation: 0,
            sort_asc: false,
        };
        if let Some(path) = std::env::args_os().nth(1) {
            app.scan(&cc.egui_ctx, path.into());
        } else {
            app.volumes(&cc.egui_ctx);
        }
        app
    }
    fn run(
        &mut self,
        ctx: &Context,
        text: &str,
        destructive: bool,
        task: impl FnOnce(&Progress<'_>) -> Result<ResultView, String> + Send + 'static,
    ) {
        if self.job.is_some() {
            return;
        }
        self.filtered = None;
        self.filter = None;
        self.pending = None;
        let cancel = Arc::new(AtomicBool::new(false));
        let status = p::Latest::new(ctx);
        let result = p::Latest::new(ctx);
        self.job = Some(Job {
            cancel: cancel.clone(),
            status: status.clone(),
            result: result.clone(),
            text: text.to_owned(),
            destructive,
        });
        std::thread::spawn(move || {
            let p = Progress {
                cancel: &cancel,
                update: &|s| status.post(s),
            };
            result.post(task(&p).unwrap_or_else(ResultView::Error));
        });
    }
    fn volumes(&mut self, ctx: &Context) {
        self.run(ctx, "Reading drives", false, |_| {
            Ok(ResultView::Drives(storage::volumes()))
        });
    }
    fn scan(&mut self, ctx: &Context, root: PathBuf) {
        if self.job.is_some() {
            return;
        }
        if !self.selected.is_empty() {
            self.shell
                .notice("Clear the review list before starting another scan.");
            return;
        }
        let root = if root.is_relative() {
            std::env::current_dir().unwrap_or_default().join(root)
        } else {
            root
        };
        self.run(ctx, "Scanning folder", false, move |p| {
            let fixed = storage::fixed(&root);
            Tree::scan(root, p)
                .map(|tree| ResultView::Scanned(Arc::new(tree), fixed))
                .map_err(|e| e.to_string())
        });
    }
    fn events(&mut self, ctx: &Context) {
        if let Some(job) = &mut self.job {
            if let Some(text) = job.status.take() {
                job.text = text;
            }
            if let Some(result) = job.result.take() {
                let refresh = job.destructive;
                self.job = None;
                match result {
                    ResultView::Drives(volumes) => self.volumes = volumes,
                    ResultView::Scanned(tree, fixed) => {
                        self.tree = Some(tree);
                        self.fixed = fixed;
                        self.dupes = None;
                        self.folder = 0;
                        self.page = 1;
                        self.search.clear();
                        self.selected.clear();
                        self.filter = None;
                    }
                    ResultView::Dupes(data) => {
                        self.dupes = Some(data);
                        self.filter = None;
                    }
                    ResultView::Recycled(text) | ResultView::Error(text) => self.shell.notice(text),
                }
                if refresh && let Some(tree) = self.tree.take() {
                    self.selected.clear();
                    self.dupes = None;
                    self.filter = None;
                    self.scan(ctx, tree.root.clone());
                }
            }
        }
        if let Some(rows) = self.filtered.as_ref().and_then(|slot| slot.take()) {
            self.rows = Rows::List(rows);
            self.filtered = None;
        }
        if self.job.is_none()
            && !self.confirm
            && let Some(path) = p::dropped(ctx).into_iter().next()
        {
            self.scan(ctx, path);
        }
    }
    fn drive_list(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        let mut scan = None;
        ui.label(p::small(
            t,
            "Choose a drive or drop a folder here. Scans are read-only and stay on this PC.",
        ));
        let columns = ((ui.available_width() / 310.).floor() as usize).max(1);
        ScrollArea::vertical().show(ui, |ui| {
            for volumes in self.volumes.chunks(columns) {
                ui.columns(volumes.len(), |cols| {
                    for (volume, col) in volumes.iter().zip(cols) {
                        p::panel(col, t, |ui| {
                            let used = volume.total.saturating_sub(volume.free);
                            let fraction = used as f32 / volume.total as f32;
                            ui.horizontal(|ui| {
                                ui.label(p::section(volume.path.display().to_string()));
                                p::badge(
                                    ui,
                                    t,
                                    if volume.fixed {
                                        "Local disk"
                                    } else {
                                        "Removable"
                                    },
                                );
                            });
                            ui.label(format!(
                                "{} free of {}",
                                p::bytes(volume.free),
                                p::bytes(volume.total)
                            ));
                            p::meter(
                                ui,
                                t,
                                fraction,
                                if fraction > 0.9 { t.warning } else { t.accent },
                            );
                            ui.horizontal(|ui| {
                                if p::primary(ui, t, "Scan drive").clicked() {
                                    scan = Some(volume.path.clone());
                                }
                                ui.label(p::small(t, format!("{:.1}% used", fraction * 100.)));
                            });
                        });
                    }
                });
            }
            if self.volumes.is_empty() && self.job.is_none() {
                p::empty(
                    ui,
                    t,
                    "\u{eda2}",
                    "No local drives found",
                    "Use Scan folder to choose a location.",
                );
            }
        });
        if let Some(path) = scan {
            self.scan(ui.ctx(), path);
        }
    }
    fn filter(&mut self, ctx: &Context, tree: &Arc<Tree>) {
        if self
            .filter
            .as_ref()
            .is_none_or(|(p, f, s)| *p != self.page || *f != self.folder || s != &self.search)
        {
            self.generation += 1;
            self.filter = Some((self.page, self.folder, self.search.clone()));
            self.rows = Rows::List(Vec::new());
            self.filtered = None;
            self.pending = Some(
                Instant::now()
                    + Duration::from_millis(if self.search.is_empty() { 0 } else { 140 }),
            );
        }
        let Some(at) = self.pending else { return };
        if at > Instant::now() {
            ctx.request_repaint_after(at.saturating_duration_since(Instant::now()));
            return;
        }
        self.pending = None;
        let rows = match self.page {
            1 => Rows::Folder(self.folder),
            2 => Rows::Largest,
            3 => Rows::List(
                self.dupes
                    .as_ref()
                    .map(|d| d.groups.iter().flatten().copied().collect())
                    .unwrap_or_default(),
            ),
            _ => Rows::List(self.selected.iter().copied().collect()),
        };
        if self.search.trim().is_empty() {
            self.rows = rows;
            return;
        }
        let mut matcher = p::TextFilter::new(self.search.trim());
        let slot = p::Latest::new(ctx);
        let sender = Arc::downgrade(&slot);
        self.filtered = Some(slot);
        let tree = tree.clone();
        std::thread::spawn(move || {
            let mut found = Vec::new();
            for &id in rows.ids(&tree) {
                if sender.strong_count() == 0 {
                    return;
                }
                if matcher.matches(&tree.node(id).name.to_string_lossy()) {
                    found.push(id);
                }
            }
            if let Some(sender) = sender.upgrade() {
                sender.post(found);
            }
        });
    }
}

impl Clear {
    fn apply(&mut self, tree: &Tree, action: Action) {
        match action {
            Action::Enter(id) => {
                self.page = 1;
                self.folder = id;
                self.search.clear();
            }
            Action::Reveal(id) => {
                if let Err(e) = native::reveal(&tree.path(id)) {
                    self.shell.notice(e.to_string());
                }
            }
            Action::Toggle(id) => {
                if self.selected.remove(&id) {
                    if self.page == 4 {
                        self.filter = None;
                    }
                } else if !self.fixed || tree.node(id).protected || tree.node(id).folder {
                    self.shell.notice("This entry is read-only. Review is limited to individual files on local fixed disks.");
                } else if self.selected.len() >= 500 {
                    self.shell.notice("Review up to 500 files in one batch.");
                } else if self.dupes.as_ref().is_some_and(|matches| {
                    matches.lookup.get(&id).is_some_and(|&group| {
                        matches.groups[group]
                            .iter()
                            .all(|&i| i == id || self.selected.contains(&i))
                    })
                }) {
                    self.shell
                        .notice("Keep at least one file from each duplicate group.");
                } else {
                    self.selected.insert(id);
                }
            }
        }
    }
    fn table(&mut self, ui: &mut Ui, tree: &Arc<Tree>) {
        let t = self.shell.t;
        let mut action = None;
        let total = if self.page == 1 {
            tree.node(self.folder).size
        } else {
            tree.node(0).size
        };
        fn columns<'a>(
            name: &'a str,
            kind: &'a str,
            size: &'a str,
            state: &'a str,
        ) -> [(&'a str, f32, Align); 4] {
            [
                (name, 0.46, Align::Min),
                (kind, 0.20, Align::Min),
                (size, 0.16, Align::Max),
                (state, 0.18, Align::Max),
            ]
        }
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = p::UNIT;
            p::row(
                ui,
                t,
                &columns(
                    if self.page == 1 { "Name" } else { "File path" },
                    if self.page == 3 { "Group" } else { "Contents" },
                    "Size",
                    "Review",
                ),
                true,
                false,
            );
            if self.pending.is_some() || self.filtered.is_some() {
                ui.label(p::small(t, "Filtering..."));
                return;
            }
            let rows = self.rows.ids(tree);
            if rows.is_empty() {
                ui.label(p::small(t, "No matching entries."));
                return;
            }
            ScrollArea::vertical()
                .id_salt(("rows", self.page, self.folder, self.generation))
                .auto_shrink([false; 2])
                .show_rows(ui, p::ROW, rows.len(), |ui, range| {
                    for i in range {
                        let id = rows[if self.sort_asc && self.page < 3 {
                            rows.len() - 1 - i
                        } else {
                            i
                        }];
                        let n = tree.node(id);
                        let selected = self.selected.contains(&id);
                        let name = if self.page == 1 {
                            n.name.to_string_lossy().to_string()
                        } else {
                            tree.path(id).display().to_string()
                        };
                        let kind = if self.page == 3 {
                            self.dupes
                                .as_ref()
                                .and_then(|d| d.lookup.get(&id))
                                .map_or_else(String::new, |idx| format!("Copy set {}", idx + 1))
                        } else if n.folder {
                            format!("{} files", n.files)
                        } else if total == 0 {
                            "File".into()
                        } else {
                            format!("{:.2}%", n.size as f64 / total as f64 * 100.)
                        };
                        let status = if n.folder {
                            "Open"
                        } else if selected {
                            "Remove"
                        } else if !self.fixed || n.protected {
                            "Read only"
                        } else {
                            "+ Add"
                        };
                        let r = p::row(
                            ui,
                            t,
                            &columns(&name, &kind, &p::bytes(n.size), status),
                            false,
                            selected,
                        );
                        let toggle = || {
                            if n.folder {
                                Action::Enter(id)
                            } else {
                                Action::Toggle(id)
                            }
                        };
                        if r.clicked() {
                            action = Some(toggle());
                        }
                        r.context_menu(|ui| {
                            ui.set_max_width(390.);
                            ui.add(Label::new(tree.path(id).display().to_string()).wrap());
                            if ui
                                .add_enabled(
                                    n.folder || self.fixed && !n.protected,
                                    Button::new(status),
                                )
                                .clicked()
                            {
                                action = Some(toggle());
                                ui.close();
                            }
                            if ui.button("Show in Explorer").clicked() {
                                action = Some(Action::Reveal(id));
                                ui.close();
                            }
                            if !n.folder && ui.button("View containing folder").clicked() {
                                action = Some(Action::Enter(n.parent));
                                ui.close();
                            }
                        });
                        r.on_hover_ui(|ui| {
                            ui.label(tree.path(id).display().to_string());
                        });
                    }
                });
        });
        if let Some(a) = action {
            self.apply(tree, a);
        }
    }
    fn results(&mut self, ui: &mut Ui, tree: Arc<Tree>) {
        let t = self.shell.t;
        let n = tree.node(0);
        ui.horizontal(|ui| {
            p::badge(ui, t, &p::bytes(n.size));
            ui.label(p::small(
                t,
                format!(
                    "{} files   /   {} skipped   /   {:.1} s",
                    n.files, tree.skipped, tree.elapsed
                ),
            ));
            ui.add(Label::new(p::small(t, tree.root.display().to_string())).truncate())
                .on_hover_text(tree.root.display().to_string());
        });
        if tree.limited {
            ui.colored_label(t.warning,"Partial scan: the memory limit was reached. Scan a smaller folder for complete results.");
        }
        match self.page {
            1 => {
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(self.folder != 0, Button::new("Up"))
                        .clicked()
                    {
                        self.apply(&tree, Action::Enter(tree.node(self.folder).parent));
                    }
                    if ui.button("Root").clicked() {
                        self.apply(&tree, Action::Enter(0));
                    }
                    let path = tree.path(self.folder).display().to_string();
                    ui.add(Label::new(&path).truncate()).on_hover_text(path);
                });
                if let Some(id) = map::show(ui, t, &tree, self.folder) {
                    self.apply(
                        &tree,
                        if tree.node(id).folder {
                            Action::Enter(id)
                        } else {
                            Action::Toggle(id)
                        },
                    );
                }
            }
            2 => {
                ui.label(p::small(t,"Logical sizes across all scanned folders. Click a file to add it for review, or right-click to locate it."));
            }
            3 => {
                ui.horizontal(|ui| {
                    ui.label("At least");
                    for mb in [1, 10, 100] {
                        if ui
                            .selectable_value(&mut self.minimum, mb, format!("{mb} MiB"))
                            .changed()
                        {
                            self.dupes = None;
                            self.filter = None;
                        }
                    }
                    if p::primary(ui, t, "Find duplicates").clicked() {
                        let tree = tree.clone();
                        let min = self.minimum << 20;
                        self.run(ui.ctx(), "Matching file sizes", false, move |p| {
                            scan::duplicates(&tree, min, p)
                                .map(ResultView::Dupes)
                                .map_err(|e| e.to_string())
                        });
                    }
                });
                let Some(data) = &self.dupes else {
                    p::empty(
                        ui,
                        t,
                        "\u{e8c8}",
                        "Find matching content",
                        "Compare local, unprotected files by size and full content hash. No files are preselected.",
                    );
                    return;
                };
                ui.label(p::small(
                    t,
                    format!(
                        "{} sets   /   {} redundant   /   {} skipped or linked",
                        data.groups.len(),
                        p::bytes(data.redundant),
                        data.skipped
                    ),
                ));
            }
            _ => {
                if self.selected.is_empty() {
                    p::empty(
                        ui,
                        t,
                        "\u{e74d}",
                        "No files selected",
                        "Add files from Space map, Large files or Duplicates. No folders are removed.",
                    );
                    return;
                }
                let amount = self.selected.iter().map(|&i| tree.node(i).size).sum();
                ui.horizontal(|ui| {
                    if p::primary(ui, t, "Move to Recycle Bin...").clicked() {
                        self.confirm = true;
                    }
                    if ui.button("Clear list").clicked() {
                        self.selected.clear();
                        self.filter = None;
                    }
                    ui.label(p::small(
                        t,
                        format!(
                            "{} selected   /   {}",
                            self.selected.len(),
                            p::bytes(amount)
                        ),
                    ));
                });
                ui.label("The action includes all selected files, even those hidden by the filter. Space is freed when you empty the Recycle Bin.");
            }
        }
        let hint = if self.page == 1 {
            "Filter this folder   Ctrl+F"
        } else {
            "Filter by file name   Ctrl+F"
        };
        if self.page <= 2 {
            ui.horizontal(|ui| {
                p::search(ui, &mut self.search, hint, ui.available_width() - 170.);
                if ui
                    .button(if self.sort_asc {
                        "Smallest first"
                    } else {
                        "Largest first"
                    })
                    .clicked()
                {
                    self.sort_asc = !self.sort_asc;
                    self.generation += 1;
                }
            });
        } else {
            p::search(ui, &mut self.search, hint, ui.available_width() - 20.);
        }
        self.filter(ui.ctx(), &tree);
        self.table(ui, &tree);
    }
}
impl eframe::App for Clear {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.events(ctx);
        let previous = self.page;
        self.shell
            .nav(ctx, &mut self.page, &PAGES, "Ctrl+F    Filter files");
        if previous != self.page {
            self.search.clear();
            self.filter = None;
            self.filtered = None;
            self.pending = None;
        }
        let t = self.shell.t;
        p::body(t).show(ctx,|ui|{
            p::header(ui,PAGES[self.page].1,|ui|{
                if let Some(job)=&self.job {
                    if !job.destructive && ui.button("Cancel").clicked(){job.cancel.store(true,Ordering::Relaxed);}
                }else{
                    if p::primary(ui,t,"Scan folder").clicked() && let Some(path)=rfd::FileDialog::new().pick_folder(){self.scan(ctx,path);}
                    if self.page==0{
                        if ui.button("Refresh").clicked(){self.volumes(ctx);}
                    }else if let Some(tree)=&self.tree && ui.button("Rescan").clicked(){self.scan(ctx,tree.root.clone());}
                    if !self.selected.is_empty() && ui.button(format!("Review ({})",self.selected.len())).clicked(){self.page=4;self.search.clear();}
                }
            });
            if let Some(job)=&self.job{
                p::panel(ui,t,|ui|{
                    ui.horizontal(|ui|{ui.spinner();ui.label(p::section(if job.destructive{"Waiting for Windows"}else{"Working"}));});
                    ui.add(Label::new(&job.text).wrap());
                });
            }else if self.page==0{self.drive_list(ui);}
            else if let Some(tree)=self.tree.clone(){self.results(ui,tree);}
            else{p::empty(ui,t,"\u{e8b7}","Choose what to scan","Select a drive or drop a local folder here. Clear does not follow links or download cloud-only files.");}
        });
        if self.confirm
            && let Some(tree) = self.tree.clone()
        {
            self.confirm = !p::dialog(ctx, t, "Move selected files to the Recycle Bin?", |ui| {
                ui.label(format!("{} files. Windows may prompt for confirmation. Cancel any request for permanent deletion.",self.selected.len()));
                ScrollArea::vertical().max_height(210.).show(ui, |ui| {
                    for &id in &self.selected {
                        ui.add(Label::new(tree.path(id).display().to_string()).wrap());
                    }
                });
                let all_copies = self.dupes.as_ref().is_some_and(|d| {
                    d.groups
                        .iter()
                        .any(|g| g.iter().all(|id| self.selected.contains(id)))
                });
                if all_copies {
                    ui.colored_label(
                        t.warning,
                        "Remove at least one file in each duplicate set from the review list.",
                    );
                }
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            !all_copies,
                            Button::new(RichText::new("Move files").color(t.danger)),
                        )
                        .clicked()
                    {
                        let ids: Vec<_> = self.selected.iter().copied().collect();
                        let owner = self.hwnd;
                        self.run(ctx, "Moving reviewed items", true, move |_| {
                            storage::recycle(owner, &tree, &ids).map(ResultView::Recycled)
                        });
                        return true;
                    }
                    ui.button("Cancel").clicked()
                })
                .inner
            });
        }
        self.shell.finish(ctx);
    }
}
fn main() {
    p::run("Clear", Clear::new)
}
