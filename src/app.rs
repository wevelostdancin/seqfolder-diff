//! The SeqFolder Diff desktop application (CPUI immediate mode).
//!
//! The application owns its state and declares the interface each frame. All scanning and
//! hashing happens on a background thread; `App::update` drains its events and the CPUI waker
//! makes the window redraw. The core in `seqfolder_diff::core` owns every manifest and
//! comparison rule.

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use cpui::{
    Align, App, AppControl, Color, CursorIcon, FileDialog, FileDialogOutcome, FontSet, FontSpec,
    GenericFamily, IconName, Options, Sizing, Sort, Style, TableColumn, Theme, Tone, Ui, Waker,
};

use seqfolder_diff::core::manifest::{
    Manifest, create_manifest, default_manifest_name, default_report_name, exclusion_for,
    load_manifest, save_manifest,
};
use seqfolder_diff::core::report::{format_bytes, full_report, save_report, summary_text};
use seqfolder_diff::core::time;
use seqfolder_diff::core::types::{CoreError, Mode, Progress};
use seqfolder_diff::core::verify::{Report, Row, Status, Summary, verify_folder};

use crate::theme;

/// Opens the SeqFolder Diff window and runs the application.
pub fn run() -> Result<(), cpui::Error> {
    let options = Options::new("SeqFolder Diff")
        .size(1180, 780)
        .min_size(1000, 680)
        .centered()
        .themes(theme::light(), theme::dark())
        .fonts(app_fonts());
    cpui::run(options, SeqFolderApp::default())
}

/// The interface and monospaced font stacks, with platform fallbacks.
fn app_fonts() -> FontSet {
    let mut fonts = FontSet::default();
    fonts.ui = vec![
        FontSpec::Name("Avenir Next".into()),
        FontSpec::Name("Segoe UI".into()),
        FontSpec::Generic(GenericFamily::SansSerif),
    ];
    fonts.mono = vec![
        FontSpec::Name("SF Mono".into()),
        FontSpec::Name("Cascadia Mono".into()),
        FontSpec::Generic(GenericFamily::Monospace),
    ];
    fonts
}

// ---------------------------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Screen {
    Record,
    Verify,
}

struct RecordState {
    folder_text: String,
    mode: Mode,
    saved: Option<Rc<SavedManifest>>,
    error: Option<String>,
}

struct SavedManifest {
    root: PathBuf,
    path: PathBuf,
    manifest: Manifest,
}

#[derive(Clone)]
struct LoadedManifest {
    path: PathBuf,
    manifest: Manifest,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Filter {
    All,
    Problems,
    Status(Status),
}

impl Filter {
    fn matches(self, status: Status) -> bool {
        match self {
            Filter::All => true,
            Filter::Problems => status.is_problem(),
            Filter::Status(wanted) => wanted == status,
        }
    }
}

struct VerifyState {
    folder_text: String,
    manifest_text: String,
    loaded: Option<LoadedManifest>,
    mode: Mode,
    result: Option<Rc<Report>>,
    view: Vec<usize>,
    filter: Filter,
    search: String,
    sort: Option<Sort>,
    selected: Option<String>,
    error: Option<String>,
    /// Bumped on every manifest-text change so a late load result can be ignored.
    load_generation: u64,
    /// A manifest read running on a worker thread, if any.
    manifest_load: Option<Receiver<(u64, Result<LoadedManifest, String>)>>,
    /// Set when Verify was pressed before the manifest finished loading.
    pending_verify: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum JobKind {
    Record,
    Verify,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct HashSnapshot {
    bytes_done: u64,
    total_bytes: u64,
    files_done: usize,
    total_files: usize,
}

struct ActiveJob {
    kind: JobKind,
    cancel: Arc<AtomicBool>,
    /// Set by the record worker once it starts the atomic save. Cancel is too late then.
    commit_started: Arc<AtomicBool>,
    rx: Receiver<JobEvent>,
    started: Instant,
    hash_started: Option<Instant>,
    scanned: usize,
    hashing: Option<HashSnapshot>,
    cancelling: bool,
}

enum JobEvent {
    Progress(Progress),
    Recorded {
        manifest: Manifest,
        path: PathBuf,
        root: PathBuf,
    },
    Verified {
        report: Report,
    },
    Failed(CoreError),
    Disconnected,
}

enum Confirm {
    OverwriteManifest {
        root: PathBuf,
        mode: Mode,
        path: PathBuf,
    },
    OverwriteReport {
        path: PathBuf,
        inside_root: bool,
    },
    ReportInsideFolder {
        path: PathBuf,
    },
}

#[derive(Clone, Copy)]
enum ToastTone {
    Success,
    Danger,
    Neutral,
}

struct PendingToast {
    text: String,
    tone: ToastTone,
}

impl PendingToast {
    fn success(text: impl Into<String>) -> PendingToast {
        PendingToast {
            text: text.into(),
            tone: ToastTone::Success,
        }
    }

    fn neutral(text: impl Into<String>) -> PendingToast {
        PendingToast {
            text: text.into(),
            tone: ToastTone::Neutral,
        }
    }

    fn danger(text: impl Into<String>) -> PendingToast {
        PendingToast {
            text: text.into(),
            tone: ToastTone::Danger,
        }
    }
}

#[derive(Clone, Copy)]
enum ResultAction {
    Copy,
    SaveReport,
    VerifyAgain,
    EditInputs,
    ClearFilters,
}

pub struct SeqFolderApp {
    screen: Screen,
    record: RecordState,
    verify: VerifyState,
    job: Option<ActiveJob>,
    confirm: Option<Confirm>,
    toast: Option<PendingToast>,
    waker: Option<Waker>,
    report_save: Option<Receiver<(PathBuf, Result<(), String>)>>,
}

impl Default for SeqFolderApp {
    fn default() -> Self {
        SeqFolderApp {
            screen: Screen::Record,
            record: RecordState {
                folder_text: String::new(),
                mode: Mode::Full,
                saved: None,
                error: None,
            },
            verify: VerifyState {
                folder_text: String::new(),
                manifest_text: String::new(),
                loaded: None,
                mode: Mode::Fast,
                result: None,
                view: Vec::new(),
                filter: Filter::All,
                search: String::new(),
                sort: None,
                selected: None,
                error: None,
                load_generation: 0,
                manifest_load: None,
                pending_verify: false,
            },
            job: None,
            confirm: None,
            toast: None,
            waker: None,
            report_save: None,
        }
    }
}

impl ActiveJob {
    fn new(
        kind: JobKind,
        cancel: Arc<AtomicBool>,
        commit_started: Arc<AtomicBool>,
        rx: Receiver<JobEvent>,
    ) -> ActiveJob {
        ActiveJob {
            kind,
            cancel,
            commit_started,
            rx,
            started: Instant::now(),
            hash_started: None,
            scanned: 0,
            hashing: None,
            cancelling: false,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// App lifecycle
// ---------------------------------------------------------------------------------------------

impl App for SeqFolderApp {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        self.waker = Some(ui.waker());
        // A waker normally runs `update` first; draining here too keeps state current if a
        // frame is drawn for any other reason.
        self.drain_job();
        self.drain_manifest_load();
        self.drain_report_save();

        let dropped = ui.dropped_files().to_vec();
        if !dropped.is_empty() {
            self.handle_dropped(dropped);
        }
        self.handle_file_dialogs(ui);

        ui.row().fill().items_stretch().children(|ui| {
            self.sidebar(ui);
            match self.screen {
                Screen::Record => self.record_screen(ui),
                Screen::Verify => self.verify_screen(ui),
            }
        });

        self.confirm_ui(ui);
        if let Some(toast) = self.toast.take() {
            let t = ui.toast(toast.text);
            let _ = match toast.tone {
                ToastTone::Success => t.success(),
                ToastTone::Danger => t.danger(),
                ToastTone::Neutral => t,
            };
        }
    }

    fn update(&mut self, app: &mut AppControl<'_>) {
        self.drain_job();
        self.drain_manifest_load();
        self.drain_report_save();
        if app.windows().is_empty() {
            app.quit();
        }
    }
}

impl SeqFolderApp {
    // --- Job events ---------------------------------------------------------------------------

    fn drain_job(&mut self) {
        let mut events = Vec::new();
        if let Some(job) = self.job.as_mut() {
            loop {
                match job.rx.try_recv() {
                    Ok(event) => events.push(event),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        events.push(JobEvent::Disconnected);
                        break;
                    }
                }
            }
        }
        for event in events {
            match event {
                JobEvent::Progress(progress) => {
                    if let Some(job) = self.job.as_mut() {
                        match progress {
                            Progress::Scanning { files_found } => job.scanned = files_found,
                            Progress::Hashing {
                                bytes_done,
                                total_bytes,
                                files_done,
                                total_files,
                            } => {
                                if job.hash_started.is_none() {
                                    job.hash_started = Some(Instant::now());
                                }
                                job.hashing = Some(HashSnapshot {
                                    bytes_done,
                                    total_bytes,
                                    files_done,
                                    total_files,
                                });
                            }
                        }
                    }
                }
                JobEvent::Recorded {
                    manifest,
                    path,
                    root,
                } => {
                    self.job = None;
                    self.record.saved = Some(Rc::new(SavedManifest {
                        root,
                        path: path.clone(),
                        manifest,
                    }));
                    self.record.error = None;
                    self.toast = Some(PendingToast::success(format!(
                        "Manifest saved to {}",
                        path.display()
                    )));
                }
                JobEvent::Verified { report } => {
                    self.job = None;
                    let report = Rc::new(report);
                    self.verify.result = Some(report.clone());
                    self.verify.error = None;
                    self.verify.filter = Filter::All;
                    self.verify.search.clear();
                    self.verify.sort = None;
                    self.verify.selected = None;
                    self.rebuild_view();
                    // The default view is problems first, then path: the first row of that
                    // view is the first problem, or the first file when everything is OK.
                    self.verify.selected = self
                        .verify
                        .view
                        .first()
                        .map(|&index| report.rows[index].path.clone());
                }
                JobEvent::Failed(error) => {
                    let kind = self.job.as_ref().map(|job| job.kind);
                    self.job = None;
                    if error == CoreError::Cancelled {
                        self.toast =
                            Some(PendingToast::neutral("Cancelled — nothing was written."));
                    } else {
                        let message = error.to_string();
                        match kind {
                            Some(JobKind::Record) => self.record.error = Some(message),
                            Some(JobKind::Verify) | None => self.verify.error = Some(message),
                        }
                    }
                }
                JobEvent::Disconnected => {
                    if self.job.is_some() {
                        let kind = self.job.as_ref().map(|job| job.kind);
                        self.job = None;
                        let message =
                            "The background task stopped unexpectedly. Try again.".to_owned();
                        match kind {
                            Some(JobKind::Record) => self.record.error = Some(message),
                            _ => self.verify.error = Some(message),
                        }
                    }
                }
            }
        }
    }

    // --- File dialogs and drops ----------------------------------------------------------------

    fn handle_file_dialogs(&mut self, ui: &mut Ui<'_>) {
        if let Some(outcome) = ui.file_dialog_outcome("record_folder") {
            match outcome {
                FileDialogOutcome::Chosen(paths) => {
                    if let Some(path) = paths.first() {
                        self.record.folder_text = path.display().to_string();
                        self.record.saved = None;
                        self.record.error = None;
                    }
                }
                FileDialogOutcome::Unavailable => {
                    self.record.error = Some(
                        "The system file dialog is not available here. Type or paste the folder path into the field instead."
                            .to_owned(),
                    );
                }
                _ => {}
            }
        }
        if let Some(outcome) = ui.file_dialog_outcome("record_save") {
            match outcome {
                FileDialogOutcome::Chosen(paths) => {
                    if let Some(path) = paths.first().cloned() {
                        let root = PathBuf::from(self.record.folder_text.trim());
                        if !root.is_dir() {
                            self.record.error = Some(format!(
                                "The folder {} does not exist or is not a folder.",
                                root.display()
                            ));
                        } else if destination_exists(&path) {
                            self.ask_confirm(
                                ui,
                                Confirm::OverwriteManifest {
                                    root,
                                    mode: self.record.mode,
                                    path,
                                },
                            );
                        } else {
                            self.start_record_job(ui.waker(), root, self.record.mode, path, false);
                        }
                    }
                }
                FileDialogOutcome::Unavailable => {
                    self.record.error =
                        Some("The system save dialog is not available here. Try again.".to_owned());
                }
                _ => {}
            }
        }
        if let Some(outcome) = ui.file_dialog_outcome("verify_folder") {
            match outcome {
                FileDialogOutcome::Chosen(paths) => {
                    if let Some(path) = paths.first() {
                        self.verify.folder_text = path.display().to_string();
                        self.reset_verify_result();
                        self.verify.error = None;
                    }
                }
                FileDialogOutcome::Unavailable => {
                    self.verify.error = Some(
                        "The system file dialog is not available here. Type or paste the folder path into the field instead."
                            .to_owned(),
                    );
                }
                _ => {}
            }
        }
        if let Some(outcome) = ui.file_dialog_outcome("verify_manifest") {
            match outcome {
                FileDialogOutcome::Chosen(paths) => {
                    if let Some(path) = paths.first() {
                        self.verify.manifest_text = path.display().to_string();
                        self.verify.loaded = None;
                        self.verify.error = None;
                        self.verify.pending_verify = false;
                        self.reset_verify_result();
                        self.schedule_manifest_load();
                    }
                }
                FileDialogOutcome::Unavailable => {
                    self.verify.error = Some(
                        "The system file dialog is not available here. Type or paste the manifest path into the field instead."
                            .to_owned(),
                    );
                }
                _ => {}
            }
        }
        if let Some(outcome) = ui.file_dialog_outcome("report_save") {
            match outcome {
                FileDialogOutcome::Chosen(paths) => {
                    if let Some(path) = paths.first().cloned() {
                        self.begin_report_save(ui, path);
                    }
                }
                FileDialogOutcome::Unavailable => {
                    self.verify.error =
                        Some("The system save dialog is not available here. Try again.".to_owned());
                }
                _ => {}
            }
        }
    }

    fn handle_dropped(&mut self, dropped: Vec<PathBuf>) {
        if self.job.is_some() {
            return;
        }
        match self.screen {
            Screen::Record => {
                for path in dropped {
                    if path.is_dir() {
                        self.record.folder_text = path.display().to_string();
                        self.record.saved = None;
                        self.record.error = None;
                    } else {
                        self.record.error = Some(format!(
                            "Drop a folder here, not a file: {}",
                            path.display()
                        ));
                    }
                }
            }
            Screen::Verify => {
                for path in dropped {
                    if path.is_dir() {
                        self.verify.folder_text = path.display().to_string();
                        self.reset_verify_result();
                        self.verify.error = None;
                    } else if path.is_file() {
                        self.verify.manifest_text = path.display().to_string();
                        self.verify.loaded = None;
                        self.verify.error = None;
                        self.verify.pending_verify = false;
                        self.reset_verify_result();
                        self.schedule_manifest_load();
                    } else {
                        self.verify.error = Some(format!(
                            "Drop a folder or a manifest file here, not: {}",
                            path.display()
                        ));
                    }
                }
            }
        }
    }

    fn ask_confirm(&mut self, ui: &mut Ui<'_>, confirm: Confirm) {
        self.confirm = Some(confirm);
        ui.open_dialog("confirm");
    }

    // --- Record job -----------------------------------------------------------------------------

    fn start_record_job(
        &mut self,
        waker: Waker,
        root: PathBuf,
        mode: Mode,
        save_path: PathBuf,
        overwrite: bool,
    ) {
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel);
        let commit_started = Arc::new(AtomicBool::new(false));
        let worker_commit = Arc::clone(&commit_started);
        let worker_waker = waker.clone();
        let worker_root = root.clone();
        let worker_save = save_path.clone();
        std::thread::spawn(move || {
            let exclude: Vec<String> = exclusion_for(&worker_root, &worker_save)
                .into_iter()
                .collect();
            let result = {
                let mut send_progress = |progress: Progress| {
                    let _ = tx.send(JobEvent::Progress(progress));
                    worker_waker.wake();
                };
                create_manifest(
                    &worker_root,
                    mode,
                    &exclude,
                    &worker_cancel,
                    &mut send_progress,
                )
                .and_then(|manifest| {
                    if worker_cancel.load(Ordering::Relaxed) {
                        return Err(CoreError::Cancelled);
                    }
                    worker_commit.store(true, Ordering::SeqCst);
                    save_manifest(&worker_save, &manifest, overwrite).map(|()| manifest)
                })
            };
            let event = match result {
                Ok(manifest) => JobEvent::Recorded {
                    manifest,
                    path: worker_save,
                    root: worker_root,
                },
                Err(error) => JobEvent::Failed(error),
            };
            let _ = tx.send(event);
            worker_waker.wake();
        });
        self.job = Some(ActiveJob::new(JobKind::Record, cancel, commit_started, rx));
        self.record.saved = None;
        self.record.error = None;
    }

    fn begin_verify(&mut self, waker: Waker) {
        let root_text = self.verify.folder_text.trim().to_owned();
        if root_text.is_empty() {
            self.verify.error = Some("Choose a folder to verify first.".to_owned());
            return;
        }
        let root = PathBuf::from(&root_text);
        if !root.is_dir() {
            self.verify.error = Some(format!(
                "The folder {} does not exist or is not a folder.",
                root.display()
            ));
            return;
        }
        let manifest_text = self.verify.manifest_text.trim().to_owned();
        if manifest_text.is_empty() {
            self.verify.error = Some("Choose the manifest to verify against.".to_owned());
            return;
        }
        let manifest_path = PathBuf::from(&manifest_text);
        let current = self
            .verify
            .loaded
            .as_ref()
            .is_some_and(|loaded| loaded.path == manifest_path);
        if !current {
            self.verify.error = None;
            self.verify.pending_verify = true;
            self.schedule_manifest_load();
            return;
        }
        self.verify.pending_verify = false;
        let Some(loaded) = self.verify.loaded.clone() else {
            return;
        };
        let mut mode = self.verify.mode;
        if mode == Mode::Full && loaded.manifest.mode == Mode::Fast {
            mode = Mode::Fast;
            self.verify.mode = Mode::Fast;
        }
        self.start_verify_job(waker, root, loaded.path, loaded.manifest, mode);
    }

    fn start_verify_job(
        &mut self,
        waker: Waker,
        root: PathBuf,
        manifest_path: PathBuf,
        manifest: Manifest,
        mode: Mode,
    ) {
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel);
        let worker_waker = waker.clone();
        std::thread::spawn(move || {
            let exclude: Vec<String> = exclusion_for(&root, &manifest_path).into_iter().collect();
            let result = {
                let mut send_progress = |progress: Progress| {
                    let _ = tx.send(JobEvent::Progress(progress));
                    worker_waker.wake();
                };
                verify_folder(
                    &root,
                    &manifest,
                    &manifest_path,
                    mode,
                    &exclude,
                    &worker_cancel,
                    &mut send_progress,
                )
            };
            let event = match result {
                Ok(report) => JobEvent::Verified { report },
                Err(error) => JobEvent::Failed(error),
            };
            let _ = tx.send(event);
            worker_waker.wake();
        });
        self.job = Some(ActiveJob::new(
            JobKind::Verify,
            cancel,
            Arc::new(AtomicBool::new(false)),
            rx,
        ));
        self.verify.result = None;
        self.verify.view.clear();
        self.verify.selected = None;
        self.verify.error = None;
        self.verify.filter = Filter::All;
        self.verify.search.clear();
        self.verify.sort = None;
    }

    /// Starts reading the manifest on a worker thread. A result is applied in
    /// `drain_manifest_load`; stale results are ignored by generation.
    fn schedule_manifest_load(&mut self) {
        self.verify.load_generation = self.verify.load_generation.wrapping_add(1);
        let generation = self.verify.load_generation;
        self.verify.manifest_load = None;
        let text = self.verify.manifest_text.trim().to_owned();
        if text.is_empty() {
            return;
        }
        let path = PathBuf::from(text);
        let (tx, rx) = mpsc::channel();
        let waker = self.waker.clone();
        std::thread::spawn(move || {
            let result = load_manifest(&path)
                .map(|manifest| LoadedManifest { path, manifest })
                .map_err(|error| error.to_string());
            let _ = tx.send((generation, result));
            if let Some(waker) = waker {
                waker.wake();
            }
        });
        self.verify.manifest_load = Some(rx);
    }

    fn drain_manifest_load(&mut self) {
        let mut outcome = None;
        if let Some(rx) = self.verify.manifest_load.as_ref() {
            match rx.try_recv() {
                Ok(result) => outcome = Some(result),
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    self.verify.manifest_load = None;
                    self.verify.pending_verify = false;
                    self.verify.error =
                        Some("The manifest reader stopped unexpectedly. Try again.".to_owned());
                    return;
                }
            }
        }
        let Some((generation, result)) = outcome else {
            return;
        };
        self.verify.manifest_load = None;
        if generation != self.verify.load_generation {
            return;
        }
        let should_verify = self.verify.pending_verify;
        self.verify.pending_verify = false;
        match result {
            Ok(loaded) => {
                self.verify.mode = loaded.manifest.mode;
                self.verify.loaded = Some(loaded);
                self.verify.error = None;
                self.reset_verify_result();
                if should_verify
                    && self.screen == Screen::Verify
                    && let Some(waker) = self.waker.clone()
                {
                    self.begin_verify(waker);
                }
            }
            Err(message) => {
                self.verify.loaded = None;
                self.verify.error = Some(message);
                self.reset_verify_result();
            }
        }
    }

    fn reset_verify_result(&mut self) {
        self.verify.pending_verify = false;
        self.verify.result = None;
        self.verify.view.clear();
        self.verify.selected = None;
        self.verify.filter = Filter::All;
        self.verify.search.clear();
        self.verify.sort = None;
    }

    // --- Report save ----------------------------------------------------------------------------

    fn begin_report_save(&mut self, ui: &mut Ui<'_>, path: PathBuf) {
        let Some(report) = self.verify.result.clone() else {
            self.verify.error =
                Some("The verification result is no longer available. Run the check again.".into());
            return;
        };
        let exists = destination_exists(&path);
        let inside_root = exclusion_for(&report.root, &path).is_some();
        if exists {
            self.ask_confirm(ui, Confirm::OverwriteReport { path, inside_root });
        } else if inside_root {
            self.ask_confirm(ui, Confirm::ReportInsideFolder { path });
        } else {
            self.save_report_now(&path, false);
        }
    }

    fn save_report_now(&mut self, path: &Path, overwrite: bool) {
        let Some(report) = self.verify.result.clone() else {
            self.toast = Some(PendingToast::danger(
                "The verification result is no longer available. Run the check again.",
            ));
            return;
        };
        let report = (*report).clone();
        let path = path.to_path_buf();
        let (tx, rx) = mpsc::channel();
        let waker = self.waker.clone();
        std::thread::spawn(move || {
            let text = full_report(&report);
            let result = save_report(&path, &text, overwrite).map_err(|error| error.to_string());
            let _ = tx.send((path, result));
            if let Some(waker) = waker {
                waker.wake();
            }
        });
        self.report_save = Some(rx);
    }

    fn drain_report_save(&mut self) {
        let mut outcome = None;
        if let Some(rx) = self.report_save.as_ref() {
            match rx.try_recv() {
                Ok(result) => outcome = Some(result),
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    self.report_save = None;
                    self.toast = Some(PendingToast::danger(
                        "The report could not be saved. Try again.",
                    ));
                    return;
                }
            }
        }
        let Some((path, result)) = outcome else {
            return;
        };
        self.report_save = None;
        match result {
            Ok(()) => {
                self.toast = Some(PendingToast::success(format!(
                    "Report saved to {}",
                    path.display()
                )));
            }
            Err(message) => {
                self.toast = Some(PendingToast::danger(message));
            }
        }
    }

    // --- Confirmation dialog --------------------------------------------------------------------

    fn confirm_ui(&mut self, ui: &mut Ui<'_>) {
        let Some(confirm) = self.confirm.as_ref() else {
            return;
        };
        if !ui.is_dialog_open("confirm") {
            ui.open_dialog("confirm");
        }
        let (title, description, confirm_label, danger) = match confirm {
            Confirm::OverwriteManifest { path, .. } => (
                "Replace this manifest?".to_owned(),
                format!(
                    "A manifest already exists at\n{}\n\nSaving will replace it. The old manifest cannot be recovered.",
                    path.display()
                ),
                "Replace manifest",
                true,
            ),
            Confirm::OverwriteReport { path, inside_root } => {
                let mut text = format!(
                    "A report already exists at\n{}\n\nSaving will replace it.",
                    path.display()
                );
                if *inside_root {
                    text.push_str(
                        "\n\nThe report is inside the verified folder and will appear as NEW on the next check.",
                    );
                }
                (
                    "Replace this report?".to_owned(),
                    text,
                    "Replace report",
                    true,
                )
            }
            Confirm::ReportInsideFolder { path } => (
                "Save the report inside the folder?".to_owned(),
                format!(
                    "The report will become a file in the verified folder:\n{}\n\nThe next verification will list it as NEW. Save it in the parent folder to keep the folder unchanged.",
                    path.display()
                ),
                "Save report anyway",
                false,
            ),
        };
        let mut dialog = ui
            .alert_dialog("confirm", title)
            .description(description)
            .cancel("Cancel")
            .confirm(confirm_label);
        if danger {
            dialog = dialog.danger();
        }
        let confirmed = dialog.confirmed();
        let dismissed = ui.dialog_dismissed("confirm");
        if confirmed {
            if let Some(confirm) = self.confirm.take() {
                match confirm {
                    Confirm::OverwriteManifest { root, mode, path } => {
                        self.start_record_job(ui.waker(), root, mode, path, true);
                    }
                    Confirm::OverwriteReport { path, .. } => self.save_report_now(&path, true),
                    Confirm::ReportInsideFolder { path } => self.save_report_now(&path, false),
                }
            }
        } else if dismissed {
            self.confirm = None;
        }
    }

    // --- View helpers ---------------------------------------------------------------------------

    fn rebuild_view(&mut self) {
        let Some(report) = self.verify.result.clone() else {
            self.verify.view.clear();
            return;
        };
        let filter = self.verify.filter;
        let needle = self.verify.search.trim().to_lowercase();
        let mut view: Vec<usize> = report
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| {
                filter.matches(row.status)
                    && (needle.is_empty() || row.path.to_lowercase().contains(&needle))
            })
            .map(|(index, _)| index)
            .collect();
        match self.verify.sort {
            Some(sort) => view.sort_by(|&a, &b| {
                let ra = &report.rows[a];
                let rb = &report.rows[b];
                let ordering = match sort.column {
                    0 => ra.status.sort_rank().cmp(&rb.status.sort_rank()),
                    1 => ra.path.cmp(&rb.path),
                    _ => row_size(ra).cmp(&row_size(rb)),
                };
                sort.order(ordering).then_with(|| ra.path.cmp(&rb.path))
            }),
            None => view.sort_by(|&a, &b| {
                let ra = &report.rows[a];
                let rb = &report.rows[b];
                ra.status
                    .sort_rank()
                    .cmp(&rb.status.sort_rank())
                    .then_with(|| ra.path.cmp(&rb.path))
            }),
        }
        self.verify.view = view;
        if let Some(selected) = self.verify.selected.clone() {
            let still_visible = self
                .verify
                .view
                .iter()
                .any(|&index| report.rows[index].path == selected);
            if !still_visible {
                self.verify.selected = None;
            }
        }
    }

    // --- Sidebar ---------------------------------------------------------------------------------

    fn sidebar(&mut self, ui: &mut Ui<'_>) {
        let rail = theme::rail();
        let active_job = self.job.is_some();
        let mut chosen = self.screen;
        ui.with_theme(rail, |ui| {
            ui.column()
                .w(236)
                .h_fill()
                .bg(rail.background)
                .px(16)
                .pt(22)
                .pb(16)
                .gap(4)
                .children(|ui| {
                    brand(ui, &rail);
                    ui.column().gap(2).pt(26).children(|ui| {
                        ui.sidebar_label("Workflow");
                        ui.sidebar_item(&mut chosen, Screen::Record, "Record manifest")
                            .icon(IconName::FilePlus)
                            .disabled(active_job);
                        ui.sidebar_item(&mut chosen, Screen::Verify, "Verify folder")
                            .icon(IconName::ShieldCheck)
                            .disabled(active_job);
                    });
                    ui.spacer();
                    ui.column()
                        .p(12)
                        .gap(6)
                        .rounded(10)
                        .bg(rail.surface)
                        .border(1, rail.border)
                        .children(|ui| {
                            ui.row().gap(6).items_center().children(|ui| {
                                ui.icon(IconName::Lock)
                                    .size(14)
                                    .text_color(rail.muted_foreground);
                                ui.text("Read-only by design")
                                    .text_sm()
                                    .font_semibold()
                                    .text_color(rail.foreground);
                            });
                            ui.text("Files are only read. Nothing is moved, renamed, or deleted.")
                                .text_sm()
                                .text_color(rail.muted_foreground);
                        });
                    ui.column().pt(6).children(|ui| {
                        ui.text("v0.1.0 · local only")
                            .text_sm()
                            .text_color(rail.muted_foreground);
                    });
                });
        });
        if chosen != self.screen && !active_job {
            self.screen = chosen;
            self.verify.pending_verify = false;
        }
    }

    // --- Record screen --------------------------------------------------------------------------

    fn record_screen(&mut self, ui: &mut Ui<'_>) {
        if self.job.is_some() {
            self.job_view(ui);
            return;
        }
        if let Some(saved) = self.record.saved.clone() {
            self.record_saved(ui, saved);
            return;
        }
        ui.scroll().fill().p(32).children(|ui| {
            ui.column()
                .w_fill()
                .max_w(820)
                .gap(18)
                .children(|ui| {
                    screen_heading(
                        ui,
                        "Record a manifest",
                        "Take a snapshot of a folder before it leaves this machine. Later you can check any copy against it.",
                    );

                    if let Some(error) = self.record.error.clone()
                        && ui
                            .alert(error)
                            .title("Could not create the manifest")
                            .danger()
                            .closable()
                            .closed()
                    {
                        self.record.error = None;
                    }

                    ui.column().w_fill().gap(6).children(|ui| {
                        field_label(ui, "Folder");
                        ui.row().w_fill().gap(8).children(|ui| {
                            let response = ui
                                .text_input(&mut self.record.folder_text)
                                .placeholder("/path/to/folder")
                                .icon(IconName::Folder)
                                .clearable()
                                .aria_label("Folder path")
                                .w_fill()
                                .response();
                            if response.changed() {
                                self.record.saved = None;
                                self.record.error = None;
                            }
                            if ui
                                .button("Choose folder…")
                                .outline()
                                .icon(IconName::FolderOpen)
                                .clicked()
                            {
                                ui.show_file_dialog(
                                    "record_folder",
                                    FileDialog::open_folder().title("Choose a folder to record"),
                                );
                            }
                        });
                        ui.text("Drop a folder anywhere in this window, or paste its path.")
                            .text_sm()
                            .muted();
                    });

                    ui.column().w_fill().gap(8).children(|ui| {
                        field_label(ui, "How should it be recorded?");
                        mode_card(
                            ui,
                            &mut self.record.mode,
                            Mode::Full,
                            "Full check — SHA-256",
                            "Reads every byte and records a SHA-256 hash for each file. The only mode that proves the copy is identical.",
                            Some(("Recommended", Tone::Success)),
                            true,
                        );
                        mode_card(
                            ui,
                            &mut self.record.mode,
                            Mode::Fast,
                            "Fast check — metadata only",
                            "Records path, size, and modification time. Quick, but a heuristic: equal metadata does not prove equal content.",
                            Some(("Heuristic", Tone::Warning)),
                            true,
                        );
                    });

                    ui.row().w_fill().gap(10).items_center().children(|ui| {
                        let ready = !self.record.folder_text.trim().is_empty();
                        if ui
                            .button("Create manifest…")
                            .primary()
                            .large()
                            .icon(IconName::FilePlus)
                            .disabled(!ready)
                            .clicked()
                        {
                            let root = PathBuf::from(self.record.folder_text.trim());
                            if !root.is_dir() {
                                self.record.error = Some(format!(
                                    "The folder {} does not exist or is not a folder.",
                                    root.display()
                                ));
                            } else {
                                let dialog = FileDialog::save_file()
                                    .title("Save manifest")
                                    .file_name(default_manifest_name(&root))
                                    .directory(parent_dir(&root))
                                    .filter("SeqFolder manifest", &["json"]);
                                ui.show_file_dialog("record_save", dialog);
                            }
                        }
                        ui.text(if ready {
                            "You will choose where to save it next."
                        } else {
                            "Choose a folder first."
                        })
                        .text_sm()
                        .muted();
                    });

                    how_it_works(ui);
                });
        });
    }

    fn record_saved(&mut self, ui: &mut Ui<'_>, saved: Rc<SavedManifest>) {
        let t = ui.theme();
        let mut verify_this = false;
        let mut another = false;
        ui.scroll().fill().p(32).children(|ui| {
            ui.column()
                .w_fill()
                .max_w(820)
                .gap(18)
                .children(|ui| {
                    screen_heading(
                        ui,
                        "Manifest saved",
                        "The snapshot is ready. Keep it with the data, or send it alongside.",
                    );
                    ui.column()
                        .w_fill()
                        .p(20)
                        .gap(14)
                        .bg(t.surface)
                        .border(1, t.border)
                        .rounded(t.radius_lg)
                        .children(|ui| {
                            ui.row().gap(12).items_center().children(|ui| {
                                ui.column()
                                    .w(38)
                                    .h(38)
                                    .rounded_full()
                                    .bg(t.success.alpha(0.14))
                                    .items_center()
                                    .justify_center()
                                    .children(|ui| {
                                        ui.icon(IconName::Check)
                                            .size(19)
                                            .text_color(t.success);
                                    });
                                ui.column().gap(2).children(|ui| {
                                    ui.text("Manifest ready")
                                        .font_semibold()
                                        .text_size(16.0);
                                    ui.text(saved.path.display().to_string())
                                        .mono()
                                        .text_sm()
                                        .muted();
                                });
                            });
                            ui.separator();
                            ui.row().w_fill().gap(28).children(|ui| {
                                stat(
                                    ui,
                                    "Files",
                                    &format_count(saved.manifest.entries.len()),
                                );
                                stat(
                                    ui,
                                    "Size",
                                    &format_bytes(saved.manifest.total_bytes()),
                                );
                                stat(
                                    ui,
                                    "Mode",
                                    match saved.manifest.mode {
                                        Mode::Full => "Full · SHA-256",
                                        Mode::Fast => "Fast · metadata only",
                                    },
                                );
                                stat(ui, "Recorded", &saved.manifest.created_at);
                            });
                            if saved.manifest.mode == Mode::Fast {
                                ui.text(
                                    "Fast manifest: it compares size and modification time only and is a heuristic, not proof of content identity.",
                                )
                                .text_sm()
                                .muted();
                            }
                        });
                    ui.row().w_fill().gap(10).children(|ui| {
                        if ui
                            .button("Verify this folder")
                            .primary()
                            .large()
                            .icon(IconName::ShieldCheck)
                            .clicked()
                        {
                            verify_this = true;
                        }
                        if ui
                            .button("Record another")
                            .ghost()
                            .large()
                            .icon(IconName::Plus)
                            .clicked()
                        {
                            another = true;
                        }
                    });
                    ui.text(
                        "The manifest is excluded from its own scan. Source files were only read.",
                    )
                    .text_sm()
                    .muted();
                });
        });
        if verify_this {
            self.verify.folder_text = saved.root.display().to_string();
            self.verify.manifest_text = saved.path.display().to_string();
            self.verify.mode = saved.manifest.mode;
            self.verify.loaded = Some(LoadedManifest {
                path: saved.path.clone(),
                manifest: saved.manifest.clone(),
            });
            self.reset_verify_result();
            self.verify.error = None;
            self.screen = Screen::Verify;
        }
        if another {
            self.record.saved = None;
            self.record.folder_text.clear();
            self.record.error = None;
        }
    }

    // --- Verify screen --------------------------------------------------------------------------

    fn verify_screen(&mut self, ui: &mut Ui<'_>) {
        if self.job.is_some() {
            self.job_view(ui);
            return;
        }
        if self.verify.result.is_some() {
            self.verify_result(ui);
            return;
        }
        let mut start_verify = false;
        ui.scroll().fill().p(32).children(|ui| {
            ui.column()
                .w_fill()
                .max_w(820)
                .gap(18)
                .children(|ui| {
                    screen_heading(
                        ui,
                        "Verify a folder",
                        "Compare a folder with a manifest recorded earlier. Nothing in the folder is changed.",
                    );

                    if let Some(error) = self.verify.error.clone()
                        && ui
                            .alert(error)
                            .title("Cannot verify")
                            .danger()
                            .closable()
                            .closed()
                    {
                        self.verify.error = None;
                    }

                    ui.column().w_fill().gap(6).children(|ui| {
                        field_label(ui, "Folder to verify");
                        ui.row().w_fill().gap(8).children(|ui| {
                            let response = ui
                                .text_input(&mut self.verify.folder_text)
                                .placeholder("/path/to/folder")
                                .icon(IconName::Folder)
                                .clearable()
                                .aria_label("Folder to verify")
                                .w_fill()
                                .response();
                            if response.changed() {
                                self.verify.error = None;
                                self.reset_verify_result();
                            }
                            if ui
                                .button("Choose folder…")
                                .outline()
                                .icon(IconName::FolderOpen)
                                .w(162)
                                .clicked()
                            {
                                ui.show_file_dialog(
                                    "verify_folder",
                                    FileDialog::open_folder().title("Choose a folder to verify"),
                                );
                            }
                        });
                    });

                    ui.column().w_fill().gap(6).children(|ui| {
                        field_label(ui, "Manifest");
                        ui.row().w_fill().gap(8).children(|ui| {
                            let response = ui
                                .text_input(&mut self.verify.manifest_text)
                                .placeholder("/path/to/folder.seqfolder.json")
                                .icon(IconName::FileJson)
                                .clearable()
                                .aria_label("Manifest path")
                                .w_fill()
                                .response();
                            if response.changed() {
                                self.verify.loaded = None;
                                self.verify.error = None;
                                self.reset_verify_result();
                                // A typed path that already points at a file is loaded in the
                                // background, so its summary and mode choice appear without a
                                // click and the window stays responsive.
                                if Path::new(self.verify.manifest_text.trim()).is_file() {
                                    self.schedule_manifest_load();
                                } else {
                                    self.verify.load_generation =
                                        self.verify.load_generation.wrapping_add(1);
                                    self.verify.manifest_load = None;
                                }
                            }
                            if ui
                                .button("Choose manifest…")
                                .outline()
                                .icon(IconName::FileText)
                                .w(162)
                                .clicked()
                            {
                                ui.show_file_dialog(
                                    "verify_manifest",
                                    FileDialog::open_file()
                                        .title("Choose a manifest")
                                        .filter("SeqFolder manifest", &["json"]),
                                );
                            }
                        });
                        ui.text("Drop a folder or a manifest anywhere in this window.")
                            .text_sm()
                            .muted();
                    });

                    if self.verify.manifest_load.is_some() {
                        ui.row().gap(8).items_center().children(|ui| {
                            ui.spinner().size(14);
                            ui.text("Reading manifest…").text_sm().muted();
                        });
                    } else if let Some(loaded) = self.verify.loaded.as_ref() {
                        manifest_card(ui, loaded);
                    }

                    let fast_manifest = self
                        .verify
                        .loaded
                        .as_ref()
                        .is_some_and(|loaded| loaded.manifest.mode == Mode::Fast);
                    ui.column().w_fill().gap(8).children(|ui| {
                        field_label(ui, "How should this copy be checked?");
                        mode_card(
                            ui,
                            &mut self.verify.mode,
                            Mode::Full,
                            "Full check — SHA-256",
                            "Compares size and SHA-256 for every file. The only mode that proves the copy is identical.",
                            None,
                            !fast_manifest,
                        );
                        mode_card(
                            ui,
                            &mut self.verify.mode,
                            Mode::Fast,
                            "Fast check — metadata only",
                            "Compares path, size, and modification time. Quick, but a heuristic, not proof of content identity.",
                            Some(("Heuristic", Tone::Warning)),
                            true,
                        );
                        if fast_manifest {
                            ui.text(
                                "This manifest was recorded in fast mode and has no SHA-256 hashes. Full check is unavailable; verify in fast mode or record a new full manifest.",
                            )
                            .text_sm()
                            .muted();
                        }
                    });

                    ui.row().w_fill().gap(10).items_center().children(|ui| {
                        if ui
                            .button("Verify folder")
                            .primary()
                            .large()
                            .icon(IconName::ShieldCheck)
                            .clicked()
                        {
                            start_verify = true;
                        }
                        ui.text("You can cancel at any time; nothing is written.")
                            .text_sm()
                            .muted();
                    });

                    status_guide(ui);
                });
        });
        if start_verify {
            self.begin_verify(ui.waker());
        }
    }

    fn verify_result(&mut self, ui: &mut Ui<'_>) {
        let Some(report) = self.verify.result.clone() else {
            return;
        };
        let t = ui.theme();
        let mut action: Option<ResultAction> = None;
        let heading = if report.summary.problems() == 0 {
            if report.hashes_checked {
                "Copy matches the manifest"
            } else {
                "Metadata matches the manifest"
            }
        } else {
            "Copy does not match the manifest"
        };
        let context_line = format!(
            "{}  ·  manifest {}  ·  checked {}",
            report.root.display(),
            report.manifest_path.display(),
            report.generated_at
        );

        ui.column().fill().p(32).gap(10).children(|ui| {
            if let Some(error) = self.verify.error.clone()
                && ui
                    .alert(error)
                    .title("Cannot verify again")
                    .danger()
                    .closable()
                    .closed()
            {
                self.verify.error = None;
            }
            ui.row().w_fill().gap(12).items_center().children(|ui| {
                ui.title(heading)
                    .font_semibold()
                    .text_size(t.font_size_title + 4.0);
                result_badge(ui, &report.summary);
                ui.spacer();
                if ui
                    .button("Copy summary")
                    .outline()
                    .icon(IconName::Copy)
                    .clicked()
                {
                    action = Some(ResultAction::Copy);
                }
                if ui
                    .button("Save report…")
                    .outline()
                    .icon(IconName::Save)
                    .clicked()
                {
                    action = Some(ResultAction::SaveReport);
                }
            });

            ui.row().w_fill().gap(12).items_center().children(|ui| {
                ui.column().w_fill().gap(2).children(|ui| {
                    ui.text(summary_sentence(&report))
                        .text_size(14.0)
                        .font_medium();
                    let response = ui
                        .text(&context_line)
                        .text_sm()
                        .muted()
                        .truncate()
                        .response();
                    ui.tooltip(&response, &context_line);
                });
                if ui
                    .button("Verify again")
                    .outline()
                    .small()
                    .icon(IconName::RotateCcw)
                    .clicked()
                {
                    action = Some(ResultAction::VerifyAgain);
                }
                if ui
                    .button("Edit inputs")
                    .ghost()
                    .small()
                    .icon(IconName::Edit)
                    .clicked()
                {
                    action = Some(ResultAction::EditInputs);
                }
            });

            status_strip(ui, &report.summary);

            ui.row().w_fill().gap(16).items_center().children(|ui| {
                status_legend(ui, Status::Ok, report.summary.ok);
                status_legend(ui, Status::Modified, report.summary.modified);
                status_legend(ui, Status::New, report.summary.new);
                status_legend(ui, Status::Missing, report.summary.missing);
                if report.summary.unreadable > 0 {
                    status_legend(ui, Status::Unreadable, report.summary.unreadable);
                }
                ui.spacer();
                let manifest_bytes: u64 = report
                    .rows
                    .iter()
                    .filter_map(|row| row.recorded.as_ref())
                    .map(|entry| entry.size)
                    .sum();
                ui.text(format!("{} in the manifest", format_bytes(manifest_bytes)))
                    .text_sm()
                    .muted();
            });

            let mut rebuild = false;
            ui.row().w_fill().gap(10).items_center().children(|ui| {
                let mut filter = Some(self.verify.filter);
                let changed = ui
                    .toggle_group(&mut filter)
                    .outline()
                    .aria_label("Filter by status")
                    .children(|group| {
                        group.item(Filter::All, "All");
                        group.item(Filter::Problems, "Problems");
                        group.item(Filter::Status(Status::Ok), "OK");
                        group.item(Filter::Status(Status::Modified), "Modified");
                        group.item(Filter::Status(Status::New), "New");
                        group.item(Filter::Status(Status::Missing), "Missing");
                        if report.summary.unreadable > 0 {
                            group.item(Filter::Status(Status::Unreadable), "Unreadable");
                        }
                    });
                if changed {
                    let next = filter.unwrap_or(Filter::All);
                    if next != self.verify.filter {
                        self.verify.filter = next;
                        rebuild = true;
                    }
                }
                ui.spacer();
                let search = ui
                    .text_input(&mut self.verify.search)
                    .placeholder("Filter by path…")
                    .icon(IconName::Search)
                    .clearable()
                    .aria_label("Filter by path")
                    .w(220)
                    .response();
                if search.changed() {
                    rebuild = true;
                }
            });
            if rebuild {
                self.rebuild_view();
            }

            ui.row()
                .w_fill()
                .h_fill()
                .gap(14)
                .items_stretch()
                .children(|ui| {
                    ui.container(
                        Style::column()
                            .w_fill()
                            .h_fill()
                            .min_w(380)
                            .bg(t.surface)
                            .border(1, t.border)
                            .rounded(t.radius_lg)
                            .overflow_hidden(),
                    )
                    .children(|ui| {
                        if self.verify.view.is_empty() {
                            let empty_manifest = report.rows.is_empty();
                            ui.column().fill().center().gap(8).children(|ui| {
                                ui.icon(if empty_manifest {
                                    IconName::FolderOpen
                                } else {
                                    IconName::Search
                                })
                                .size(28)
                                .text_color(t.muted_foreground);
                                if empty_manifest {
                                    ui.text("This folder has no files.").font_medium();
                                    ui.text("The manifest records no files, so there is nothing to compare.")
                                        .text_sm()
                                        .muted();
                                } else {
                                    ui.text(if self.verify.search.trim().is_empty() {
                                        "No files match this filter."
                                    } else {
                                        "No files match your search."
                                    })
                                    .font_medium();
                                    ui.text("Try another status, or clear the search.")
                                        .text_sm()
                                        .muted();
                                    if ui.button("Show all files").outline().clicked() {
                                        action = Some(ResultAction::ClearFilters);
                                    }
                                }
                            });
                        } else {
                            let columns = [
                                TableColumn::new("Status").w(122).sortable(),
                                TableColumn::new("Path").w_fill().sortable(),
                                TableColumn::new("Size").w(92).align(Align::End).sortable(),
                            ];
                            let mut selected_index =
                                self.verify.selected.as_ref().and_then(|path| {
                                    self.verify
                                        .view
                                        .iter()
                                        .position(|&index| report.rows[index].path == *path)
                                });
                            let before_sort = self.verify.sort;
                            let view = &self.verify.view;
                            let table = ui
                                .table(&columns, view.len())
                                .h_fill()
                                .row_height(42)
                                .selected(&mut selected_index)
                                .sort(&mut self.verify.sort)
                                .show(|row, i| {
                                    let item = &report.rows[view[i]];
                                    row.cell(|ui| status_pill(ui, item.status));
                                    row.cell(|ui| {
                                        ui.column().gap(1).children(|ui| {
                                            ui.text(&item.path).mono().truncate();
                                            ui.text(row_reason(item, report.verify_mode))
                                                .text_sm()
                                                .muted();
                                        });
                                    });
                                    row.cell(|ui| {
                                        let color = if item.status == Status::Missing {
                                            t.muted_foreground
                                        } else {
                                            t.foreground
                                        };
                                        ui.text(size_label(item)).mono().text_color(color);
                                    });
                                });
                            if table.changed() {
                                self.verify.selected = selected_index
                                    .map(|index| report.rows[self.verify.view[index]].path.clone());
                            }
                            if self.verify.sort != before_sort {
                                self.rebuild_view();
                            }
                        }
                    });

                    ui.container(
                        Style::column()
                            .w(340)
                            .h_fill()
                            .bg(t.surface)
                            .border(1, t.border)
                            .rounded(t.radius_lg)
                            .overflow_hidden(),
                    )
                    .children(|ui| {
                        self.inspector(ui, &report);
                    });
                });
        });

        match action {
            Some(ResultAction::Copy) => {
                ui.copy_text(summary_text(&report));
                self.toast = Some(PendingToast::success("Summary copied to the clipboard"));
            }
            Some(ResultAction::SaveReport) => {
                let directory = parent_dir(&report.root);
                let dialog = FileDialog::save_file()
                    .title("Save verification report")
                    .file_name(default_report_name(&report.root))
                    .directory(directory)
                    .filter("Text report", &["txt"]);
                ui.show_file_dialog("report_save", dialog);
            }
            Some(ResultAction::VerifyAgain) => self.begin_verify(ui.waker()),
            Some(ResultAction::EditInputs) => {
                self.verify.result = None;
                self.verify.view.clear();
                self.verify.selected = None;
                self.verify.filter = Filter::All;
                self.verify.search.clear();
                self.verify.sort = None;
                self.verify.error = None;
            }
            Some(ResultAction::ClearFilters) => {
                self.verify.filter = Filter::All;
                self.verify.search.clear();
                self.rebuild_view();
            }
            None => {}
        }
    }

    fn inspector(&mut self, ui: &mut Ui<'_>, report: &Report) {
        let t = ui.theme();
        let row = self
            .verify
            .selected
            .as_ref()
            .and_then(|path| report.rows.iter().find(|row| row.path == *path));
        let Some(row) = row else {
            ui.column().fill().center().gap(8).p(20).children(|ui| {
                ui.icon(IconName::FileText)
                    .size(28)
                    .text_color(t.muted_foreground);
                ui.text("Select a file").font_medium();
                ui.text("Recorded and current values appear here.")
                    .text_sm()
                    .muted();
            });
            return;
        };
        let recorded = row.recorded.as_ref();
        let current = row.current.as_ref();
        let current_sha_none = if row.status == Status::New {
            "not computed (new file)"
        } else if current
            .zip(recorded)
            .is_some_and(|(now, then)| now.size != then.size)
        {
            "not computed (size differs)"
        } else if row.status == Status::Unreadable {
            "not available (unreadable)"
        } else {
            "not available"
        };
        let recorded_sha_none = if report.manifest_mode == Mode::Fast {
            "not recorded (fast manifest)"
        } else {
            "not available"
        };
        ui.scroll().fill().p(16).gap(10).children(|ui| {
            ui.row().w_fill().gap(6).items_center().children(|ui| {
                ui.text("File details").text_sm().font_semibold().muted();
                ui.spacer();
                if ui
                    .button("Copy path")
                    .ghost()
                    .small()
                    .icon(IconName::Copy)
                    .clicked()
                {
                    ui.copy_text(&row.path);
                    self.toast = Some(PendingToast::success("Path copied"));
                }
            });
            ui.text(&row.path).mono().font_medium().selectable();
            ui.row().gap(8).items_center().children(|ui| {
                status_pill(ui, row.status);
                ui.text(row_reason(row, report.verify_mode))
                    .text_sm()
                    .text_color(status_color(&t, row.status));
            });
            if let Some(note) = &row.note {
                ui.alert(note.clone()).warning();
            }
            ui.separator();
            facts_block(
                ui,
                "Recorded",
                recorded,
                "Not in the manifest",
                current,
                report.verify_mode,
                recorded_sha_none,
            );
            ui.separator();
            facts_block(
                ui,
                "Current",
                current,
                "Not in the folder",
                recorded,
                report.verify_mode,
                current_sha_none,
            );
            ui.separator();
            ui.text(match report.verify_mode {
                Mode::Full => "Full check compares size and SHA-256. Modification time is not used.",
                Mode::Fast => "Fast check compares size and modification time only. It is a heuristic, not proof.",
            })
            .text_sm()
            .muted();
        });
    }

    // --- Background job view --------------------------------------------------------------------

    fn job_view(&mut self, ui: &mut Ui<'_>) {
        let Some(job) = self.job.as_ref() else {
            return;
        };
        let is_record = job.kind == JobKind::Record;
        let t = ui.theme();
        let (headline, detail, fraction, speed_line, eta_line) = job_progress_lines(job);
        let mut cancel_clicked = false;
        let cancelling = job.cancelling;
        let committing = job.commit_started.load(Ordering::SeqCst);
        let elapsed = job.started.elapsed();
        ui.scroll().fill().p(32).children(|ui| {
            ui.column()
                .w_fill()
                .max_w(820)
                .gap(18)
                .children(|ui| {
                    screen_heading(
                        ui,
                        if is_record {
                            "Recording manifest"
                        } else {
                            "Verifying folder"
                        },
                        if is_record {
                            "Reading the folder and building its snapshot. Nothing is saved until the run completes."
                        } else {
                            "Comparing the folder with the manifest. Source files are only read."
                        },
                    );
                    ui.column()
                        .w_fill()
                        .p(20)
                        .gap(14)
                        .bg(t.surface)
                        .border(1, t.border)
                        .rounded(t.radius_lg)
                        .children(|ui| {
                            ui.row().w_fill().gap(10).items_center().children(|ui| {
                                ui.spinner().size(18);
                                ui.text(headline).font_semibold().text_size(16.0);
                                ui.spacer();
                                ui.text(format!("{} elapsed", format_duration(elapsed)))
                                    .text_sm()
                                    .muted();
                            });
                            ui.progress(fraction);
                            ui.text(detail).text_sm().muted();
                            if !speed_line.is_empty() || !eta_line.is_empty() {
                                ui.row().w_fill().gap(16).children(|ui| {
                                    if !speed_line.is_empty() {
                                        ui.text(speed_line).mono().text_sm();
                                    }
                                    if !eta_line.is_empty() {
                                        ui.text(eta_line).text_sm().muted();
                                    }
                                });
                            }
                            ui.separator();
                            ui.row().w_fill().gap(10).items_center().children(|ui| {
                                if ui
                                    .button(if committing {
                                        "Finishing up…"
                                    } else if cancelling {
                                        "Cancelling…"
                                    } else {
                                        "Cancel"
                                    })
                                    .outline()
                                    .disabled(cancelling || committing)
                                    .clicked()
                                {
                                    cancel_clicked = true;
                                }
                                ui.text(if committing {
                                    "The manifest is being written safely. Cancel is no longer available."
                                } else {
                                    "You can keep using the window. Cancelling leaves every file untouched."
                                })
                                .text_sm()
                                .muted();
                            });
                        });
                });
        });
        if cancel_clicked && let Some(job) = self.job.as_mut() {
            job.cancelling = true;
            job.cancel.store(true, Ordering::Relaxed);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Small widgets and formatting helpers
// ---------------------------------------------------------------------------------------------

fn brand(ui: &mut Ui<'_>, rail: &Theme) {
    ui.row().gap(10).items_center().children(|ui| {
        ui.row().gap(3).items_end().h(26).children(|ui| {
            for (height, alpha) in [(10.0, 0.45), (24.0, 1.0), (16.0, 0.70), (21.0, 0.90)] {
                ui.container(
                    Style::row()
                        .w(4)
                        .h(height)
                        .rounded(2)
                        .bg(rail.accent.alpha(alpha)),
                )
                .children(|_| {});
            }
        });
        ui.column().gap(1).children(|ui| {
            ui.text("SeqFolder Diff")
                .font_semibold()
                .text_size(15.0)
                .text_color(rail.foreground);
            ui.text("data handoff integrity")
                .text_sm()
                .text_color(rail.muted_foreground);
        });
    });
}

fn screen_heading(ui: &mut Ui<'_>, title: &str, subtitle: &str) {
    let t = ui.theme();
    ui.column().gap(6).children(|ui| {
        ui.title(title)
            .font_semibold()
            .text_size(t.font_size_title + 4.0);
        ui.text(subtitle).muted().text_size(t.font_size + 1.0);
    });
}

fn field_label(ui: &mut Ui<'_>, text: &str) {
    ui.text(text).text_sm().font_semibold().muted();
}

fn stat(ui: &mut Ui<'_>, label: &str, value: &str) {
    ui.column().gap(2).children(|ui| {
        ui.text(label).text_sm().muted();
        ui.text(value).font_medium();
    });
}

fn manifest_card(ui: &mut Ui<'_>, loaded: &LoadedManifest) {
    let t = ui.theme();
    let manifest = &loaded.manifest;
    ui.column()
        .w_fill()
        .p(14)
        .gap(5)
        .bg(t.surface)
        .border(1, t.border)
        .rounded(t.radius_lg)
        .children(|ui| {
            ui.row().w_fill().gap(8).items_center().children(|ui| {
                ui.icon(IconName::FileJson).size(16).text_color(t.accent);
                ui.text("Manifest loaded").font_semibold();
                ui.spacer();
                let badge = ui.badge(match manifest.mode {
                    Mode::Full => "Full · SHA-256",
                    Mode::Fast => "Fast · metadata only",
                });
                match manifest.mode {
                    Mode::Full => {
                        let _ = badge.success();
                    }
                    Mode::Fast => {
                        let _ = badge.warning();
                    }
                }
            });
            ui.text(format!(
                "{} files · {} · recorded {}",
                format_count(manifest.entries.len()),
                format_bytes(manifest.total_bytes()),
                manifest.created_at
            ))
            .text_sm()
            .muted();
        });
}

fn how_it_works(ui: &mut Ui<'_>) {
    ui.separator();
    ui.column().gap(8).children(|ui| {
        ui.text("How it works").text_sm().font_semibold().muted();
        ui.row().w_fill().gap(20).children(|ui| {
            step(
                ui,
                "1",
                "Record",
                "Save a manifest with sizes, times and, in full mode, SHA-256 hashes.",
            );
            step(
                ui,
                "2",
                "Verify",
                "Check any copy against it: every file gets a status.",
            );
            step(
                ui,
                "3",
                "Report",
                "Copy a summary or save a text report for your records.",
            );
        });
    });
}

fn step(ui: &mut Ui<'_>, number: &str, title: &str, description: &str) {
    let t = ui.theme();
    ui.column().w_fill().gap(3).children(|ui| {
        ui.row().gap(6).items_center().children(|ui| {
            ui.text(number)
                .text_sm()
                .font_semibold()
                .text_color(t.accent);
            ui.text(title).font_semibold();
        });
        ui.text(description).text_sm().muted();
    });
}

fn status_guide(ui: &mut Ui<'_>) {
    ui.separator();
    ui.column().gap(8).children(|ui| {
        ui.text("What the statuses mean")
            .text_sm()
            .font_semibold()
            .muted();
        ui.flow().gap_x(18).gap_y(8).children(|ui| {
            for (status, description) in [
                (Status::Ok, "checked properties match"),
                (Status::Modified, "size, time or content differs"),
                (Status::New, "not in the manifest"),
                (Status::Missing, "not in the folder"),
                (Status::Unreadable, "exists, but could not be read"),
            ] {
                ui.row().gap(6).items_center().children(|ui| {
                    status_pill(ui, status);
                    ui.text(description).text_sm().muted();
                });
            }
        });
    });
}

fn mode_card(
    ui: &mut Ui<'_>,
    current: &mut Mode,
    value: Mode,
    title: &str,
    description: &str,
    badge: Option<(&str, Tone)>,
    enabled: bool,
) -> bool {
    let t = ui.theme();
    let selected = *current == value;
    let before = *current;
    let bg = if selected {
        t.accent.alpha(if t.is_dark() { 0.10 } else { 0.06 })
    } else {
        t.surface
    };
    let border = if selected { t.accent } else { t.border };
    let (_, card) = ui
        .column()
        .w_fill()
        .p(14)
        .gap(6)
        .rounded(t.radius_lg)
        .bg(bg)
        .border(1, border)
        .disabled(!enabled)
        .hover(move |style| {
            if selected || !enabled {
                style
            } else {
                style.border(1, t.border_strong)
            }
        })
        .children_with_response(|ui| {
            ui.row().w_fill().gap(8).items_center().children(|ui| {
                ui.radio(current, value, title);
                if let Some((text, tone)) = badge {
                    let _ = ui.badge(text).tone(tone);
                }
            });
            ui.text(description).text_sm().muted();
        });
    if enabled && card.hovered() {
        ui.set_cursor(CursorIcon::Pointer);
    }
    if enabled && card.clicked() && *current != value {
        *current = value;
    }
    *current != before
}

fn result_badge(ui: &mut Ui<'_>, summary: &Summary) {
    let t = ui.theme();
    let (icon, text, color) = if summary.problems() == 0 {
        (IconName::Check, "All clear".to_owned(), t.success)
    } else {
        let problems = summary.problems();
        (
            IconName::Warning,
            format!(
                "{problems} {}",
                if problems == 1 { "problem" } else { "problems" }
            ),
            t.danger,
        )
    };
    ui.row()
        .gap(5)
        .px(8)
        .py(2)
        .items_center()
        .rounded_full()
        .bg(color.alpha(if t.is_dark() { 0.18 } else { 0.12 }))
        .children(|ui| {
            ui.icon(icon).size(13).text_color(color);
            ui.text(text).text_sm().font_semibold().text_color(color);
        });
}

fn status_color(t: &Theme, status: Status) -> Color {
    match status {
        Status::Ok => t.success,
        Status::Modified => t.warning,
        Status::New => {
            if t.is_dark() {
                Color::hex(0x7FB2FF)
            } else {
                Color::hex(0x245EB5)
            }
        }
        Status::Missing => t.danger,
        Status::Unreadable => {
            if t.is_dark() {
                Color::hex(0xC4A9F2)
            } else {
                Color::hex(0x6747A8)
            }
        }
    }
}

fn status_icon(status: Status) -> IconName {
    match status {
        Status::Ok => IconName::Check,
        Status::Modified => IconName::Warning,
        Status::New => IconName::Plus,
        Status::Missing => IconName::MinusCircle,
        Status::Unreadable => IconName::EyeOff,
    }
}

fn status_pill(ui: &mut Ui<'_>, status: Status) {
    let t = ui.theme();
    let color = status_color(&t, status);
    ui.row()
        .px(7)
        .py(2)
        .gap(4)
        .items_center()
        .rounded_full()
        .bg(color.alpha(if t.is_dark() { 0.16 } else { 0.11 }))
        .children(|ui| {
            ui.icon(status_icon(status)).size(12).text_color(color);
            ui.text(status.label())
                .text_sm()
                .font_semibold()
                .text_color(color);
        });
}

fn status_strip(ui: &mut Ui<'_>, summary: &Summary) {
    if summary.total() == 0 {
        return;
    }
    let t = ui.theme();
    let parts = [
        (summary.ok, Status::Ok),
        (summary.modified, Status::Modified),
        (summary.new, Status::New),
        (summary.missing, Status::Missing),
        (summary.unreadable, Status::Unreadable),
    ];
    ui.row().w_fill().h(8).gap(2).children(|ui| {
        for (count, status) in parts {
            if count == 0 {
                continue;
            }
            ui.container(
                Style::row()
                    .h(8)
                    .w(Sizing::Grow(count as f32))
                    .bg(status_color(&t, status))
                    .rounded(4.0),
            )
            .children(|_| {});
        }
    });
}

fn status_legend(ui: &mut Ui<'_>, status: Status, count: usize) {
    let t = ui.theme();
    let color = status_color(&t, status);
    ui.row().gap(5).items_center().children(|ui| {
        ui.icon(status_icon(status)).size(12).text_color(color);
        ui.text(format!("{count} {}", status.label()))
            .text_sm()
            .font_medium()
            .text_color(color);
    });
}

fn summary_sentence(report: &Report) -> String {
    let summary = &report.summary;
    let total = summary.total();
    let mode = if report.hashes_checked {
        "full check · SHA-256 hashes checked"
    } else {
        "fast check · metadata only — heuristic, hashes were NOT checked"
    };
    if summary.problems() == 0 {
        format!("All {} files match · {mode}", format_count(total))
    } else {
        format!(
            "{} of {} files match · {mode}",
            format_count(summary.ok),
            format_count(total)
        )
    }
}

/// A short, plain-language reason for the row's status, shown under the path in the table and
/// in the details inspector.
fn row_reason(row: &Row, verify_mode: Mode) -> String {
    match row.status {
        Status::Ok => match verify_mode {
            Mode::Full => "SHA-256 matches".to_owned(),
            Mode::Fast => "size and modified time match".to_owned(),
        },
        Status::New => "not in the manifest".to_owned(),
        Status::Missing => "not in the folder".to_owned(),
        Status::Unreadable => "could not be read".to_owned(),
        Status::Modified => {
            if let Some(note) = &row.note {
                return note.clone();
            }
            let (Some(recorded), Some(current)) = (row.recorded.as_ref(), row.current.as_ref())
            else {
                return "recorded values differ".to_owned();
            };
            let mut parts: Vec<&str> = Vec::new();
            if recorded.size != current.size {
                parts.push("size differs");
            }
            match verify_mode {
                Mode::Full => {
                    if recorded.size == current.size
                        && match (recorded.sha256.as_deref(), current.sha256.as_deref()) {
                            (Some(before), Some(after)) => !before.eq_ignore_ascii_case(after),
                            _ => false,
                        }
                    {
                        parts.push("content differs");
                    }
                }
                Mode::Fast => {
                    if recorded.mtime_ns != current.mtime_ns {
                        parts.push("modified time differs");
                    }
                }
            }
            if parts.is_empty() {
                "recorded values differ".to_owned()
            } else {
                parts.join("; ")
            }
        }
    }
}

fn size_label(row: &Row) -> String {
    match row.current.as_ref().or(row.recorded.as_ref()) {
        Some(entry) => format_bytes(entry.size),
        None => "—".to_owned(),
    }
}

fn row_size(row: &Row) -> u64 {
    row.current
        .as_ref()
        .or(row.recorded.as_ref())
        .map_or(0, |entry| entry.size)
}

fn fact_line(ui: &mut Ui<'_>, label: &str, value: String, changed: bool) {
    let t = ui.theme();
    ui.row().w_fill().gap(8).items_start().children(|ui| {
        ui.text(label).text_sm().muted().w(62);
        ui.text(value)
            .mono()
            .text_size(11.5)
            .text_color(if changed { t.warning } else { t.foreground })
            .selectable();
    });
}

fn facts_block(
    ui: &mut Ui<'_>,
    heading: &str,
    entry: Option<&seqfolder_diff::core::types::FileEntry>,
    absent: &str,
    other: Option<&seqfolder_diff::core::types::FileEntry>,
    verify_mode: Mode,
    sha_none: &str,
) {
    ui.column().w_fill().gap(5).children(|ui| {
        ui.text(heading).text_sm().font_semibold().muted();
        let Some(entry) = entry else {
            ui.text(absent).text_sm().muted();
            return;
        };
        let changed_size = other.is_some_and(|other| other.size != entry.size);
        let changed_mtime = verify_mode == Mode::Fast
            && other.is_some_and(|other| other.mtime_ns != entry.mtime_ns);
        let changed_sha = verify_mode == Mode::Full
            && match (
                entry.sha256.as_deref(),
                other.and_then(|other| other.sha256.as_deref()),
            ) {
                (Some(here), Some(there)) => !here.eq_ignore_ascii_case(there),
                _ => false,
            };
        fact_line(ui, "Size", format_bytes(entry.size), changed_size);
        fact_line(
            ui,
            "Modified",
            time::format_utc(entry.mtime_ns),
            changed_mtime,
        );
        match entry.sha256.as_deref() {
            Some(hash) => {
                let wrapped = if hash.len() == 64 {
                    let mut chunks = Vec::new();
                    for chunk in hash.as_bytes().chunks(24) {
                        chunks.push(std::str::from_utf8(chunk).unwrap_or(""));
                    }
                    chunks.join("\n")
                } else {
                    hash.to_owned()
                };
                fact_line(ui, "SHA-256", wrapped, changed_sha);
            }
            None => fact_line(ui, "SHA-256", sha_none.to_owned(), false),
        }
    });
}

fn job_progress_lines(job: &ActiveJob) -> (String, String, Option<f64>, String, String) {
    if job.commit_started.load(Ordering::SeqCst) {
        return (
            "Finishing up…".to_owned(),
            "The manifest is being written safely. This takes a moment.".to_owned(),
            None,
            String::new(),
            String::new(),
        );
    }
    if job.cancelling {
        return (
            "Cancelling…".to_owned(),
            "Finishing the current read and stopping. Nothing will be written.".to_owned(),
            None,
            String::new(),
            String::new(),
        );
    }
    match &job.hashing {
        None => (
            "Scanning the folder…".to_owned(),
            if job.scanned > 0 {
                format!("{} files found so far", format_count(job.scanned))
            } else {
                "Looking for files.".to_owned()
            },
            None,
            String::new(),
            String::new(),
        ),
        Some(hashing) => {
            let fraction = if hashing.total_bytes == 0 {
                Some(1.0)
            } else {
                Some((hashing.bytes_done as f64 / hashing.total_bytes as f64).min(1.0))
            };
            let finishing = hashing.total_files == 0 || hashing.files_done >= hashing.total_files;
            let headline = if finishing {
                "Finishing up…".to_owned()
            } else {
                "Hashing files…".to_owned()
            };
            let detail = format!(
                "{} of {} files · {} of {}",
                format_count(hashing.files_done),
                format_count(hashing.total_files),
                format_bytes(hashing.bytes_done),
                format_bytes(hashing.total_bytes),
            );
            let (speed_line, eta_line) = match job.hash_started {
                Some(started) if started.elapsed().as_secs_f64() > 0.05 => {
                    let elapsed = started.elapsed().as_secs_f64();
                    let speed = hashing.bytes_done as f64 / elapsed;
                    if speed > 1.0 {
                        let remaining = hashing.total_bytes.saturating_sub(hashing.bytes_done);
                        let eta = remaining as f64 / speed;
                        (
                            format!("{} /s", format_bytes(speed as u64)),
                            if finishing {
                                String::new()
                            } else {
                                format!(
                                    "about {} left (estimate)",
                                    format_duration(Duration::from_secs_f64(eta))
                                )
                            },
                        )
                    } else {
                        ("Estimating speed…".to_owned(), String::new())
                    }
                }
                _ => ("Estimating speed…".to_owned(), String::new()),
            };
            (headline, detail, fraction, speed_line, eta_line)
        }
    }
}

fn format_count(count: usize) -> String {
    let digits = count.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn format_duration(duration: Duration) -> String {
    let seconds = duration.as_secs();
    if seconds < 1 {
        "less than a second".to_owned()
    } else if seconds < 60 {
        format!("{seconds} s")
    } else if seconds < 3600 {
        format!("{} min {} s", seconds / 60, seconds % 60)
    } else {
        format!("{} h {} min", seconds / 3600, seconds % 3600 / 60)
    }
}

fn parent_dir(root: &Path) -> PathBuf {
    root.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| root.to_path_buf())
}

fn destination_exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

// ---------------------------------------------------------------------------------------------
// Tests: headless UI checks and visual review screens
// ---------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use cpui::accesskit::Role;
    use cpui::{Context, Key, Offscreen};
    use seqfolder_diff::core::types::FileEntry;

    fn harness(theme: Theme) -> (Context, Offscreen, SeqFolderApp) {
        let ctx = Context::new(Theme {
            motion: 0.0,
            ..theme
        });
        let target = Offscreen::with_fonts(1180.0, 780.0, 1.0, &app_fonts()).unwrap();
        (ctx, target, SeqFolderApp::default())
    }

    fn find(ctx: &Context, label: &str) -> Option<(f32, f32)> {
        ctx.accessibility().nodes.iter().find_map(|(_, node)| {
            if node.label() == Some(label) {
                let bounds = node.bounds()?;
                Some((
                    ((bounds.x0 + bounds.x1) / 2.0) as f32,
                    ((bounds.y0 + bounds.y1) / 2.0) as f32,
                ))
            } else {
                None
            }
        })
    }

    fn labels(ctx: &Context) -> Vec<String> {
        ctx.accessibility()
            .nodes
            .iter()
            .filter_map(|(_, node)| node.label().map(str::to_owned))
            .collect()
    }

    fn find_role(ctx: &Context, label: &str, role: Role) -> Option<(f32, f32)> {
        ctx.accessibility().nodes.iter().find_map(|(_, node)| {
            if node.label() == Some(label) && node.role() == role {
                let bounds = node.bounds()?;
                Some((
                    ((bounds.x0 + bounds.x1) / 2.0) as f32,
                    ((bounds.y0 + bounds.y1) / 2.0) as f32,
                ))
            } else {
                None
            }
        })
    }

    fn click_point(
        ctx: &mut Context,
        target: &mut Offscreen,
        app: &mut SeqFolderApp,
        point: (f32, f32),
    ) -> cpui::FrameOutput {
        ctx.input.pointer = Some(point);
        ctx.input.pressed = true;
        ctx.input.down = true;
        ctx.frame(target, app);
        ctx.input.released = true;
        ctx.input.down = false;
        let output = ctx.frame(target, app);
        ctx.input.pointer = None;
        ctx.frame(target, app);
        output
    }

    fn click(
        ctx: &mut Context,
        target: &mut Offscreen,
        app: &mut SeqFolderApp,
        label: &str,
    ) -> cpui::FrameOutput {
        let point = find(ctx, label).unwrap_or_else(|| {
            panic!(
                "no accessible node labelled {label:?}; have: {}",
                labels(ctx).join(" | ")
            )
        });
        click_point(ctx, target, app, point)
    }

    fn click_role(
        ctx: &mut Context,
        target: &mut Offscreen,
        app: &mut SeqFolderApp,
        label: &str,
        role: Role,
    ) -> cpui::FrameOutput {
        let point = find_role(ctx, label, role).unwrap_or_else(|| {
            panic!(
                "no accessible {role:?} labelled {label:?}; have: {}",
                labels(ctx).join(" | ")
            )
        });
        click_point(ctx, target, app, point)
    }

    fn wait_for_job(ctx: &mut Context, target: &mut Offscreen, app: &mut SeqFolderApp) {
        for _ in 0..600 {
            if app.job.is_none() {
                break;
            }
            std::thread::sleep(Duration::from_millis(15));
            ctx.frame(target, app);
        }
        assert!(
            app.job.is_none(),
            "the background job did not finish in time"
        );
        ctx.frame(target, app);
    }

    fn wait_for_manifest_load(ctx: &mut Context, target: &mut Offscreen, app: &mut SeqFolderApp) {
        for _ in 0..600 {
            if app.verify.manifest_load.is_none() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
            ctx.frame(target, app);
        }
        assert!(
            app.verify.manifest_load.is_none(),
            "the manifest load did not finish in time"
        );
        ctx.frame(target, app);
    }

    fn wait_for_report_save(ctx: &mut Context, target: &mut Offscreen, app: &mut SeqFolderApp) {
        for _ in 0..600 {
            if app.report_save.is_none() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
            ctx.frame(target, app);
        }
        assert!(
            app.report_save.is_none(),
            "the report save did not finish in time"
        );
        ctx.frame(target, app);
    }

    fn save_png(target: &Offscreen, path: &Path) {
        let snapshot = target.snapshot();
        let mut rgba = Vec::with_capacity(snapshot.pixels.len() * 4);
        for pixel in &snapshot.pixels {
            rgba.push((pixel >> 16) as u8);
            rgba.push((pixel >> 8) as u8);
            rgba.push(*pixel as u8);
            rgba.push((pixel >> 24) as u8);
        }
        let png = cpui_render::png::encode(snapshot.width, snapshot.height, &rgba);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, png).unwrap();
    }

    fn screens_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("target/screens")
    }

    fn sample_report() -> Report {
        let digest_a = "b5e3a387cbd4747f4b989ea3650566943182381dd59f5465d5938becaef77765";
        let digest_b = "77a5d25ecbec31bd9dfae221a69917aee4aad42a0f81198479146249faf9ef83";
        let digest_c = "ccc2c2fe81ed18a4c0da230e121814573f3ea30c3a9b9448333997f73cd14885";
        let digest_d = "92cbe4bdf30fd88993425a8bbbd24f5c563dbc43b3f6a22a7ec6360868ff2026";
        let digest_e = "95471ea67844ac0b028d205439eb76cbf7b3da44e8096ff3988719bade01f2df";
        let mk = |path: &str, size: u64, mtime_ns: i64, sha: Option<&str>| FileEntry {
            path: path.to_owned(),
            size,
            mtime_ns,
            sha256: sha.map(str::to_owned),
        };
        let rows = vec![
            Row {
                path: "reads/sample_R1.fastq.gz".into(),
                status: Status::Modified,
                recorded: Some(mk(
                    "reads/sample_R1.fastq.gz",
                    1_048_576,
                    1_797_419_645_000_000_000,
                    Some(digest_a),
                )),
                current: Some(mk(
                    "reads/sample_R1.fastq.gz",
                    1_048_576,
                    1_797_420_000_000_000_000,
                    Some(digest_b),
                )),
                note: None,
            },
            Row {
                path: "reads/sample_R3.fastq.gz".into(),
                status: Status::New,
                recorded: None,
                current: Some(mk(
                    "reads/sample_R3.fastq.gz",
                    512_000,
                    1_797_420_000_000_000_000,
                    None,
                )),
                note: None,
            },
            Row {
                path: "reads/sample_R2.fastq.gz".into(),
                status: Status::Missing,
                recorded: Some(mk(
                    "reads/sample_R2.fastq.gz",
                    900_000,
                    1_797_419_645_000_000_000,
                    Some(digest_c),
                )),
                current: None,
                note: None,
            },
            Row {
                path: "reads/sample_R4.fastq.gz".into(),
                status: Status::Unreadable,
                recorded: Some(mk(
                    "reads/sample_R4.fastq.gz",
                    700_000,
                    1_797_419_645_000_000_000,
                    Some(digest_d),
                )),
                current: Some(mk(
                    "reads/sample_R4.fastq.gz",
                    700_000,
                    1_797_419_645_000_000_000,
                    None,
                )),
                note: Some(
                    "cannot open reads/sample_R4.fastq.gz: Permission denied (os error 13)".into(),
                ),
            },
            Row {
                path: "run_info.txt".into(),
                status: Status::Ok,
                recorded: Some(mk(
                    "run_info.txt",
                    320,
                    1_797_419_645_000_000_000,
                    Some(digest_e),
                )),
                current: Some(mk(
                    "run_info.txt",
                    320,
                    1_797_419_645_000_000_000,
                    Some(digest_e),
                )),
                note: None,
            },
            Row {
                path: "sub/notes.txt".into(),
                status: Status::Ok,
                recorded: Some(mk(
                    "sub/notes.txt",
                    1200,
                    1_797_419_645_000_000_000,
                    Some(digest_c),
                )),
                current: Some(mk(
                    "sub/notes.txt",
                    1200,
                    1_797_419_645_000_000_000,
                    Some(digest_c),
                )),
                note: None,
            },
        ];
        let summary = Summary::from_rows(&rows);
        Report {
            root: PathBuf::from("/Users/vitaly/data/run-042"),
            manifest_path: PathBuf::from("/Users/vitaly/data/run-042.seqfolder.json"),
            manifest_created_at: "2026-12-16T11:14:05Z".into(),
            manifest_mode: Mode::Full,
            verify_mode: Mode::Full,
            generated_at: "2026-12-16 11:28:40 UTC".into(),
            rows,
            summary,
            skipped_symlinks: 1,
            skipped_special: 0,
            hashes_checked: true,
        }
    }

    fn type_text(
        ctx: &mut Context,
        target: &mut Offscreen,
        app: &mut SeqFolderApp,
        label: &str,
        text: &str,
    ) {
        click(ctx, target, app, label);
        ctx.input.text.push_str(text);
        ctx.frame(target, app);
        ctx.frame(target, app);
    }

    fn replace_text(
        ctx: &mut Context,
        target: &mut Offscreen,
        app: &mut SeqFolderApp,
        label: &str,
        text: &str,
    ) {
        click(ctx, target, app, label);
        ctx.input.push_key(Key::SelectAll);
        ctx.input.text.push_str(text);
        ctx.frame(target, app);
        ctx.frame(target, app);
    }

    fn respond_file_dialog(
        ctx: &mut Context,
        target: &mut Offscreen,
        app: &mut SeqFolderApp,
        out: cpui::FrameOutput,
        paths: Vec<PathBuf>,
    ) {
        let (id, _dialog) = out
            .file_dialog
            .expect("the app should have requested a system file dialog");
        ctx.input.file_dialog = Some((id, paths));
        ctx.frame(target, app);
        ctx.frame(target, app);
    }

    #[test]
    fn full_ui_flow_records_verifies_and_reports() {
        let dir = tempfile::TempDir::new().unwrap();
        let root = dir.path().join("run-042");
        fs::create_dir_all(root.join("reads")).unwrap();
        fs::write(root.join("reads/sample_R1.fastq"), b"ACGTACGTAC").unwrap();
        fs::write(root.join("reads/sample_R2.fastq"), b"TTTTGGGGCC").unwrap();
        fs::write(
            root.join("run_info.txt"),
            b"instrument=novaseq
",
        )
        .unwrap();
        let manifest_path = dir.path().join("run-042.seqfolder.json");
        let report_path = dir.path().join("run-042.seqfolder-report.txt");

        let (mut ctx, mut target, mut app) = harness(theme::light());
        ctx.frame(&mut target, &mut app);

        // Type the folder path into the real text input and check the state.
        type_text(
            &mut ctx,
            &mut target,
            &mut app,
            "Folder path",
            &root.display().to_string(),
        );
        assert_eq!(app.record.folder_text, root.display().to_string());

        // Create the manifest: the app opens a save dialog; answer it with our path.
        let out = click(&mut ctx, &mut target, &mut app, "Create manifest…");
        respond_file_dialog(
            &mut ctx,
            &mut target,
            &mut app,
            out,
            vec![manifest_path.clone()],
        );
        wait_for_job(&mut ctx, &mut target, &mut app);
        assert!(app.record.saved.is_some(), "the manifest should be saved");
        assert!(manifest_path.exists(), "the manifest file should exist");
        assert!(labels(&ctx).iter().any(|l| l == "Manifest saved"));

        // Verify this folder: it pre-fills folder, manifest and mode.
        click(&mut ctx, &mut target, &mut app, "Verify this folder");
        assert_eq!(app.screen, Screen::Verify);
        assert!(app.verify.loaded.is_some());
        ctx.frame(&mut target, &mut app);
        click_role(
            &mut ctx,
            &mut target,
            &mut app,
            "Verify folder",
            Role::Button,
        );
        wait_for_job(&mut ctx, &mut target, &mut app);
        let report = app.verify.result.clone().expect("a report after verifying");
        assert_eq!(report.summary.ok, 3);
        assert_eq!(report.summary.problems(), 0);
        assert!(report.hashes_checked);
        let all_labels = labels(&ctx);
        assert!(
            all_labels.iter().any(|l| l == "Copy matches the manifest"),
            "labels: {all_labels:?}"
        );

        // Change one file (same size), add one, remove one.
        fs::write(root.join("reads/sample_R1.fastq"), b"ACGTACGTAG").unwrap();
        fs::write(root.join("reads/sample_R3.fastq"), b"GGGGCCCCAA").unwrap();
        fs::remove_file(root.join("reads/sample_R2.fastq")).unwrap();

        click(&mut ctx, &mut target, &mut app, "Verify again");
        wait_for_job(&mut ctx, &mut target, &mut app);
        let report = app.verify.result.clone().expect("a second report");
        assert_eq!(
            report.summary.modified, 1,
            "same-size change must be caught in full mode"
        );
        assert_eq!(report.summary.new, 1);
        assert_eq!(report.summary.missing, 1);
        assert_eq!(report.summary.ok, 1);
        assert_eq!(
            app.verify.selected.as_deref(),
            Some("reads/sample_R1.fastq"),
            "the first problem should be selected"
        );
        let all_labels = labels(&ctx);
        assert!(
            all_labels
                .iter()
                .any(|l| l == "Copy does not match the manifest"),
            "labels: {all_labels:?}"
        );
        assert!(
            all_labels.iter().any(|l| l == "Copy path"),
            "inspector labels: {all_labels:?}"
        );

        // Copy summary goes through the clipboard output and mentions the mode.
        let out = click(&mut ctx, &mut target, &mut app, "Copy summary");
        let copied = out.clipboard.expect("the summary should be copied");
        assert!(copied.contains("Hashes checked: yes — SHA-256"), "{copied}");
        assert!(copied.contains("reads/sample_R1.fastq"), "{copied}");

        // Save the report; the first save needs no confirmation.
        let out = click(&mut ctx, &mut target, &mut app, "Save report…");
        respond_file_dialog(
            &mut ctx,
            &mut target,
            &mut app,
            out,
            vec![report_path.clone()],
        );
        wait_for_report_save(&mut ctx, &mut target, &mut app);
        assert!(report_path.exists(), "the report file should exist");
        let text = fs::read_to_string(&report_path).unwrap();
        assert!(
            text.contains("SeqFolder Diff verification report"),
            "{text}"
        );
        assert!(text.contains("MODIFIED   reads/sample_R1.fastq"), "{text}");

        // Saving over the same report asks first; cancel leaves it untouched.
        let out = click(&mut ctx, &mut target, &mut app, "Save report…");
        respond_file_dialog(
            &mut ctx,
            &mut target,
            &mut app,
            out,
            vec![report_path.clone()],
        );
        let all_labels = labels(&ctx);
        assert!(
            all_labels.iter().any(|l| l == "Replace report"),
            "labels: {all_labels:?}"
        );
        let before = fs::read(&report_path).unwrap();
        click(&mut ctx, &mut target, &mut app, "Cancel");
        assert_eq!(fs::read(&report_path).unwrap(), before);

        // Saving again and confirming replaces it.
        let out = click(&mut ctx, &mut target, &mut app, "Save report…");
        respond_file_dialog(
            &mut ctx,
            &mut target,
            &mut app,
            out,
            vec![report_path.clone()],
        );
        click(&mut ctx, &mut target, &mut app, "Replace report");
        wait_for_report_save(&mut ctx, &mut target, &mut app);
        assert!(app.confirm.is_none());
        assert!(report_path.exists());
    }

    fn sample_manifest(mode: Mode) -> Manifest {
        let report = sample_report();
        let entries: Vec<FileEntry> = report
            .rows
            .iter()
            .filter_map(|row| row.recorded.clone())
            .map(|mut entry| {
                if mode == Mode::Fast {
                    entry.sha256 = None;
                }
                entry
            })
            .collect();
        Manifest {
            format: "seqfolder-diff-manifest".into(),
            schema_version: 1,
            created_at: "2026-12-16T11:14:05Z".into(),
            mode,
            algorithm: (mode == Mode::Full).then(|| "sha256".to_owned()),
            entries,
        }
    }

    #[test]
    #[ignore = "renders review screens into target/screens; run explicitly"]
    fn render_review_screens() {
        let dir = screens_dir();
        fs::create_dir_all(&dir).unwrap();

        // Record, filled in.
        {
            let (mut ctx, mut target, mut app) = harness(theme::light());
            app.record.folder_text = "/Users/vitaly/data/run-042".into();
            ctx.frame(&mut target, &mut app);
            ctx.frame(&mut target, &mut app);
            save_png(&target, &dir.join("03-record-filled.png"));
        }
        // Record, saved.
        {
            let (mut ctx, mut target, mut app) = harness(theme::light());
            app.record.folder_text = "/Users/vitaly/data/run-042".into();
            app.record.saved = Some(Rc::new(SavedManifest {
                root: PathBuf::from("/Users/vitaly/data/run-042"),
                path: PathBuf::from("/Users/vitaly/data/run-042.seqfolder.json"),
                manifest: sample_manifest(Mode::Full),
            }));
            ctx.frame(&mut target, &mut app);
            ctx.frame(&mut target, &mut app);
            save_png(&target, &dir.join("04-record-saved.png"));
        }
        // Verify form, full manifest loaded.
        {
            let (mut ctx, mut target, mut app) = harness(theme::light());
            app.screen = Screen::Verify;
            app.verify.folder_text = "/Users/vitaly/data/run-042".into();
            app.verify.manifest_text = "/Users/vitaly/data/run-042.seqfolder.json".into();
            app.verify.mode = Mode::Full;
            app.verify.loaded = Some(LoadedManifest {
                path: PathBuf::from("/Users/vitaly/data/run-042.seqfolder.json"),
                manifest: sample_manifest(Mode::Full),
            });
            ctx.frame(&mut target, &mut app);
            ctx.frame(&mut target, &mut app);
            save_png(&target, &dir.join("05-verify-form.png"));
        }
        // Verify form, fast manifest (full disabled).
        {
            let (mut ctx, mut target, mut app) = harness(theme::light());
            app.screen = Screen::Verify;
            app.verify.folder_text = "/Users/vitaly/data/run-042".into();
            app.verify.manifest_text = "/Users/vitaly/data/run-042.seqfolder.json".into();
            app.verify.mode = Mode::Fast;
            app.verify.loaded = Some(LoadedManifest {
                path: PathBuf::from("/Users/vitaly/data/run-042.seqfolder.json"),
                manifest: sample_manifest(Mode::Fast),
            });
            ctx.frame(&mut target, &mut app);
            ctx.frame(&mut target, &mut app);
            save_png(&target, &dir.join("06-verify-form-fast.png"));
        }
        // Result, all OK.
        {
            let (mut ctx, mut target, mut app) = harness(theme::light());
            app.screen = Screen::Verify;
            let mut report = sample_report();
            report.rows.retain(|row| row.recorded.is_some());
            for row in &mut report.rows {
                row.status = Status::Ok;
                row.current = row.recorded.clone();
                row.note = None;
            }
            report.summary = Summary::from_rows(&report.rows);
            report.generated_at = "2026-12-16 11:35:10 UTC".into();
            let report = Rc::new(report);
            app.verify.result = Some(report.clone());
            app.rebuild_view();
            // Mirror the real job result path: select the first row of the default view.
            app.verify.selected = app
                .verify
                .view
                .first()
                .map(|&index| report.rows[index].path.clone());
            ctx.frame(&mut target, &mut app);
            ctx.frame(&mut target, &mut app);
            save_png(&target, &dir.join("07-result-all-ok.png"));
        }
        // Result, search matches nothing.
        {
            let (mut ctx, mut target, mut app) = harness(theme::light());
            app.screen = Screen::Verify;
            app.verify.result = Some(Rc::new(sample_report()));
            app.verify.search = "no-such-file".into();
            app.rebuild_view();
            ctx.frame(&mut target, &mut app);
            ctx.frame(&mut target, &mut app);
            save_png(&target, &dir.join("08-result-filter-empty.png"));
        }
        // Overwrite confirmation dialog.
        {
            let (mut ctx, mut target, mut app) = harness(theme::light());
            app.record.folder_text = "/Users/vitaly/data/run-042".into();
            app.record.saved = Some(Rc::new(SavedManifest {
                root: PathBuf::from("/Users/vitaly/data/run-042"),
                path: PathBuf::from("/Users/vitaly/data/run-042.seqfolder.json"),
                manifest: sample_manifest(Mode::Full),
            }));
            app.confirm = Some(Confirm::OverwriteManifest {
                root: PathBuf::from("/Users/vitaly/data/run-042"),
                mode: Mode::Full,
                path: PathBuf::from("/Users/vitaly/data/run-042.seqfolder.json"),
            });
            ctx.frame(&mut target, &mut app);
            ctx.frame(&mut target, &mut app);
            save_png(&target, &dir.join("09-confirm-overwrite.png"));
        }
        // Dark theme result.
        {
            let (mut ctx, mut target, mut app) = harness(theme::dark());
            app.screen = Screen::Verify;
            app.verify.selected = Some("reads/sample_R1.fastq.gz".into());
            app.verify.result = Some(Rc::new(sample_report()));
            app.rebuild_view();
            ctx.frame(&mut target, &mut app);
            ctx.frame(&mut target, &mut app);
            save_png(&target, &dir.join("10-result-dark.png"));
        }
    }

    #[test]
    fn the_first_row_of_the_default_view_is_selected_after_a_run() {
        let dir = tempfile::TempDir::new().unwrap();
        let root = dir.path().join("order");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("a.txt"), b"alpha").unwrap();
        fs::write(root.join("z.txt"), b"zulu").unwrap();
        let manifest =
            create_manifest(&root, Mode::Full, &[], &AtomicBool::new(false), &mut |_| {}).unwrap();
        let manifest_path = dir.path().join("order.seqfolder.json");
        save_manifest(&manifest_path, &manifest, false).unwrap();
        // a.txt is missing (rank 2), z.txt is modified (rank 0): the default view puts z.txt
        // first even though a.txt comes first in the report rows (which are sorted by path).
        fs::remove_file(root.join("a.txt")).unwrap();
        fs::write(root.join("z.txt"), b"ZULU").unwrap();

        let (mut ctx, mut target, mut app) = harness(theme::light());
        app.screen = Screen::Verify;
        app.verify.folder_text = root.display().to_string();
        app.verify.manifest_text = manifest_path.display().to_string();
        app.verify.mode = Mode::Full;
        app.verify.loaded = Some(LoadedManifest {
            path: manifest_path.clone(),
            manifest,
        });
        ctx.frame(&mut target, &mut app);
        click_role(
            &mut ctx,
            &mut target,
            &mut app,
            "Verify folder",
            Role::Button,
        );
        wait_for_job(&mut ctx, &mut target, &mut app);
        let report = app.verify.result.clone().expect("a report");
        assert_eq!(report.summary.modified, 1);
        assert_eq!(report.summary.missing, 1);
        let first = &report.rows[app.verify.view[0]];
        assert_eq!(first.path, "z.txt");
        assert_eq!(app.verify.selected.as_deref(), Some(first.path.as_str()));
    }

    #[test]
    fn an_empty_folder_result_explains_there_is_nothing_to_compare() {
        let dir = tempfile::TempDir::new().unwrap();
        let root = dir.path().join("empty");
        fs::create_dir_all(&root).unwrap();
        let manifest =
            create_manifest(&root, Mode::Full, &[], &AtomicBool::new(false), &mut |_| {}).unwrap();
        let report = verify_folder(
            &root,
            &manifest,
            &dir.path().join("empty.seqfolder.json"),
            Mode::Full,
            &[],
            &AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap();
        let (mut ctx, mut target, mut app) = harness(theme::light());
        app.screen = Screen::Verify;
        app.verify.result = Some(Rc::new(report));
        app.rebuild_view();
        ctx.frame(&mut target, &mut app);
        assert!(app.verify.view.is_empty());
        // The empty-report branch must not offer the filter/search "Show all files" action.
        let all_labels = labels(&ctx);
        assert!(
            !all_labels.iter().any(|l| l == "Show all files"),
            "labels: {all_labels:?}"
        );
        assert!(
            all_labels.iter().any(|l| l == "Copy matches the manifest"),
            "labels: {all_labels:?}"
        );
    }

    #[test]
    fn dropped_folder_and_manifest_route_to_the_verify_form() {
        let dir = tempfile::TempDir::new().unwrap();
        let root = dir.path().join("drop-run");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("a.txt"), b"alpha").unwrap();
        let manifest =
            create_manifest(&root, Mode::Full, &[], &AtomicBool::new(false), &mut |_| {}).unwrap();
        let manifest_path = dir.path().join("drop-run.seqfolder.json");
        save_manifest(&manifest_path, &manifest, false).unwrap();
        let bad = dir.path().join("bad.json");
        fs::write(&bad, b"not a manifest").unwrap();

        let (mut ctx, mut target, mut app) = harness(theme::light());
        ctx.frame(&mut target, &mut app);

        // Dropping a folder on the record screen fills the folder field.
        ctx.input.dropped = vec![root.clone()];
        ctx.frame(&mut target, &mut app);
        ctx.frame(&mut target, &mut app);
        assert_eq!(app.record.folder_text, root.display().to_string());

        // On the verify screen a dropped manifest is loaded and validated.
        click_role(&mut ctx, &mut target, &mut app, "Verify folder", Role::Link);
        ctx.input.dropped = vec![manifest_path.clone()];
        ctx.frame(&mut target, &mut app);
        wait_for_manifest_load(&mut ctx, &mut target, &mut app);
        assert!(app.verify.loaded.is_some());
        assert_eq!(
            app.verify.manifest_text,
            manifest_path.display().to_string()
        );
        assert_eq!(app.verify.mode, Mode::Full);

        // A dropped non-manifest file gives a clear error and does not keep a stale manifest.
        ctx.input.dropped = vec![bad.clone()];
        ctx.frame(&mut target, &mut app);
        wait_for_manifest_load(&mut ctx, &mut target, &mut app);
        assert!(app.verify.loaded.is_none());
        assert!(app.verify.error.is_some());
        let all_labels = labels(&ctx);
        assert!(
            all_labels.iter().any(|l| l == "Cannot verify"),
            "labels: {all_labels:?}"
        );
    }

    #[test]
    fn fast_manifest_ui_and_invalid_manifest_error() {
        let dir = tempfile::TempDir::new().unwrap();
        let root = dir.path().join("fast-run");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("a.txt"), b"alpha").unwrap();
        fs::write(root.join("b.txt"), b"beta").unwrap();
        let manifest =
            create_manifest(&root, Mode::Fast, &[], &AtomicBool::new(false), &mut |_| {}).unwrap();
        let manifest_path = dir.path().join("fast-run.seqfolder.json");
        save_manifest(&manifest_path, &manifest, false).unwrap();
        let bad_manifest = dir.path().join("broken.json");
        fs::write(&bad_manifest, b"{ this is not json").unwrap();

        let (mut ctx, mut target, mut app) = harness(theme::light());
        ctx.frame(&mut target, &mut app);
        click_role(&mut ctx, &mut target, &mut app, "Verify folder", Role::Link);
        type_text(
            &mut ctx,
            &mut target,
            &mut app,
            "Folder to verify",
            &root.display().to_string(),
        );
        type_text(
            &mut ctx,
            &mut target,
            &mut app,
            "Manifest path",
            &manifest_path.display().to_string(),
        );
        wait_for_manifest_load(&mut ctx, &mut target, &mut app);
        let loaded = app.verify.loaded.clone().expect("fast manifest loaded");
        assert_eq!(loaded.manifest.mode, Mode::Fast);
        assert_eq!(app.verify.mode, Mode::Fast);

        let tree = ctx.accessibility();
        let full_radio = tree
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some("Full check — SHA-256"))
            .map(|(_, node)| node.is_disabled())
            .unwrap_or(false);
        assert!(
            full_radio,
            "the full option must be disabled for a fast manifest"
        );

        click_role(
            &mut ctx,
            &mut target,
            &mut app,
            "Verify folder",
            Role::Button,
        );
        wait_for_job(&mut ctx, &mut target, &mut app);
        let report = app.verify.result.clone().expect("a fast report");
        assert!(!report.hashes_checked);
        assert_eq!(report.summary.ok, 2);
        let all_labels = labels(&ctx);
        assert!(
            all_labels
                .iter()
                .any(|l| l == "Metadata matches the manifest"),
            "labels: {all_labels:?}"
        );
        let out = click(&mut ctx, &mut target, &mut app, "Copy summary");
        let copied = out.clipboard.expect("summary on the clipboard");
        assert!(copied.contains("Hashes were NOT checked"), "{copied}");
        assert!(copied.contains("heuristic"), "{copied}");
        assert!(
            !copied.to_lowercase().contains("hashes checked"),
            "{copied}"
        );

        // Edit inputs, point the manifest field at a broken file, and expect a clear error.
        click(&mut ctx, &mut target, &mut app, "Edit inputs");
        replace_text(
            &mut ctx,
            &mut target,
            &mut app,
            "Manifest path",
            &bad_manifest.display().to_string(),
        );
        click_role(
            &mut ctx,
            &mut target,
            &mut app,
            "Verify folder",
            Role::Button,
        );
        ctx.frame(&mut target, &mut app);
        assert!(app.verify.result.is_none());
        assert!(
            app.verify.error.is_some(),
            "an invalid manifest should show an error"
        );
        let all_labels = labels(&ctx);
        assert!(
            all_labels.iter().any(|l| l == "Cannot verify"),
            "labels: {all_labels:?}"
        );
    }
}
