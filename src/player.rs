#[path = "chooser.rs"]
mod chooser;
use self::chooser::{ApkChooser, ChooseOutcome};
use crate::{
    games::{self, AppEntry},
    graphics::DisplayPreset,
    linux::{
        channel::{Frame, NavKey, TouchAction},
        session::{AndroidSession, SessionConfig, SessionState, save_cache_screenshot, spec_for},
    },
    resources::{self, CpuProfile},
};
use featherdroid::{Input, Machine, Profile};
use sdl2::keyboard::Keycode;
use std::{
    path::PathBuf,
    sync::mpsc,
    time::{Duration, Instant},
};

pub use crate::layout::{FOOT, Layout, SIDE, TOP};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewMode {
    Screen,
    Library,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Power,
    View,
    Restart,
    Profile,
    Graphics,
    Cpu,
    Fullscreen,
    Home,
    Back,
    Recents,
    Shot,
}

pub const DIAG_BUTTONS: [Button; 4] = [
    Button::Power,
    Button::Restart,
    Button::Profile,
    Button::Fullscreen,
];

pub const ANDROID_BUTTONS: [Button; 11] = [
    Button::Power,
    Button::View,
    Button::Restart,
    Button::Profile,
    Button::Graphics,
    Button::Cpu,
    Button::Fullscreen,
    Button::Home,
    Button::Back,
    Button::Recents,
    Button::Shot,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Press(Button),
    Send(Input),
    Touch(TouchAction, u32, u32),
    AndroidKey(u32, bool),
    AndroidNav(NavKey),
    LaunchIndex(usize),
    StopIndex(usize),
    RefreshApps,
    ChooseApk,
    Quit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Diagnostic,
    Android { kernel: PathBuf, root: PathBuf },
}

pub struct AndroidLaunchOptions {
    pub profile: Profile,
    pub kernel: PathBuf,
    pub root: PathBuf,
    pub preset: DisplayPreset,
    pub cpu: CpuProfile,
    pub data_dir: Option<PathBuf>,
    pub network: bool,
    pub startup_apk: Option<PathBuf>,
    pub startup_launch: Option<String>,
}

struct TaggedResult {
    session_gen: u64,
    kind: TaskResult,
}

enum TaskResult {
    Apps(Result<Vec<(String, bool)>, String>),
    Launched {
        pkg: String,
        res: Result<String, String>,
    },
    Stopped {
        pkg: String,
        res: Result<String, String>,
    },
    Installed {
        apk: String,
        res: Result<String, String>,
    },
}

pub struct Player {
    pub target: Target,
    pub profile: Profile,
    pub preset: DisplayPreset,
    pub cpu: CpuProfile,
    pub data_dir: Option<PathBuf>,
    pub network: bool,
    pub view: ViewMode,
    pub apps: Vec<AppEntry>,
    pub apps_loaded: bool,
    pub loading_apps: bool,
    pub apps_error: Option<String>,
    pub active_app: Option<String>,
    pub selected_app: usize,
    pub scroll_offset: usize,
    pub hover_row: Option<usize>,
    pub hover_refresh: bool,
    pub hover_install: bool,
    pub notice: Option<String>,
    pub startup_apk: Option<PathBuf>,
    pub startup_launch: Option<String>,
    pub startup_dispatched: bool,
    pub machine: Option<Machine>,
    pub android: Option<AndroidSession>,
    pub android_frame: Option<Frame>,
    pub android_frame_seq: u64,
    pub last_boot_draw: Option<(String, u64)>,
    pub touch_active: bool,
    pub pressed_keys: Vec<u32>,
    pub focus: Option<Button>,
    pub hover: Option<Button>,
    pub error: Option<String>,
    session_gen: u64,
    busy_rpc: bool,
    chooser: Option<ApkChooser>,
    last_network_connected: Option<bool>,
    task_tx: mpsc::SyncSender<TaggedResult>,
    task_rx: mpsc::Receiver<TaggedResult>,
    mem_cache: (Instant, String),
}

impl Player {
    pub fn new(profile: Profile) -> Self {
        let (task_tx, task_rx) = mpsc::sync_channel(32);
        Self {
            target: Target::Diagnostic,
            profile,
            preset: DisplayPreset::default_for(profile),
            cpu: CpuProfile::default_for(profile),
            data_dir: None,
            network: false,
            view: ViewMode::Screen,
            apps: Vec::new(),
            apps_loaded: false,
            loading_apps: false,
            apps_error: None,
            active_app: None,
            selected_app: 0,
            scroll_offset: 0,
            hover_row: None,
            hover_refresh: false,
            hover_install: false,
            notice: None,
            startup_apk: None,
            startup_launch: None,
            startup_dispatched: false,
            machine: None,
            android: None,
            android_frame: None,
            android_frame_seq: 0,
            last_boot_draw: None,
            touch_active: false,
            pressed_keys: Vec::new(),
            focus: None,
            hover: None,
            error: None,
            session_gen: 0,
            busy_rpc: false,
            chooser: None,
            last_network_connected: None,
            task_tx,
            task_rx,
            mem_cache: (
                Instant::now()
                    .checked_sub(Duration::from_secs(5))
                    .unwrap_or_else(Instant::now),
                String::new(),
            ),
        }
    }

    #[cfg(test)]
    pub fn new_android(profile: Profile, kernel: PathBuf, root: PathBuf) -> Self {
        Self::new_android_with(AndroidLaunchOptions {
            profile,
            kernel,
            root,
            preset: DisplayPreset::default_for(profile),
            cpu: CpuProfile::default_for(profile),
            data_dir: None,
            network: false,
            startup_apk: None,
            startup_launch: None,
        })
    }

    pub fn new_android_with(opts: AndroidLaunchOptions) -> Self {
        let mut p = Self::new(opts.profile);
        p.target = Target::Android {
            kernel: opts.kernel,
            root: opts.root,
        };
        p.preset = opts.preset;
        p.cpu = opts.cpu;
        p.data_dir = opts.data_dir;
        p.network = opts.network;
        p.view = ViewMode::Library;
        p.apps = games::library_for_edition(opts.profile, &[]);
        p.startup_apk = opts.startup_apk;
        p.startup_launch = opts.startup_launch;
        p
    }

    pub fn is_android(&self) -> bool {
        matches!(self.target, Target::Android { .. })
    }

    pub fn running(&self) -> bool {
        self.machine.is_some() || self.android.is_some()
    }

    pub fn android_ready(&self) -> bool {
        self.android
            .as_ref()
            .is_some_and(|s| matches!(s.state(), SessionState::Running { .. }))
    }

    pub fn android_boot_complete(&self) -> bool {
        self.android.as_ref().is_some_and(|s| {
            matches!(
                s.state(),
                SessionState::Running { ref status, .. } if status == "Android 12 ready"
            )
        })
    }

    pub fn buttons(&self) -> &'static [Button] {
        if self.is_android() {
            &ANDROID_BUTTONS
        } else {
            &DIAG_BUTTONS
        }
    }

    pub fn geometry(&self) -> (u32, u32) {
        if self.is_android() {
            let cfg = spec_for(self.profile, self.preset);
            (cfg.width, cfg.height)
        } else {
            self.profile.geometry()
        }
    }

    pub fn fps_cap(&self) -> u32 {
        if self.is_android() {
            spec_for(self.profile, self.preset).fps
        } else {
            self.profile.hz()
        }
    }

    pub fn guest_mib(&self) -> usize {
        if !self.running() {
            return 0;
        }
        if self.is_android() {
            spec_for(self.profile, self.preset).mib
        } else {
            self.profile.mib()
        }
    }

    pub fn enabled(&self, b: Button) -> bool {
        match b {
            Button::Restart => self.running(),
            Button::Profile | Button::Graphics | Button::Cpu => !self.running(),
            Button::Home | Button::Back | Button::Recents => self.android_ready(),
            Button::Shot => self.android_frame.is_some(),
            Button::Power | Button::View | Button::Fullscreen => true,
        }
    }

    pub fn mem_summary(&mut self) -> &str {
        if self.mem_cache.1.is_empty() || self.mem_cache.0.elapsed() >= Duration::from_secs(1) {
            self.mem_cache = (
                Instant::now(),
                if self.is_android() {
                    format!(
                        "Guest {} MiB / RSS {} / {}",
                        self.guest_mib(),
                        rss(),
                        resources::available_ram_summary()
                    )
                } else {
                    format!("Guest {} MiB  /  RSS {}", self.guest_mib(), rss())
                },
            );
        }
        &self.mem_cache.1
    }

    pub fn invalidate_mem_cache(&mut self) {
        self.mem_cache.1.clear();
    }

    pub fn select_library(&mut self, delta: i32, max_rows: usize) {
        if self.apps.is_empty() {
            self.selected_app = 0;
            self.scroll_offset = 0;
            return;
        }
        let max_idx = self.apps.len() - 1;
        self.selected_app = if delta < 0 {
            self.selected_app
                .saturating_sub(delta.unsigned_abs() as usize)
        } else {
            self.selected_app
                .saturating_add(delta as usize)
                .min(max_idx)
        };
        if self.selected_app < self.scroll_offset {
            self.scroll_offset = self.selected_app;
        } else if self.selected_app >= self.scroll_offset + max_rows {
            self.scroll_offset = self.selected_app + 1 - max_rows;
        }
    }

    pub fn scroll_library(&mut self, delta: i32, max_rows: usize) {
        let max_scroll = self.apps.len().saturating_sub(max_rows);
        self.scroll_offset = if delta < 0 {
            self.scroll_offset
                .saturating_sub(delta.unsigned_abs() as usize)
        } else {
            self.scroll_offset
                .saturating_add(delta as usize)
                .min(max_scroll)
        };
        if !self.apps.is_empty() {
            self.selected_app = self.selected_app.clamp(
                self.scroll_offset,
                (self.scroll_offset + max_rows).min(self.apps.len()) - 1,
            );
        }
    }

    pub fn app_busy(&self) -> bool {
        self.loading_apps || self.busy_rpc
    }

    pub fn rows_enabled(&self) -> bool {
        self.is_android()
            && self.view == ViewMode::Library
            && !self.app_busy()
            && self.apps_error.is_none()
            && self.error.is_none()
    }

    pub fn can_install(&self) -> bool {
        self.is_android()
            && !self.app_busy()
            && self.startup_apk.is_none()
            && self.chooser.is_none()
    }

    pub fn choosing_apk(&self) -> bool {
        self.chooser.is_some()
    }

    pub fn start_choose_apk(&mut self) {
        if !self.can_install() {
            return;
        }
        match ApkChooser::spawn() {
            Ok(chooser) => {
                self.chooser = Some(chooser);
                self.hover_install = false;
            }
            Err(e) => {
                self.notice = Some(format!("{e}. Drop the APK onto this window instead."));
            }
        }
    }

    pub fn queue_install(&mut self, path: PathBuf) {
        if !self.can_install() {
            self.notice =
                Some("Finish the current app operation before adding another APK.".into());
            return;
        }
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            self.notice =
                Some("Choose an APK file or a folder containing base.apk and its splits.".into());
            return;
        };
        if meta.file_type().is_symlink() {
            self.notice = Some(
                "Symlinked APK paths are not supported. Choose the real file or folder.".into(),
            );
            return;
        }
        let apk = path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("apk"));
        if !(meta.is_dir() || apk && meta.is_file()) {
            self.notice =
                Some("Choose an APK file or a folder containing base.apk and its splits.".into());
            return;
        }
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let hint = if self.running() {
            "Installing after boot"
        } else {
            "Press Space to start and install"
        };
        self.notice = Some(format!("{hint}: {name}"));
        self.startup_apk = Some(path);
        if self.android_boot_complete() {
            self.dispatch_app_tasks();
        }
    }

    pub fn refresh_apps(&mut self) {
        let Some(session) = &self.android else {
            return;
        };
        if self.app_busy() || !self.android_boot_complete() {
            return;
        }
        self.loading_apps = true;
        self.apps_error = None;
        let ctl = session.control();
        let tx = self.task_tx.clone();
        let session_gen = self.session_gen;
        std::thread::spawn(move || {
            let res = ctl.list_apps().map_err(|e| format!("{e:#}"));
            let _ = tx.try_send(TaggedResult {
                session_gen,
                kind: TaskResult::Apps(res),
            });
        });
    }

    pub fn launch_row(&mut self, idx: usize) {
        if !self.rows_enabled() {
            return;
        }
        let Some(entry) = self.apps.get(idx).cloned() else {
            return;
        };
        self.selected_app = idx;
        if self.android.is_none() {
            self.press(Button::Power);
            return;
        }
        if !self.android_boot_complete() {
            self.notice =
                Some("Wait for Android 12 to finish booting before launching apps".into());
            return;
        }
        if !entry.installed {
            self.notice = Some(format!(
                "{} is not installed. Press Alt+I to select its APK.",
                entry.label
            ));
            return;
        }
        let Some(session) = &self.android else {
            return;
        };
        self.busy_rpc = true;
        let ctl = session.control();
        let profile = self.profile;
        let pkg = entry.package.clone();
        let tx = self.task_tx.clone();
        let session_gen = self.session_gen;
        self.notice = Some(format!("Launching {}...", entry.label));
        self.view = ViewMode::Screen;
        std::thread::spawn(move || {
            let res = ctl.launch_app(profile, &pkg).map_err(|e| format!("{e:#}"));
            let _ = tx.try_send(TaggedResult {
                session_gen,
                kind: TaskResult::Launched { pkg, res },
            });
        });
    }

    pub fn stop_row(&mut self, idx: usize) {
        if self.app_busy() {
            return;
        }
        let Some(entry) = self.apps.get(idx).cloned() else {
            return;
        };
        let Some(session) = &self.android else {
            return;
        };
        self.busy_rpc = true;
        let ctl = session.control();
        let pkg = entry.package.clone();
        let tx = self.task_tx.clone();
        let session_gen = self.session_gen;
        self.notice = Some(format!("Stopping {}...", entry.label));
        std::thread::spawn(move || {
            let res = ctl.stop_app(&pkg).map_err(|e| format!("{e:#}"));
            let _ = tx.try_send(TaggedResult {
                session_gen,
                kind: TaskResult::Stopped { pkg, res },
            });
        });
    }

    fn dispatch_app_tasks(&mut self) {
        if self.app_busy() {
            return;
        }
        self.startup_dispatched = true;
        let Some(session) = &self.android else {
            return;
        };
        let apk = self.startup_apk.take();
        let launch = self.startup_launch.take();
        if apk.is_none() && launch.is_none() {
            self.refresh_apps();
            return;
        }
        let ctl = session.control();
        let tx = self.task_tx.clone();
        let profile = self.profile;
        let session_gen = self.session_gen;
        self.loading_apps = true;
        self.busy_rpc = launch.is_some();
        if let Some(p) = &apk {
            self.notice = Some(format!(
                "Installing {}...",
                p.file_name().and_then(|s| s.to_str()).unwrap_or("APK")
            ));
        }
        std::thread::spawn(move || {
            let mut install_ok = true;
            if let Some(path) = apk {
                let name = path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("APK")
                    .to_owned();
                let res = ctl.install_apk(&path).map_err(|e| format!("{e:#}"));
                install_ok = res.is_ok();
                let _ = tx.try_send(TaggedResult {
                    session_gen,
                    kind: TaskResult::Installed { apk: name, res },
                });
            }
            let apps = ctl.list_apps().map_err(|e| format!("{e:#}"));
            let _ = tx.try_send(TaggedResult {
                session_gen,
                kind: TaskResult::Apps(apps),
            });
            if install_ok && let Some(pkg) = launch {
                let res = ctl.launch_app(profile, &pkg).map_err(|e| format!("{e:#}"));
                let _ = tx.try_send(TaggedResult {
                    session_gen,
                    kind: TaskResult::Launched { pkg, res },
                });
            }
        });
    }

    fn drain_task_results(&mut self) -> bool {
        let mut changed = false;
        while let Ok(msg) = self.task_rx.try_recv() {
            if msg.session_gen != self.session_gen || self.android.is_none() {
                continue;
            }
            changed = true;
            match msg.kind {
                TaskResult::Apps(Ok(installed)) => {
                    self.loading_apps = false;
                    self.apps_loaded = true;
                    self.apps_error = None;
                    self.apps = games::library_for_edition(self.profile, &installed);
                    if self.selected_app >= self.apps.len() {
                        self.selected_app = 0;
                    }
                    if self.scroll_offset >= self.apps.len() {
                        self.scroll_offset = 0;
                    }
                }
                TaskResult::Apps(Err(err)) => {
                    self.loading_apps = false;
                    self.apps_error = Some(err);
                }
                TaskResult::Launched { pkg, res } => {
                    self.busy_rpc = false;
                    match res {
                        Ok(_) => {
                            self.active_app = Some(pkg.clone());
                            self.notice = Some(format!("Launched {}", games::friendly_name(&pkg)));
                        }
                        Err(err) => {
                            self.notice = Some(format!("Launch failed: {err}"));
                        }
                    }
                }
                TaskResult::Stopped { pkg, res } => {
                    self.busy_rpc = false;
                    match res {
                        Ok(_) => {
                            if self.active_app.as_deref() == Some(pkg.as_str()) {
                                self.active_app = None;
                            }
                            self.notice = Some(format!("Stopped {}", games::friendly_name(&pkg)));
                        }
                        Err(err) => {
                            self.notice = Some(format!("Stop failed: {err}"));
                        }
                    }
                }
                TaskResult::Installed { apk, res } => match res {
                    Ok(_) => {
                        self.notice = Some(format!("Installed {apk}"));
                    }
                    Err(err) => {
                        self.busy_rpc = false;
                        self.notice = Some(format!("Install failed: {err}"));
                    }
                },
            }
        }
        changed
    }

    fn reset_android_state(&mut self) {
        self.session_gen = self.session_gen.wrapping_add(1);
        let (tx, rx) = mpsc::sync_channel(32);
        self.task_tx = tx;
        self.task_rx = rx;
        self.android = None;
        self.android_frame = None;
        self.android_frame_seq = 0;
        self.last_boot_draw = None;
        self.last_network_connected = None;
        self.touch_active = false;
        self.pressed_keys.clear();
        self.apps_loaded = false;
        self.loading_apps = false;
        self.busy_rpc = false;
        self.apps_error = None;
        self.active_app = None;
        self.notice = None;
        self.startup_dispatched = false;
        self.selected_app = 0;
        self.scroll_offset = 0;
        if self.is_android() {
            self.apps = games::library_for_edition(self.profile, &[]);
        }
        self.invalidate_mem_cache();
    }

    pub fn poll_android(&mut self) -> bool {
        let mut dirty = self.drain_task_results();
        if let Some(outcome) = self.chooser.as_ref().and_then(ApkChooser::try_finish) {
            self.chooser = None;
            dirty = true;
            match outcome {
                ChooseOutcome::Selected(path) => self.queue_install(path),
                ChooseOutcome::Cancelled => {}
                ChooseOutcome::Error(e) => {
                    self.notice = Some(format!("{e}. Drop the APK onto this window instead."));
                }
            }
        }
        let Some(session) = &self.android else {
            return dirty;
        };
        let net = session.network_enabled.then(|| session.network_connected());
        if self.last_network_connected != net {
            self.last_network_connected = net;
            dirty = true;
        }
        match session.state() {
            SessionState::Error(err) => {
                self.reset_android_state();
                self.error = Some(err);
                self.normalize_controls();
                true
            }
            SessionState::Stopped => {
                self.reset_android_state();
                self.normalize_controls();
                true
            }
            SessionState::Booting(msg) => {
                let key = (msg, session.elapsed_secs());
                if self.last_boot_draw.as_ref() != Some(&key) {
                    self.last_boot_draw = Some(key);
                    dirty = true;
                }
                dirty
            }
            SessionState::Running { status, .. } => {
                let was_booting = self.last_boot_draw.take().is_some();
                if let Some((seq, frame)) = session.latest_frame_since(self.android_frame_seq) {
                    self.android_frame = Some(frame);
                    self.android_frame_seq = seq;
                    dirty = true;
                }
                if status == "Android 12 ready" && !self.startup_dispatched {
                    self.dispatch_app_tasks();
                    dirty = true;
                }
                dirty || was_booting
            }
        }
    }

    pub fn press(&mut self, b: Button) {
        if !self.enabled(b) {
            return;
        }
        match b {
            Button::View => {
                self.view = match self.view {
                    ViewMode::Screen => {
                        if self.android_boot_complete() && !self.loading_apps {
                            self.refresh_apps();
                        }
                        ViewMode::Library
                    }
                    ViewMode::Library => ViewMode::Screen,
                };
                self.release_inputs();
                self.focus = None;
                return;
            }
            Button::Home => {
                self.view = ViewMode::Screen;
                if let Some(s) = &self.android {
                    s.send_nav(NavKey::Home);
                }
                return;
            }
            Button::Back => {
                self.view = ViewMode::Screen;
                if let Some(s) = &self.android {
                    s.send_nav(NavKey::Back);
                }
                return;
            }
            Button::Recents => {
                self.view = ViewMode::Screen;
                if let Some(s) = &self.android {
                    s.send_nav(NavKey::Recents);
                }
                return;
            }
            Button::Shot => {
                if let Some(frame) = &self.android_frame {
                    match save_cache_screenshot(frame) {
                        Ok(path) => self.notice = Some(format!("Saved {}", path.display())),
                        Err(e) => self.notice = Some(format!("Screenshot failed: {e:#}")),
                    }
                }
                return;
            }
            Button::Fullscreen => return,
            _ => {}
        }
        self.error = None;
        match b {
            Button::Profile => {
                self.profile = match self.profile {
                    Profile::General => Profile::Lite,
                    Profile::Lite => Profile::General,
                };
                self.preset = DisplayPreset::default_for(self.profile);
                self.cpu = CpuProfile::default_for(self.profile);
                if self.is_android() {
                    self.apps = games::library_for_edition(self.profile, &[]);
                }
                if self
                    .startup_launch
                    .as_deref()
                    .is_some_and(|pkg| !games::is_allowed_in_edition(self.profile, pkg))
                {
                    self.startup_launch = None;
                }
                self.selected_app = 0;
                self.scroll_offset = 0;
            }
            Button::Graphics => self.preset = self.preset.next(),
            Button::Cpu => self.cpu = self.cpu.next(),
            Button::Power if self.running() => {
                self.stop_vm();
                if self.is_android() {
                    self.view = ViewMode::Library;
                }
            }
            Button::Power | Button::Restart => {
                self.stop_vm();
                match &self.target {
                    Target::Diagnostic => match Machine::boot(self.profile) {
                        Ok(vm) => {
                            self.machine = Some(vm);
                            self.invalidate_mem_cache();
                        }
                        Err(e) => self.error = Some(format!("{e:#}")),
                    },
                    Target::Android { kernel, root } => {
                        let cfg = SessionConfig {
                            profile: self.profile,
                            preset: self.preset,
                            cpu: self.cpu,
                            data_dir: self.data_dir.clone(),
                            network: self.network,
                        };
                        match AndroidSession::start(kernel, root, cfg) {
                            Ok(session) => {
                                if let Some(warn) = session.memory_warning.clone() {
                                    self.notice = Some(warn);
                                }
                                self.view = ViewMode::Screen;
                                self.android = Some(session);
                                self.invalidate_mem_cache();
                            }
                            Err(e) => self.error = Some(format!("{e:#}")),
                        }
                    }
                }
            }
            _ => {}
        }
        self.normalize_controls();
    }

    pub fn release_inputs(&mut self) {
        if let Some(session) = &self.android {
            if self.touch_active {
                session.send_touch(TouchAction::Up, 0, 0);
            }
            for code in self.pressed_keys.drain(..) {
                session.send_key(code, false);
            }
        } else {
            self.pressed_keys.clear();
        }
        self.touch_active = false;
    }

    pub fn stop_vm(&mut self) {
        self.chooser = None;
        self.machine = None;
        if let Some(mut session) = self.android.take() {
            session.stop();
        }
        self.reset_android_state();
    }

    pub fn normalize_controls(&mut self) {
        self.hover = self.hover.filter(|&b| self.enabled(b));
        if self.focus.is_some_and(|f| !self.enabled(f)) {
            self.focus = Some(Button::Power);
        }
    }

    pub fn cycle(&mut self, reverse: bool) {
        let list = self.buttons();
        let len = list.len();
        let start = self
            .focus
            .and_then(|f| list.iter().position(|&b| b == f))
            .unwrap_or(if reverse { 0 } else { len - 1 });
        self.focus = (1..=len)
            .map(|i| list[(start + if reverse { len - i } else { i }) % len])
            .find(|&b| self.enabled(b));
    }

    pub fn key(&self, k: Keycode) -> Option<Action> {
        if self.is_android()
            && self.view == ViewMode::Library
            && self.focus.is_none()
            && k == Keycode::Return
        {
            if !self.rows_enabled() {
                return None;
            }
            if self.apps.is_empty() {
                return (!self.running()).then_some(Action::Press(Button::Power));
            }
            return Some(Action::LaunchIndex(self.selected_app));
        }
        let button = match k {
            Keycode::Escape => return Some(Action::Quit),
            Keycode::Space => Button::Power,
            Keycode::F5 => Button::Restart,
            Keycode::F11 => Button::Fullscreen,
            Keycode::P => Button::Profile,
            Keycode::G if self.is_android() => Button::Graphics,
            Keycode::U if self.is_android() => Button::Cpu,
            Keycode::Return => self.focus.unwrap_or(Button::Power),
            _ => return self.arrow(k),
        };
        self.enabled(button).then_some(Action::Press(button))
    }

    fn arrow(&self, k: Keycode) -> Option<Action> {
        self.machine.as_ref()?;
        Some(Action::Send(match k {
            Keycode::Left => Input::Left,
            Keycode::Right => Input::Right,
            Keycode::Up => Input::Up,
            Keycode::Down => Input::Down,
            _ => return None,
        }))
    }
}

pub fn rss() -> String {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            let value = s.lines().find_map(|l| l.strip_prefix("VmRSS:"))?;
            value.split_whitespace().next()?.parse::<u64>().ok()
        })
        .map_or_else(
            || "unavailable".into(),
            |kib| format!("{:.1} MiB", kib as f64 / 1024.0),
        )
}
