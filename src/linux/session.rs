use super::{
    channel::{
        CommandReply, ConsoleInbox, Frame, HostCommand, NavKey, OP_INSTALL_ABORT, OP_INSTALL_BEGIN,
        OP_INSTALL_CHUNK, OP_INSTALL_COMMIT, OP_LAUNCH_APP, OP_LIST_APPS, OP_NATIVE_BRIDGE,
        OP_STOP_APP, OP_SYNC, OP_UNINSTALL_APP, TouchAction, encode_host,
    },
    devices::{Backing, Bus, archive},
    image, serial, start_cpu,
    storage::{self, UserdataVolume},
};
use crate::{
    games,
    graphics::DisplayPreset,
    resources::{self, CpuProfile},
};
use anyhow::{Context, Result, bail, ensure};
use featherdroid::Profile;
use kvm_bindings::{
    KVM_API_VERSION, KVM_PIT_SPEAKER_DUMMY, kvm_pit_config, kvm_userspace_memory_region,
};
use kvm_ioctls::{Kvm, VcpuExit};
use std::{
    collections::{HashMap, VecDeque},
    fs::{File, OpenOptions},
    io::Read,
    os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use vm_memory::{GuestAddress, GuestMemoryBackend};

pub use super::session_checks::{app_check, cache_dir, frame_check, save_cache_screenshot};
#[cfg(test)]
pub use super::session_checks::{frame_is_non_blank, frames_differ_significantly};

const COM1: u16 = 0x3f8;
const MAX_OUTBOUND_QUEUE: usize = 256 << 10;
const MAX_APK_BYTES: u64 = 512 << 20;
const APK_CHUNK_BYTES: usize = 48 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AndroidSpec {
    pub mib: usize,
    pub width: u32,
    pub height: u32,
    pub dpi: u32,
    pub fps: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionConfig {
    pub profile: Profile,
    pub preset: DisplayPreset,
    pub cpu: CpuProfile,
    pub data_dir: Option<PathBuf>,
}

#[must_use]
pub fn spec_for(profile: Profile, preset: DisplayPreset) -> AndroidSpec {
    let (width, height, dpi, fps) = preset.params();
    let mib = match profile {
        Profile::Lite => 1536,
        Profile::General => 2048,
    };
    AndroidSpec {
        mib,
        width,
        height,
        dpi,
        fps,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionState {
    Booting(String),
    Running { status: String, frames: u64 },
    Error(String),
    Stopped,
}

#[derive(Default)]
struct PendingMap {
    closed: bool,
    map: HashMap<u32, mpsc::SyncSender<CommandReply>>,
}

pub(super) struct Shared {
    stop: AtomicBool,
    // Mutex guarantees worker cannot exit until it clears tid, preventing pthread_kill races.
    tid: Mutex<Option<libc::pthread_t>>,
    frame_seq: AtomicU64,
    next_req_id: AtomicU32,
    outbound: Mutex<VecDeque<u8>>,
    frame: Mutex<Option<(u64, Frame)>>,
    state: Mutex<SessionState>,
    pending: Mutex<PendingMap>,
    install_lock: Mutex<()>,
}

struct TidGuard<'a>(&'a Mutex<Option<libc::pthread_t>>);
impl Drop for TidGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.0.lock() {
            *guard = None;
        }
    }
}

/// Ensures `stop` is flagged and all pending RPC waiters are woken even if `run_vm` panics.
struct SessionExitGuard<'a>(&'a Shared);
impl Drop for SessionExitGuard<'_> {
    fn drop(&mut self) {
        self.0.stop.store(true, Ordering::Release);
        if let Ok(mut p) = self.0.pending.lock() {
            p.closed = true;
            p.map.clear();
        }
    }
}

impl Shared {
    pub(super) fn new() -> Self {
        Self {
            stop: AtomicBool::new(false),
            tid: Mutex::new(None),
            frame_seq: AtomicU64::new(0),
            next_req_id: AtomicU32::new(1),
            outbound: Mutex::new(VecDeque::new()),
            frame: Mutex::new(None),
            state: Mutex::new(SessionState::Booting("Opening Android image...".into())),
            pending: Mutex::new(PendingMap::default()),
            install_lock: Mutex::new(()),
        }
    }

    #[cfg(test)]
    pub(super) fn close_for_test(&self, state: SessionState) {
        self.stop.store(true, Ordering::Release);
        if let Ok(mut st) = self.state.lock() {
            *st = state;
        }
        if let Ok(mut p) = self.pending.lock() {
            p.closed = true;
            p.map.clear();
        }
    }

    #[cfg(test)]
    pub(super) fn insert_pending_for_test(&self, id: u32, tx: mpsc::SyncSender<CommandReply>) {
        self.pending.lock().unwrap().map.insert(id, tx);
    }

    #[cfg(test)]
    pub(super) fn frame_seq_for_test(&self) -> u64 {
        self.frame_seq.load(Ordering::Acquire)
    }

    #[cfg(test)]
    pub(super) fn state_for_test(&self) -> SessionState {
        self.state.lock().unwrap().clone()
    }

    fn kick(&self) {
        if let Ok(guard) = self.tid.lock()
            && let Some(tid) = *guard
        {
            // SAFETY: tid is cleared under this mutex before the worker thread exits,
            // and install_wake_signal verified a no-op SIGUSR1 handler without SA_RESTART.
            unsafe {
                libc::pthread_kill(tid, libc::SIGUSR1);
            }
        }
    }

    fn try_push_outbound(&self, bytes: &[u8]) -> Result<bool> {
        let mut q = self
            .outbound
            .lock()
            .map_err(|_| anyhow::anyhow!("session outbound queue poisoned"))?;
        if q.len().saturating_add(bytes.len()) <= MAX_OUTBOUND_QUEUE {
            q.extend(bytes);
            drop(q);
            self.kick();
            Ok(true)
        } else {
            Ok(false)
        }
    }

    fn push_outbound_wait(&self, bytes: &[u8], timeout: Duration) -> Result<()> {
        let deadline = Instant::now() + timeout;
        loop {
            if self.stop.load(Ordering::Acquire) {
                bail!("Android session is stopping");
            }
            if self.try_push_outbound(bytes)? {
                return Ok(());
            }
            if Instant::now() >= deadline {
                bail!("timed out queueing command to Android guest");
            }
            self.kick();
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn drain_outbound(&self, bus: &mut Bus<'_>) {
        let room = bus.console_rx_room();
        if room == 0 {
            return;
        }
        if let Ok(mut q) = self.outbound.lock()
            && !q.is_empty()
        {
            let slice = q.make_contiguous();
            let take = slice.len().min(room);
            bus.queue_console_rx(&slice[..take]);
            q.drain(..take);
        }
    }

    pub(super) fn handle_inbox(&self, inbox: ConsoleInbox) {
        if !inbox.replies.is_empty()
            && let Ok(mut p) = self.pending.lock()
        {
            for reply in inbox.replies {
                if let Some(tx) = p.map.remove(&reply.req_id) {
                    let _ = tx.send(reply);
                }
            }
        }
        if let Some(frame) = inbox.frame {
            let seq = self.frame_seq.load(Ordering::Relaxed) + 1;
            if let Ok(mut slot) = self.frame.lock() {
                *slot = Some((seq, frame));
            }
            // Store frame before publishing sequence so readers never observe a stale slot.
            self.frame_seq.store(seq, Ordering::Release);
            if let Ok(mut st) = self.state.lock() {
                let text = match &*st {
                    SessionState::Running { status, .. } => status.clone(),
                    SessionState::Booting(s) => s.clone(),
                    _ => "Android 12".into(),
                };
                *st = SessionState::Running {
                    status: text,
                    frames: seq,
                };
            }
        }
        if let Some(text) = inbox.status
            && let Ok(mut st) = self.state.lock()
        {
            let frames = self.frame_seq.load(Ordering::Acquire);
            *st = if frames > 0 || text == "Android 12 ready" {
                SessionState::Running {
                    status: text,
                    frames,
                }
            } else {
                SessionState::Booting(text)
            };
        }
    }
}

extern "C" fn wake_handler(_: libc::c_int) {}

fn install_wake_signal() -> Result<()> {
    static INSTALLED: OnceLock<std::result::Result<(), i32>> = OnceLock::new();
    let res = *INSTALLED.get_or_init(|| {
        // SAFETY: wake_handler is an empty async-signal-safe C function; SA_RESTART is
        // intentionally omitted so KVM_RUN returns EINTR immediately on SIGUSR1.
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = wake_handler as extern "C" fn(libc::c_int) as libc::sighandler_t;
            if libc::sigemptyset(&mut action.sa_mask) != 0 {
                return Err(std::io::Error::last_os_error().raw_os_error().unwrap_or(1));
            }
            action.sa_flags = 0;
            if libc::sigaction(libc::SIGUSR1, &action, std::ptr::null_mut()) != 0 {
                return Err(std::io::Error::last_os_error().raw_os_error().unwrap_or(1));
            }
            Ok(())
        }
    });
    res.map_err(|errno| {
        anyhow::anyhow!(
            "cannot install SIGUSR1 wake handler: {}",
            std::io::Error::from_raw_os_error(errno)
        )
    })
}

fn unblock_wake_signal() -> Result<()> {
    // SAFETY: sigset_t is initialized via sigemptyset/sigaddset and unblocks SIGUSR1 only
    // on the current worker thread so stop() cannot hang if a parent masked SIGUSR1.
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        ensure!(libc::sigemptyset(&mut set) == 0, "sigemptyset failed");
        ensure!(
            libc::sigaddset(&mut set, libc::SIGUSR1) == 0,
            "sigaddset failed"
        );
        let rc = libc::pthread_sigmask(libc::SIG_UNBLOCK, &set, std::ptr::null_mut());
        ensure!(rc == 0, "pthread_sigmask failed: {rc}");
    }
    Ok(())
}

fn open_validated_root(root: &Path) -> Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(root)
        .context("cannot open Android image")?;
    Backing::direct(&file).context("invalid Android image")?;
    let mut magic = [0; 2];
    file.read_exact_at(&mut magic, 1024 + 56)?;
    ensure!(
        magic == [0x53, 0xef],
        "Android image must be a raw ext4 filesystem"
    );
    Ok(file)
}

fn run_vm(
    kernel_file: File,
    root_file: File,
    userdata_vol: Option<UserdataVolume>,
    initrd: Vec<u8>,
    cfg: AndroidSpec,
    cpu_profile: CpuProfile,
    shared: Arc<Shared>,
) -> Result<()> {
    unblock_wake_signal()?;
    cpu_profile.apply_current_thread();
    let ram = cfg.mib << 20;
    let dir = cache_dir();
    let disk = Backing::overlay_in(&root_file, dir.as_deref())
        .or_else(|_| Backing::overlay(&root_file))
        .context("cannot create temporary overlay")?;
    let userdata = userdata_vol
        .as_ref()
        .map(|u| Backing::direct(&u.file))
        .transpose()
        .context("invalid persistent userdata image")?;
    let memory = image::load_file(kernel_file, ram, &initrd, true)?;
    let kvm = Kvm::new().context("cannot open /dev/kvm; check virtualization and permissions")?;
    ensure!(
        kvm.get_api_version() == KVM_API_VERSION as i32,
        "unsupported KVM API"
    );
    let vm = kvm.create_vm()?;
    vm.set_tss_address(0xfffb_d000)?;
    vm.set_identity_map_address(0xfffb_c000)?;
    vm.create_irq_chip()?;
    vm.create_pit2(kvm_pit_config {
        flags: KVM_PIT_SPEAKER_DUMMY,
        ..Default::default()
    })?;
    let region = kvm_userspace_memory_region {
        memory_size: ram as u64,
        userspace_addr: memory.get_host_address(GuestAddress(0))? as u64,
        ..Default::default()
    };
    // SAFETY: one contiguous mapping covers all guest RAM. The VM, vCPU, and Bus live on
    // this worker stack and are dropped before memory, including on stop or error.
    unsafe {
        vm.set_user_memory_region(region)?;
    }
    let mut console = serial::attach_streaming(&vm)?;
    let mut cpu = vm.create_vcpu(0)?;
    start_cpu(&kvm, &cpu)?;
    let mut bus = Bus::android_stream(&vm, &memory, disk, userdata, cfg.width, cfg.height)?;

    if let Ok(mut st) = shared.state.lock() {
        *st = SessionState::Booting("Booting Linux kernel...".into());
    }
    if let Ok(mut guard) = shared.tid.lock() {
        // SAFETY: pthread_self returns the current worker thread identifier.
        *guard = Some(unsafe { libc::pthread_self() });
    }
    let _tid_guard = TidGuard(&shared.tid);

    let outcome: Result<()> = 'vm: loop {
        if shared.stop.load(Ordering::Acquire) {
            break Ok(());
        }
        shared.drain_outbound(&mut bus);
        if let Err(e) = bus.flush_console_rx() {
            break Err(e);
        }
        match cpu.run() {
            Ok(VcpuExit::IoOut(port, buf)) if (COM1..COM1 + 8).contains(&port) => {
                for byte in buf {
                    if let Err(e) = console.write((port - COM1) as u8, *byte) {
                        break 'vm Err(e.into());
                    }
                }
            }
            Ok(VcpuExit::IoIn(port, buf)) if (COM1..COM1 + 8).contains(&port) => {
                for b in buf {
                    *b = console.read((port - COM1) as u8);
                }
            }
            Ok(VcpuExit::IoIn(0x71, buf)) => buf.fill(0),
            Ok(VcpuExit::MmioRead(addr, buf)) => bus.read(addr, buf),
            Ok(VcpuExit::MmioWrite(addr, buf)) => {
                if let Err(e) = bus.write(addr, buf) {
                    break Err(e);
                }
                let inbox = bus.take_inbox();
                if !inbox.is_empty() {
                    shared.handle_inbox(inbox);
                }
            }
            Ok(VcpuExit::IoIn(_, buf)) => buf.fill(0xff),
            Ok(VcpuExit::IoOut(_, _)) => {}
            Ok(VcpuExit::Shutdown) => break Ok(()),
            Ok(other) => break Err(anyhow::anyhow!("Android VM exited unexpectedly: {other:?}")),
            Err(e) if e.errno() == libc::EINTR => continue,
            Err(e) => break Err(e).context("KVM_RUN failed"),
        }
    };

    drop(bus);
    let sync_res = userdata_vol
        .as_ref()
        .map_or(Ok(()), |u| u.file.sync_data())
        .context("failed to sync persistent userdata image");
    outcome
        .and(sync_res)
        .with_context(|| format!("Guest serial tail:\n{}", console.writer().tail()))
}

pub struct AndroidSession {
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
    pub spec: AndroidSpec,
    pub userdata_path: Option<PathBuf>,
    pub memory_warning: Option<String>,
    started: Instant,
}

#[derive(Clone)]
pub struct SessionControl {
    shared: Arc<Shared>,
}

impl SessionControl {
    #[cfg(test)]
    pub(super) fn from_shared(shared: Arc<Shared>) -> Self {
        Self { shared }
    }

    fn state_error(&self, op: u8) -> anyhow::Error {
        if let Ok(st) = self.shared.state.lock()
            && let SessionState::Error(err) = &*st
        {
            return anyhow::anyhow!("Android session failed during command (op={op}): {err}");
        }
        anyhow::anyhow!("Android session is not running")
    }

    pub fn exec(&self, op: u8, payload: &[u8], timeout: Duration) -> Result<CommandReply> {
        let mut req_id = self.shared.next_req_id.fetch_add(1, Ordering::Relaxed);
        if req_id == 0 {
            req_id = self.shared.next_req_id.fetch_add(1, Ordering::Relaxed);
        }
        let wire = encode_host(&HostCommand::Exec {
            req_id,
            op,
            payload: payload.to_vec(),
        })?;
        let (tx, rx) = mpsc::sync_channel(1);
        {
            let mut p = self
                .shared
                .pending
                .lock()
                .map_err(|_| anyhow::anyhow!("session command lock poisoned"))?;
            if p.closed || self.shared.stop.load(Ordering::Acquire) {
                return Err(self.state_error(op));
            }
            p.map.insert(req_id, tx);
        }
        if let Err(e) = self
            .shared
            .push_outbound_wait(&wire, timeout.min(Duration::from_secs(5)))
        {
            if let Ok(mut p) = self.shared.pending.lock() {
                p.map.remove(&req_id);
            }
            return Err(e);
        }
        match rx.recv_timeout(timeout) {
            Ok(reply) => Ok(reply),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if let Ok(mut p) = self.shared.pending.lock() {
                    p.map.remove(&req_id);
                }
                bail!(
                    "Android guest command (op={op}) timed out after {}s",
                    timeout.as_secs()
                )
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(self.state_error(op)),
        }
    }

    pub fn list_apps(&self) -> Result<Vec<(String, bool)>> {
        let reply = self.exec(OP_LIST_APPS, &[], Duration::from_secs(15))?;
        ensure!(reply.ok, "listing Android apps failed: {}", reply.body);
        Ok(parse_app_list(&reply.body))
    }

    pub fn launch_app(&self, profile: Profile, pkg: &str) -> Result<String> {
        ensure!(
            games::is_allowed_in_edition(profile, pkg),
            "package {pkg:?} is not allowed in {profile:?} edition"
        );
        if profile == Profile::Lite {
            for other in games::other_lite_packages(pkg) {
                let _ = self.stop_app(other);
            }
        }
        let reply = self.exec(OP_LAUNCH_APP, pkg.as_bytes(), Duration::from_secs(15))?;
        ensure!(reply.ok, "launch {pkg} failed: {}", reply.body);
        Ok(reply.body)
    }

    pub fn stop_app(&self, pkg: &str) -> Result<String> {
        ensure!(games::is_valid_package(pkg), "invalid package name {pkg:?}");
        let reply = self.exec(OP_STOP_APP, pkg.as_bytes(), Duration::from_secs(10))?;
        ensure!(reply.ok, "stop {pkg} failed: {}", reply.body);
        Ok(reply.body)
    }

    pub fn uninstall_app(&self, profile: Profile, pkg: &str) -> Result<String> {
        ensure!(
            games::is_allowed_in_edition(profile, pkg),
            "package {pkg:?} is not allowed in {profile:?} edition"
        );
        let reply = self.exec(OP_UNINSTALL_APP, pkg.as_bytes(), Duration::from_secs(30))?;
        ensure!(reply.ok, "uninstall {pkg} failed: {}", reply.body);
        Ok(reply.body)
    }

    pub fn install_apk(&self, path: &Path) -> Result<String> {
        let _guard = self
            .shared
            .install_lock
            .lock()
            .map_err(|_| anyhow::anyhow!("APK install lock poisoned"))?;
        let mut file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
            .with_context(|| format!("cannot open APK {path:?}"))?;
        let meta = file.metadata()?;
        ensure!(meta.is_file(), "APK path must be a regular file");
        let len = meta.len();
        ensure!(
            len > 4 && len <= MAX_APK_BYTES,
            "APK size out of supported range (5 bytes..512 MiB)"
        );
        let mut magic = [0u8; 4];
        file.read_exact(&mut magic)
            .context("cannot read APK header")?;
        ensure!(
            magic == [0x50, 0x4b, 0x03, 0x04],
            "file is not a valid APK/ZIP archive"
        );
        let begin = self.exec(
            OP_INSTALL_BEGIN,
            &len.to_le_bytes(),
            Duration::from_secs(10),
        )?;
        ensure!(begin.ok, "APK staging failed: {}", begin.body);

        let result = self.stream_and_commit_apk(&mut file, &magic, len);
        if result.is_err() {
            let _ = self.exec(OP_INSTALL_ABORT, &[], Duration::from_secs(3));
        }
        result
    }

    fn stream_and_commit_apk(&self, file: &mut File, magic: &[u8; 4], len: u64) -> Result<String> {
        let mut buf = vec![0u8; APK_CHUNK_BYTES];
        buf[..4].copy_from_slice(magic);
        let rest = file.read(&mut buf[4..])?;
        let first = 4 + rest;
        let mut sent = first as u64;
        let chunk = self.exec(OP_INSTALL_CHUNK, &buf[..first], Duration::from_secs(15))?;
        ensure!(chunk.ok, "APK transfer failed: {}", chunk.body);
        loop {
            let n = file.read(&mut buf)?;
            if n == 0 {
                break;
            }
            sent = sent.saturating_add(n as u64);
            ensure!(sent <= len, "APK changed size during transfer");
            let chunk = self.exec(OP_INSTALL_CHUNK, &buf[..n], Duration::from_secs(15))?;
            ensure!(chunk.ok, "APK transfer failed: {}", chunk.body);
        }
        ensure!(sent == len, "short read while streaming APK");
        let commit = self.exec(OP_INSTALL_COMMIT, &[], Duration::from_secs(90))?;
        ensure!(commit.ok, "APK install failed: {}", commit.body);
        Ok(commit.body)
    }

    pub fn native_bridge_status(&self) -> Result<String> {
        let reply = self.exec(OP_NATIVE_BRIDGE, &[], Duration::from_secs(10))?;
        ensure!(reply.ok, "native bridge query failed: {}", reply.body);
        Ok(reply.body)
    }
}

impl AndroidSession {
    #[must_use]
    pub fn control(&self) -> SessionControl {
        SessionControl {
            shared: Arc::clone(&self.shared),
        }
    }

    pub fn start(kernel: &Path, root: &Path, cfg: SessionConfig) -> Result<Self> {
        install_wake_signal()?;
        let spec = spec_for(cfg.profile, cfg.preset);
        let memory_warning = resources::enforce_headroom(spec.mib)?;
        let root_file = open_validated_root(root)?;
        let root_meta = root_file.metadata()?;
        let userdata_vol = match &cfg.data_dir {
            Some(dir) => {
                let vol = storage::open_userdata(dir, cfg.profile)?;
                let ud_meta = vol.file.metadata()?;
                ensure!(
                    (root_meta.dev(), root_meta.ino()) != (ud_meta.dev(), ud_meta.ino()),
                    "persistent userdata image must not be the same file as the base Android rootfs"
                );
                Some(vol)
            }
            None => None,
        };
        let userdata_path = userdata_vol.as_ref().map(|u| u.path.clone());
        let (kernel_file, initrd) = archive::android_stream(
            kernel,
            spec.width,
            spec.height,
            spec.dpi,
            spec.fps,
            userdata_vol.is_some(),
        )?;
        let shared = Arc::new(Shared::new());
        let worker_shared = Arc::clone(&shared);
        let cpu = cfg.cpu;
        let worker = thread::Builder::new()
            .name("android-kvm".into())
            .spawn(move || {
                let _exit_guard = SessionExitGuard(&worker_shared);
                let res = run_vm(
                    kernel_file,
                    root_file,
                    userdata_vol,
                    initrd,
                    spec,
                    cpu,
                    Arc::clone(&worker_shared),
                );
                if let Ok(mut st) = worker_shared.state.lock() {
                    match res {
                        Ok(()) => *st = SessionState::Stopped,
                        Err(e) => *st = SessionState::Error(format!("{e:#}")),
                    }
                }
            })?;
        Ok(Self {
            shared,
            worker: Some(worker),
            spec,
            userdata_path,
            memory_warning,
            started: Instant::now(),
        })
    }

    #[must_use]
    pub fn elapsed_secs(&self) -> u64 {
        self.started.elapsed().as_secs()
    }

    #[must_use]
    pub fn state(&self) -> SessionState {
        self.shared
            .state
            .lock()
            .map(|s| s.clone())
            .unwrap_or(SessionState::Stopped)
    }

    #[must_use]
    pub fn frame_seq(&self) -> u64 {
        self.shared.frame_seq.load(Ordering::Acquire)
    }

    #[must_use]
    pub fn latest_frame(&self) -> Option<Frame> {
        self.shared
            .frame
            .lock()
            .ok()
            .and_then(|f| f.as_ref().map(|(_, frame)| frame.clone()))
    }

    #[must_use]
    pub fn latest_frame_since(&self, last_seq: u64) -> Option<(u64, Frame)> {
        if self.frame_seq() == last_seq {
            return None;
        }
        self.shared.frame.lock().ok().and_then(|slot| {
            let (seq, frame) = slot.as_ref()?;
            (*seq != last_seq).then(|| (*seq, frame.clone()))
        })
    }

    pub fn send_touch(&self, action: TouchAction, x: u32, y: u32) {
        let clamped_x = x.min(self.spec.width.saturating_sub(1));
        let clamped_y = y.min(self.spec.height.saturating_sub(1));
        if let Ok(bytes) = encode_host(&HostCommand::Touch {
            action,
            x: clamped_x,
            y: clamped_y,
        }) {
            let _ = self.shared.try_push_outbound(&bytes);
        }
    }

    pub fn send_key(&self, code: u32, pressed: bool) {
        if let Ok(bytes) = encode_host(&HostCommand::Key { code, pressed }) {
            let _ = self.shared.try_push_outbound(&bytes);
        }
    }

    pub fn send_nav(&self, nav: NavKey) {
        if let Ok(bytes) = encode_host(&HostCommand::Nav(nav)) {
            let _ = self.shared.try_push_outbound(&bytes);
        }
    }

    pub fn list_apps(&self) -> Result<Vec<(String, bool)>> {
        self.control().list_apps()
    }

    pub fn launch_app(&self, profile: Profile, pkg: &str) -> Result<String> {
        self.control().launch_app(profile, pkg)
    }

    pub fn install_apk(&self, path: &Path) -> Result<String> {
        self.control().install_apk(path)
    }

    pub fn uninstall_app(&self, profile: Profile, pkg: &str) -> Result<String> {
        self.control().uninstall_app(profile, pkg)
    }

    pub fn native_bridge_status(&self) -> Result<String> {
        self.control().native_bridge_status()
    }

    pub fn stop(&mut self) {
        if self.userdata_path.is_some() && matches!(self.state(), SessionState::Running { .. }) {
            let _ = self
                .control()
                .exec(OP_SYNC, &[], Duration::from_millis(2500));
        }
        self.shared.stop.store(true, Ordering::Release);
        if let Some(handle) = self.worker.take() {
            while !handle.is_finished() {
                self.shared.kick();
                thread::sleep(Duration::from_millis(5));
            }
            let _ = handle.join();
        }
    }
}

impl Drop for AndroidSession {
    fn drop(&mut self) {
        self.stop();
    }
}

#[must_use]
pub fn parse_app_list(body: &str) -> Vec<(String, bool)> {
    let mut apps = Vec::new();
    for line in body.lines() {
        let Some((tag, pkg)) = line.split_once('|') else {
            continue;
        };
        let pkg = pkg.trim();
        if !games::is_valid_package(pkg) || apps.iter().any(|(p, _)| p == pkg) {
            continue;
        }
        apps.push((pkg.to_owned(), tag.trim() == "3"));
    }
    apps
}
