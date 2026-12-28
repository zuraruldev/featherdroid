use super::{
    channel::{ConsoleInbox, Frame, HostCommand, NavKey, TouchAction, encode_host},
    devices::{Backing, Bus, archive},
    image, serial, start_cpu,
};
use anyhow::{Context, Result, bail, ensure};
use featherdroid::Profile;
use kvm_bindings::{
    KVM_API_VERSION, KVM_PIT_SPEAKER_DUMMY, kvm_pit_config, kvm_userspace_memory_region,
};
use kvm_ioctls::{Kvm, VcpuExit};
use std::{
    collections::VecDeque,
    fs::{DirBuilder, File, OpenOptions},
    io::Write,
    os::unix::fs::{DirBuilderExt, FileExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use vm_memory::{GuestAddress, GuestMemoryBackend};

const COM1: u16 = 0x3f8;
const MAX_OUTBOUND_QUEUE: usize = 256 << 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AndroidSpec {
    pub mib: usize,
    pub width: u32,
    pub height: u32,
    pub dpi: u32,
    pub fps: u32,
}

#[must_use]
pub fn spec(profile: Profile) -> AndroidSpec {
    match profile {
        Profile::Lite => AndroidSpec {
            mib: 1536,
            width: 640,
            height: 360,
            dpi: 160,
            fps: 15,
        },
        Profile::General => AndroidSpec {
            mib: 2048,
            width: 960,
            height: 540,
            dpi: 200,
            fps: 30,
        },
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionState {
    Booting(String),
    Running { status: String, frames: u64 },
    Error(String),
    Stopped,
}

struct Shared {
    stop: AtomicBool,
    // Mutex guarantees worker cannot exit until it clears tid, preventing pthread_kill races.
    tid: Mutex<Option<libc::pthread_t>>,
    frame_seq: AtomicU64,
    outbound: Mutex<VecDeque<u8>>,
    frame: Mutex<Option<(u64, Frame)>>,
    state: Mutex<SessionState>,
}

struct TidGuard<'a>(&'a Mutex<Option<libc::pthread_t>>);
impl Drop for TidGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.0.lock() {
            *guard = None;
        }
    }
}

impl Shared {
    fn new() -> Self {
        Self {
            stop: AtomicBool::new(false),
            tid: Mutex::new(None),
            frame_seq: AtomicU64::new(0),
            outbound: Mutex::new(VecDeque::new()),
            frame: Mutex::new(None),
            state: Mutex::new(SessionState::Booting("Opening Android image...".into())),
        }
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

    fn push_outbound(&self, bytes: &[u8]) {
        if let Ok(mut q) = self.outbound.lock()
            && q.len().saturating_add(bytes.len()) <= MAX_OUTBOUND_QUEUE
        {
            q.extend(bytes);
        }
        self.kick();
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

    fn handle_inbox(&self, inbox: ConsoleInbox) {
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

fn overlay_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|h| h.join(".cache"))
        })?;
    let dir = base.join("featherdroid");
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)
        .ok()?;
    let meta = std::fs::symlink_metadata(&dir).ok()?;
    // SAFETY: geteuid has no preconditions.
    let euid = unsafe { libc::geteuid() };
    (meta.file_type().is_dir() && !meta.file_type().is_symlink() && meta.uid() == euid)
        .then_some(dir)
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
    initrd: Vec<u8>,
    cfg: AndroidSpec,
    shared: Arc<Shared>,
) -> Result<()> {
    unblock_wake_signal()?;
    let ram = cfg.mib << 20;
    let dir = overlay_dir();
    let disk = Backing::overlay_in(&root_file, dir.as_deref())
        .or_else(|_| Backing::overlay(&root_file))
        .context("cannot create temporary overlay")?;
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
    let mut bus = Bus::android_stream(&vm, &memory, disk, cfg.width, cfg.height)?;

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

    outcome.with_context(|| format!("Guest serial tail:\n{}", console.writer().tail()))
}

pub struct AndroidSession {
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
    pub spec: AndroidSpec,
    started: Instant,
}

impl AndroidSession {
    pub fn start(kernel: &Path, root: &Path, profile: Profile) -> Result<Self> {
        install_wake_signal()?;
        let cfg = spec(profile);
        let root_file = open_validated_root(root)?;
        let (kernel_file, initrd) =
            archive::android_stream(kernel, cfg.width, cfg.height, cfg.dpi, cfg.fps)?;
        let shared = Arc::new(Shared::new());
        let worker_shared = Arc::clone(&shared);
        let worker = thread::Builder::new()
            .name("android-kvm".into())
            .spawn(move || {
                let res = run_vm(
                    kernel_file,
                    root_file,
                    initrd,
                    cfg,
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
            spec: cfg,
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
            self.shared.push_outbound(&bytes);
        }
    }

    pub fn send_key(&self, code: u32, pressed: bool) {
        if let Ok(bytes) = encode_host(&HostCommand::Key { code, pressed }) {
            self.shared.push_outbound(&bytes);
        }
    }

    pub fn send_nav(&self, nav: NavKey) {
        if let Ok(bytes) = encode_host(&HostCommand::Nav(nav)) {
            self.shared.push_outbound(&bytes);
        }
    }

    pub fn stop(&mut self) {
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

pub fn write_ppm(path: &Path, frame: &Frame) -> Result<()> {
    let expected = (frame.width as usize)
        .checked_mul(frame.height as usize)
        .and_then(|n| n.checked_mul(4))
        .context("screenshot dimensions overflow")?;
    ensure!(
        frame.pixels.len() == expected,
        "screenshot buffer length mismatch"
    );
    let rgb_len = (frame.width as usize)
        .checked_mul(frame.height as usize)
        .and_then(|n| n.checked_mul(3))
        .context("screenshot RGB size overflow")?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .context("cannot create screenshot; choose an unused path")?;
    write!(file, "P6\n{} {}\n255\n", frame.width, frame.height)?;
    let mut rgb = Vec::with_capacity(rgb_len);
    for px in frame.pixels.as_chunks::<4>().0 {
        rgb.extend_from_slice(&px[..3]);
    }
    file.write_all(&rgb)?;
    Ok(())
}

#[must_use]
pub fn frame_is_non_blank(frame: &Frame) -> bool {
    let mut first = None;
    let mut bright = 0usize;
    let mut distinct = false;
    for px in frame.pixels.as_chunks::<4>().0 {
        let rgb = [px[0], px[1], px[2]];
        if rgb[0] >= 80 || rgb[1] >= 80 || rgb[2] >= 80 {
            bright += 1;
        }
        match first {
            None => first = Some(rgb),
            Some(prev) if prev != rgb => distinct = true,
            _ => {}
        }
        if bright > 64 && distinct {
            return true;
        }
    }
    false
}

#[must_use]
pub fn frames_differ_significantly(a: &Frame, b: &Frame) -> bool {
    if a.width != b.width || a.height != b.height || a.pixels.len() != b.pixels.len() {
        return true;
    }
    let total = (a.width as usize) * (a.height as usize);
    let changed = a
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .zip(b.pixels.as_chunks::<4>().0.iter())
        .filter(|(p, q)| p[0] != q[0] || p[1] != q[1] || p[2] != q[2])
        .count();
    changed * 50 > total
}

fn wait_for_change(
    session: &AndroidSession,
    before: &Frame,
    seq_before: u64,
    timeout: Duration,
) -> Result<bool> {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        match session.state() {
            SessionState::Error(err) => bail!("Android stream session failed: {err}"),
            SessionState::Stopped => bail!("Android stream session stopped early"),
            SessionState::Running { .. } | SessionState::Booting(_) => {}
        }
        if session.frame_seq() > seq_before
            && let Some(cur) = session.latest_frame()
            && frames_differ_significantly(before, &cur)
        {
            return Ok(true);
        }
        thread::sleep(Duration::from_millis(100));
    }
    Ok(false)
}

pub fn frame_check(
    profile: Profile,
    kernel: &Path,
    root: &Path,
    screenshot: Option<&Path>,
) -> Result<()> {
    let start = Instant::now();
    let deadline = Duration::from_secs(180);
    let mut session = AndroidSession::start(kernel, root, profile)?;
    let mut ready_frame: Option<Frame> = None;
    let mut boot_ready = false;

    while start.elapsed() < deadline {
        match session.state() {
            SessionState::Error(err) => bail!("Android stream session failed: {err}"),
            SessionState::Stopped => bail!("Android stream session stopped early"),
            SessionState::Running { status, frames } => {
                if status == "Android 12 ready" {
                    boot_ready = true;
                }
                if frames > 0
                    && boot_ready
                    && let Some(frame) = session.latest_frame()
                    && frame_is_non_blank(&frame)
                {
                    ready_frame = Some(frame);
                    break;
                }
            }
            SessionState::Booting(_) => {}
        }
        thread::sleep(Duration::from_millis(100));
    }

    let first_frame = ready_frame.context("timed out waiting for non-blank Android 12 frame")?;
    thread::sleep(Duration::from_millis(3500));
    let before_frame = session.latest_frame().unwrap_or(first_frame);
    let seq_before = session.frame_seq();
    let tx = session.spec.width * 34 / 100;
    let ty = session.spec.height * 71 / 100;
    session.send_touch(TouchAction::Down, tx, ty);
    thread::sleep(Duration::from_millis(80));
    session.send_touch(TouchAction::Up, tx, ty);

    let mut changed = wait_for_change(&session, &before_frame, seq_before, Duration::from_secs(5))?;
    if !changed {
        session.send_nav(NavKey::Recents);
        changed = wait_for_change(&session, &before_frame, seq_before, Duration::from_secs(4))?;
    }
    ensure!(
        changed,
        "Android display did not visibly respond to touch/nav input"
    );

    thread::sleep(Duration::from_millis(500));
    let final_frame = session.latest_frame().unwrap_or(before_frame);
    let total_frames = session.frame_seq();
    if let Some(path) = screenshot {
        write_ppm(path, &final_frame)?;
    }
    let stop_start = Instant::now();
    session.stop();
    let stop_ms = stop_start.elapsed().as_millis();
    println!(
        "{profile:?}: KVM, {} MiB guest, {}x{} Android 12 frames={} (post-input={}) in {} ms, clean stop in {} ms",
        session.spec.mib,
        final_frame.width,
        final_frame.height,
        seq_before,
        total_frames,
        start.elapsed().as_millis(),
        stop_ms,
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_non_blank_frames_and_protects_screenshot_files() -> Result<()> {
        let blank = Frame {
            width: 64,
            height: 64,
            pixels: vec![0; 64 * 64 * 4],
        };
        assert!(!frame_is_non_blank(&blank));
        let dim = Frame {
            width: 64,
            height: 64,
            pixels: [12, 20, 30, 255].repeat(64 * 64),
        };
        assert!(!frame_is_non_blank(&dim));
        let solid = Frame {
            width: 64,
            height: 64,
            pixels: [120, 140, 160, 255].repeat(64 * 64),
        };
        assert!(!frame_is_non_blank(&solid));
        let mut varied = solid.clone();
        varied.pixels[0..4].copy_from_slice(&[250, 250, 250, 255]);
        assert!(frame_is_non_blank(&varied));
        assert!(!frames_differ_significantly(&solid, &varied));
        assert!(frames_differ_significantly(&blank, &varied));

        let tmp = tempfile::tempdir()?;
        let out = tmp.path().join("shot.ppm");
        write_ppm(&out, &varied)?;
        assert!(std::fs::read(&out)?.starts_with(b"P6\n64 64\n255\n"));
        assert!(write_ppm(&out, &varied).is_err());
        let bad = Frame {
            width: 64,
            height: 64,
            pixels: vec![0; 10],
        };
        assert!(write_ppm(&tmp.path().join("bad.ppm"), &bad).is_err());

        // Shared inbox publishes frame before sequence and updates running state cleanly.
        let shared = Shared::new();
        shared.handle_inbox(ConsoleInbox {
            status: Some("Android 12 ready".into()),
            frame: Some(varied),
        });
        assert_eq!(shared.frame_seq.load(Ordering::Acquire), 1);
        assert!(matches!(
            *shared.state.lock().unwrap(),
            SessionState::Running { frames: 1, .. }
        ));
        Ok(())
    }
}
