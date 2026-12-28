//! Static KVM guest init. All module, mount, and IPC operations happen inside the VM.
use std::{
    ffi::{CStr, CString, c_char, c_int, c_long, c_ulong, c_void},
    fs::{self, DirBuilder, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    os::unix::{
        fs::{DirBuilderExt, FileExt, OpenOptionsExt},
        io::{AsRawFd, FromRawFd},
        net::UnixStream,
        process::CommandExt,
    },
    path::Path,
    process::Command,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

const SYS_FINIT_MODULE: c_long = 313;
const MODULE_INIT_COMPRESSED_FILE: c_int = 4;
const MS_BIND: c_ulong = 4096;
const MS_MOVE: c_ulong = 8192;
const TCGETS: c_ulong = 0x5401;
const TCSETS: c_ulong = 0x5402;
const SOL_SOCKET: c_int = 1;
const SCM_RIGHTS: c_int = 1;
const MSG_CTRUNC: c_int = 0x8;
const MSG_CMSG_CLOEXEC: c_int = 0x4000_0000;
const O_DIRECTORY: c_int = 0x10000;
const O_NOFOLLOW: c_int = 0x20000;
const O_NONBLOCK: c_int = 0x800;
const INPUT_MAJOR: u64 = 13;
const AID_SYSTEM: u32 = 1000;
const AID_INPUT: u32 = 1004;

const MAGIC: [u8; 4] = *b"FDCH";
const KIND_STATUS: u8 = 1;
const KIND_FRAME: u8 = 2;
const KIND_REPLY: u8 = 3;
const KIND_TOUCH: u8 = 10;
const KIND_KEY: u8 = 11;
const KIND_NAV: u8 = 12;
const KIND_CMD: u8 = 13;

const OP_LIST_APPS: u8 = 1;
const OP_LAUNCH_APP: u8 = 2;
const OP_STOP_APP: u8 = 3;
const OP_INSTALL_BEGIN: u8 = 4;
const OP_INSTALL_CHUNK: u8 = 5;
const OP_INSTALL_COMMIT: u8 = 6;
const OP_UNINSTALL_APP: u8 = 7;
const OP_NATIVE_BRIDGE: u8 = 8;
const OP_SYNC: u8 = 9;
const OP_INSTALL_ABORT: u8 = 10;

const MAX_CMD_PAYLOAD: usize = 64 << 10;
const MAX_APK_BYTES: u64 = 512 << 20;
const STAGING_DIR: &str = "/data/local/fd-staging";
const STAGING_APK: &str = "/data/local/fd-staging/install.apk";

const EV_SYN: u16 = 0;
const EV_KEY: u16 = 1;
const EV_ABS: u16 = 3;
const SYN_REPORT: u16 = 0;
const ABS_MT_POSITION_X: u16 = 0x35;
const ABS_MT_POSITION_Y: u16 = 0x36;
const BTN_TOUCH: u16 = 0x14a;

/// Matches Linux x86-64 kernel `struct termios` (36 bytes) for `TCGETS`/`TCSETS`.
#[repr(C)]
struct KernelTermios {
    c_iflag: u32,
    c_oflag: u32,
    c_cflag: u32,
    c_lflag: u32,
    c_line: u8,
    c_cc: [u8; 19],
}

#[repr(C)]
struct IoVec {
    iov_base: *mut c_void,
    iov_len: usize,
}

#[repr(C)]
struct MsgHdr {
    msg_name: *mut c_void,
    msg_namelen: u32,
    _pad0: u32,
    msg_iov: *mut IoVec,
    msg_iovlen: usize,
    msg_control: *mut c_void,
    msg_controllen: usize,
    msg_flags: c_int,
    _pad1: u32,
}

#[repr(C)]
struct CMsgHdr {
    cmsg_len: usize,
    cmsg_level: c_int,
    cmsg_type: c_int,
}

#[repr(C)]
struct InputEvent {
    tv_sec: i64,
    tv_usec: i64,
    kind: u16,
    code: u16,
    value: i32,
}

unsafe extern "C" {
    fn mount(
        source: *const c_char,
        target: *const c_char,
        kind: *const c_char,
        flags: c_ulong,
        data: *const c_void,
    ) -> c_int;
    fn syscall(number: c_long, ...) -> c_long;
    fn chroot(path: *const c_char) -> c_int;
    fn fork() -> c_int;
    fn ioctl(fd: c_int, request: c_ulong, ...) -> c_int;
    fn recvmsg(fd: c_int, msg: *mut MsgHdr, flags: c_int) -> isize;
    fn close(fd: c_int) -> c_int;
    fn mknod(path: *const c_char, mode: u32, dev: u64) -> c_int;
    fn fchmod(fd: c_int, mode: u32) -> c_int;
    fn fchown(fd: c_int, owner: u32, group: u32) -> c_int;
}

fn check(ok: bool, what: &str) {
    if !ok {
        panic!("{what}: {}", io::Error::last_os_error());
    }
}

fn mount_guest(source: &CStr, target: &CStr, fs: &CStr, flags: c_ulong) {
    // SAFETY: all strings live until mount returns; these filesystems accept null options.
    check(
        unsafe {
            mount(
                source.as_ptr(),
                target.as_ptr(),
                fs.as_ptr(),
                flags,
                std::ptr::null(),
            )
        } == 0,
        "guest mount",
    );
}

fn load(name: &str, options: &CStr) {
    let file = File::open(format!("/{name}.ko.zst")).unwrap();
    // SAFETY: x86-64 finit_module, compressed file flag, open descriptor and C string.
    check(
        unsafe {
            syscall(
                SYS_FINIT_MODULE,
                file.as_raw_fd(),
                options.as_ptr(),
                MODULE_INIT_COMPRESSED_FILE,
            )
        } == 0,
        name,
    );
}

#[derive(Clone, Copy)]
struct StreamConfig {
    width: u32,
    height: u32,
    dpi: u32,
    fps: u32,
    userdata: bool,
}

fn read_stream_config() -> Option<StreamConfig> {
    let text = fs::read_to_string("/stream").ok()?;
    let mut parts = text.split_whitespace();
    let cfg = StreamConfig {
        width: parts.next()?.parse().ok()?,
        height: parts.next()?.parse().ok()?,
        dpi: parts.next()?.parse().ok()?,
        fps: parts.next()?.parse().ok()?,
        userdata: parts.next().is_some_and(|v| v == "1"),
    };
    if !(64..=1920).contains(&cfg.width)
        || !(64..=1080).contains(&cfg.height)
        || !(80..=640).contains(&cfg.dpi)
        || !(1..=60).contains(&cfg.fps)
    {
        return None;
    }
    Some(cfg)
}

fn root(stream: Option<StreamConfig>) {
    mount_guest(c"devtmpfs", c"/dev", c"devtmpfs", 0);
    mount_guest(c"proc", c"/proc", c"proc", 0);
    mount_guest(c"sysfs", c"/sys", c"sysfs", 0);
    let kernel = fs::read_to_string("/proc/sys/kernel/osrelease").unwrap();
    println!("\nFEATHERDROID_RELEASE {}", kernel.trim());
    for name in fs::read_to_string("/modules").unwrap().lines() {
        if name != "virtio_mmio" {
            load(name, c"");
        }
    }
    let mmio = match stream {
        Some(cfg) if cfg.userdata => {
            c"device=4K@0xd0000000:5 device=4K@0xd0001000:10 device=4K@0xd0002000:11"
        }
        Some(_) => c"device=4K@0xd0000000:5 device=4K@0xd0001000:10",
        None => c"device=4K@0xd0000000:5",
    };
    load("virtio_mmio", mmio);
    fs::create_dir("/android").unwrap();
    mount_guest(c"/dev/vda", c"/android", c"ext4", 0);
    if stream.is_some_and(|c| c.userdata) {
        fs::create_dir_all("/android/data").unwrap();
        mount_guest(c"/dev/vdb", c"/android/data", c"ext4", 0);
        let dir = OpenOptions::new()
            .read(true)
            .custom_flags(O_DIRECTORY | O_NOFOLLOW | O_NONBLOCK)
            .open("/android/data")
            .unwrap();
        // SAFETY: live owned directory fd for mounted /android/data; match ReDroid 0771 system:system.
        unsafe {
            check(
                fchown(dir.as_raw_fd(), AID_SYSTEM, AID_SYSTEM) == 0,
                "data fchown",
            );
            check(fchmod(dir.as_raw_fd(), 0o771) == 0, "data fchmod");
        }
    }
    mount_guest(c"/dev", c"/android/dev", c"none", MS_BIND);
    std::env::set_current_dir("/android").unwrap();
    mount_guest(c".", c"/", c"none", MS_MOVE);
    // SAFETY: relative to the mounted guest root above, with a NUL-terminated path.
    check(unsafe { chroot(c".".as_ptr()) } == 0, "guest root");
    std::env::set_current_dir("/").unwrap();
}

fn run_android_cmd(program: &str, args: &[&str]) -> (bool, String) {
    match Command::new(program)
        .args(args)
        .env("PATH", "/system/bin:/vendor/bin")
        .env("ANDROID_ROOT", "/system")
        .env("ANDROID_DATA", "/data")
        .output()
    {
        Ok(out) => {
            let mut text = String::from_utf8_lossy(&out.stdout).trim().to_owned();
            let err = String::from_utf8_lossy(&out.stderr).trim().to_owned();
            if !err.is_empty() {
                if !text.is_empty() {
                    text.push('\n');
                }
                text.push_str(&err);
            }
            (out.status.success(), text)
        }
        Err(e) => (false, format!("{program}: {e}")),
    }
}

fn query(program: &str, args: &[&str]) -> Option<String> {
    let (ok, out) = run_android_cmd(program, args);
    ok.then_some(out)
}

fn property(name: &str) -> String {
    query("/system/bin/getprop", &[name]).unwrap_or_default()
}

fn observe_headless() -> ! {
    let start = Instant::now();
    let mut prev = String::new();
    while start.elapsed().as_secs() < 165 {
        std::thread::sleep(Duration::from_secs(1));
        let release = property("ro.build.version.release");
        let boot = property("sys.boot_completed");
        let state = format!(
            "release={release} zygote={} surfaceflinger={} boot={boot}",
            property("init.svc.zygote"),
            property("init.svc.surfaceflinger")
        );
        if prev != state {
            println!("\nFD_PROGRESS {state}");
            prev = state;
        }
        if release == "12"
            && boot == "1"
            && query(
                "/system/bin/cmd",
                &["package", "list", "packages", "android"],
            )
            .is_some_and(|list| list.lines().any(|s| s == "package:android"))
        {
            println!(
                "\nFD_ANDROID_RELEASE {release}\nFD_ANDROID_BOOT {boot}\nFD_ANDROID_PACKAGE android"
            );
            std::process::exit(0);
        }
    }
    println!("\nFD_ANDROID_FAILED");
    std::process::exit(1)
}

fn make_raw(fd: c_int) -> io::Result<()> {
    let mut t = KernelTermios {
        c_iflag: 0,
        c_oflag: 0,
        c_cflag: 0,
        c_lflag: 0,
        c_line: 0,
        c_cc: [0; 19],
    };
    // SAFETY: KernelTermios matches the 36-byte Linux x86-64 kernel struct termios.
    if unsafe { ioctl(fd, TCGETS, &mut t) } != 0 {
        return Err(io::Error::last_os_error());
    }
    t.c_iflag = 0;
    t.c_oflag = 0;
    t.c_lflag = 0;
    t.c_cc[5] = 0; // VTIME
    t.c_cc[6] = 1; // VMIN
    // SAFETY: KernelTermios is initialized from TCGETS and valid for TCSETS.
    if unsafe { ioctl(fd, TCSETS, &t) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn send_packet(tx: &Mutex<File>, kind: u8, payload: &[u8]) -> io::Result<()> {
    let len = u32::try_from(payload.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "payload too large"))?;
    let mut header = [0u8; 12];
    header[0..4].copy_from_slice(&MAGIC);
    header[4] = kind;
    header[8..12].copy_from_slice(&len.to_le_bytes());
    let mut file = tx
        .lock()
        .map_err(|_| io::Error::other("console lock poisoned"))?;
    file.write_all(&header)?;
    file.write_all(payload)?;
    file.flush()
}

fn send_status(tx: &Mutex<File>, msg: &str) {
    let _ = send_packet(tx, KIND_STATUS, msg.as_bytes());
}

fn send_reply(tx: &Mutex<File>, req_id: u32, ok: bool, body: &str) {
    let max = 200 << 10;
    let trimmed = if body.len() <= max {
        body.as_bytes()
    } else {
        let mut end = max;
        while end > 0 && !body.is_char_boundary(end) {
            end -= 1;
        }
        let slice = &body[..end];
        slice
            .rfind('\n')
            .map_or(slice.as_bytes(), |nl| &slice.as_bytes()[..nl])
    };
    let mut payload = Vec::with_capacity(8 + trimmed.len());
    payload.extend_from_slice(&req_id.to_le_bytes());
    payload.push(u8::from(ok));
    payload.extend_from_slice(&[0, 0, 0]);
    payload.extend_from_slice(trimmed);
    let _ = send_packet(tx, KIND_REPLY, &payload);
}

fn close_cmsg_fds(control: &[u8], used: usize, keep_index: Option<usize>) -> Option<c_int> {
    let align = size_of::<usize>();
    let mut off = 0usize;
    let mut kept = None;
    let mut fd_idx = 0usize;
    while used.saturating_sub(off) >= size_of::<CMsgHdr>() {
        // SAFETY: off is usize-aligned and within control[..used].
        let hdr = unsafe { std::ptr::read_unaligned(control.as_ptr().add(off).cast::<CMsgHdr>()) };
        if hdr.cmsg_len < size_of::<CMsgHdr>() || hdr.cmsg_len > used - off {
            break;
        }
        if hdr.cmsg_level == SOL_SOCKET && hdr.cmsg_type == SCM_RIGHTS {
            let data_bytes = hdr.cmsg_len - size_of::<CMsgHdr>();
            let count = data_bytes / size_of::<c_int>();
            for i in 0..count {
                let ptr = unsafe {
                    control
                        .as_ptr()
                        .add(off + size_of::<CMsgHdr>() + i * size_of::<c_int>())
                        .cast::<c_int>()
                };
                // SAFETY: ptr lies strictly within control[..off + hdr.cmsg_len].
                let fd = unsafe { std::ptr::read_unaligned(ptr) };
                if Some(fd_idx) == keep_index && fd >= 0 && kept.is_none() {
                    kept = Some(fd);
                } else if fd >= 0 {
                    // SAFETY: closing excess freshly-received SCM_RIGHTS fd to prevent leaks.
                    unsafe {
                        let _ = close(fd);
                    }
                }
                fd_idx += 1;
            }
        }
        let step = (hdr.cmsg_len + align - 1) & !(align - 1);
        if step == 0 || step > used - off {
            break;
        }
        off += step;
    }
    kept
}

fn recv_fd(sock: &UnixStream) -> io::Result<File> {
    let mut byte = [0u8; 1];
    let mut iov = IoVec {
        iov_base: byte.as_mut_ptr().cast(),
        iov_len: 1,
    };
    let mut control = [0u64; 8];
    let mut msg = MsgHdr {
        msg_name: std::ptr::null_mut(),
        msg_namelen: 0,
        _pad0: 0,
        msg_iov: &mut iov,
        msg_iovlen: 1,
        msg_control: control.as_mut_ptr().cast(),
        msg_controllen: size_of_val(&control),
        msg_flags: 0,
        _pad1: 0,
    };
    let n = loop {
        // SAFETY: msg, iov, byte, and aligned control buffer live throughout recvmsg;
        // MSG_CMSG_CLOEXEC ensures received fds are not inherited by child processes.
        let r = unsafe { recvmsg(sock.as_raw_fd(), &mut msg, MSG_CMSG_CLOEXEC) };
        if r < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
            continue;
        }
        break r;
    };
    if n <= 0 {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "recvmsg failed",
        ));
    }
    let ctrl_len = msg.msg_controllen.min(size_of_val(&control));
    // SAFETY: control is [u64; 8] = 64 initialized bytes, valid to view as &[u8].
    let ctrl_bytes =
        unsafe { std::slice::from_raw_parts(control.as_ptr().cast::<u8>(), size_of_val(&control)) };
    if msg.msg_flags & MSG_CTRUNC != 0 {
        let _ = close_cmsg_fds(ctrl_bytes, ctrl_len, None);
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "truncated control message",
        ));
    }
    let fd = close_cmsg_fds(ctrl_bytes, ctrl_len, Some(0))
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "missing SCM_RIGHTS fd"))?;
    // SAFETY: fd was freshly received via SCM_RIGHTS with CLOEXEC and is uniquely owned here.
    Ok(unsafe { File::from_raw_fd(fd) })
}

fn write_ev(file: &mut File, kind: u16, code: u16, value: i32) -> io::Result<()> {
    let ev = InputEvent {
        tv_sec: 0,
        tv_usec: 0,
        kind,
        code,
        value,
    };
    // SAFETY: InputEvent is #[repr(C)] with fixed scalar fields and no padding holes.
    let bytes = unsafe {
        std::slice::from_raw_parts(
            (&ev as *const InputEvent).cast::<u8>(),
            size_of::<InputEvent>(),
        )
    };
    file.write_all(bytes)
}

fn connect_retry(path: &str, stop: &AtomicBool) -> Option<UnixStream> {
    while !stop.load(Ordering::Acquire) {
        if let Ok(stream) = UnixStream::connect(path) {
            return Some(stream);
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    None
}

fn copy_frame_from_memfd(
    memfd: &File,
    handle: &[u8; 64],
    w: usize,
    h: usize,
    raw: &mut Vec<u8>,
    packet: &mut [u8],
) -> bool {
    let Ok(meta) = memfd.metadata() else {
        return false;
    };
    let Ok(file_len) = usize::try_from(meta.len()) else {
        return false;
    };
    let Ok(offset) = usize::try_from(i32::from_le_bytes(handle[0x1c..0x20].try_into().unwrap()))
    else {
        return false;
    };
    let stride_raw = i32::from_le_bytes(handle[0x28..0x2c].try_into().unwrap()).max(0) as usize;
    let packed_row = w * 4;
    let packed_len = packed_row * h;
    let max_row = packed_row.saturating_mul(2);
    let mut row_bytes = if (packed_row..=max_row).contains(&stride_raw) {
        stride_raw
    } else if stride_raw >= w && stride_raw.saturating_mul(4) <= max_row {
        stride_raw * 4
    } else {
        packed_row
    };
    let fits = |rb: usize| {
        rb.checked_mul(h)
            .and_then(|total| offset.checked_add(total))
            .is_some_and(|end| end <= file_len)
    };
    if !fits(row_bytes) {
        row_bytes = packed_row;
        if !fits(row_bytes) {
            return false;
        }
    }
    if row_bytes == packed_row {
        memfd
            .read_exact_at(&mut packet[16..16 + packed_len], offset as u64)
            .is_ok()
    } else {
        let total = row_bytes * h;
        raw.resize(total, 0);
        if memfd.read_exact_at(raw, offset as u64).is_err() {
            return false;
        }
        for row in 0..h {
            let src = row * row_bytes;
            let dst = 16 + row * packed_row;
            packet[dst..dst + packed_row].copy_from_slice(&raw[src..src + packed_row]);
        }
        true
    }
}

fn stream_frames(cfg: StreamConfig, tx: Arc<Mutex<File>>, stop: Arc<AtomicBool>) {
    let w = cfg.width as usize;
    let h = cfg.height as usize;
    let packed_row = w * 4;
    let packed_len = packed_row * h;
    let mut handle = [0u8; 64];
    let mut raw = Vec::new();
    let mut packet = vec![0u8; 16 + packed_len];
    packet[0..4].copy_from_slice(&cfg.width.to_le_bytes());
    packet[4..8].copy_from_slice(&cfg.height.to_le_bytes());
    packet[8..12].copy_from_slice(&(packed_row as u32).to_le_bytes());
    packet[12..16].copy_from_slice(&0u32.to_le_bytes());

    while !stop.load(Ordering::Acquire) {
        let Some(mut sock) = connect_retry("/ipc/hwcomposer.sock", &stop) else {
            break;
        };
        send_status(&tx, "Display connected");
        while !stop.load(Ordering::Acquire) {
            if sock.read_exact(&mut handle).is_err() {
                break;
            }
            let Ok(memfd) = recv_fd(&sock) else {
                break;
            };
            let read_ok = copy_frame_from_memfd(&memfd, &handle, w, h, &mut raw, &mut packet);
            drop(memfd);
            if sock.write_all(b"ACK").is_err() {
                break;
            }
            if read_ok && send_packet(&tx, KIND_FRAME, &packet).is_err() {
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

fn makedev(major: u64, minor: u64) -> u64 {
    ((major & 0xfff) << 8)
        | (minor & 0xff)
        | ((major & 0xffff_f000) << 32)
        | ((minor & 0xffff_ff00) << 12)
}

fn ensure_uinput_devnode() {
    let Ok(entries) = fs::read_dir("/sys/class/input") else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        let Some(suffix) = name_str.strip_prefix("event") else {
            continue;
        };
        if suffix.is_empty() || !suffix.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let dev_name = fs::read_to_string(entry.path().join("device/name")).unwrap_or_default();
        if dev_name.trim() != "redroid vinput" {
            continue;
        }
        let dev_path = format!("/dev/input/{name_str}");
        if Path::new(&dev_path).exists() {
            continue;
        }
        let Ok(dev_nums) = fs::read_to_string(entry.path().join("dev")) else {
            continue;
        };
        let mut parts = dev_nums.trim().split(':');
        let (Some(maj), Some(min)) = (
            parts.next().and_then(|s| s.parse::<u64>().ok()),
            parts.next().and_then(|s| s.parse::<u64>().ok()),
        ) else {
            continue;
        };
        if maj != INPUT_MAJOR {
            continue;
        }
        let _ = fs::create_dir_all("/dev/input");
        let Ok(cpath) = CString::new(dev_path.as_str()) else {
            continue;
        };
        // SAFETY: cpath is a valid NUL-terminated path under /dev/input; creates the character
        // device node with 0660 and sets root:input ownership via the opened non-symlink fd.
        if unsafe { mknod(cpath.as_ptr(), 0o020660, makedev(maj, min)) } == 0
            && let Ok(node) = OpenOptions::new()
                .read(true)
                .custom_flags(O_NOFOLLOW | O_NONBLOCK)
                .open(&dev_path)
        {
            unsafe {
                let _ = fchown(node.as_raw_fd(), 0, AID_INPUT);
                let _ = fchmod(node.as_raw_fd(), 0o660);
            }
        }
    }
}

fn watch_status(tx: Arc<Mutex<File>>, stop: Arc<AtomicBool>) {
    let mut last = String::new();
    let mut ready_sent = false;
    while !stop.load(Ordering::Acquire) {
        ensure_uinput_devnode();
        let release = property("ro.build.version.release");
        let boot = property("sys.boot_completed");
        let sf = property("init.svc.surfaceflinger");
        let status = if release == "12" && boot == "1" {
            ready_sent = true;
            "Android 12 ready".to_owned()
        } else if sf == "running" {
            "Starting Android framework...".to_owned()
        } else if !release.is_empty() {
            "Starting Android display...".to_owned()
        } else {
            "Starting Android init...".to_owned()
        };
        if status != last {
            send_status(&tx, &status);
            last = status;
        }
        std::thread::sleep(Duration::from_millis(if ready_sent { 2000 } else { 500 }));
    }
}

fn is_valid_pkg(pkg: &str) -> bool {
    if pkg.is_empty() || pkg.len() > 128 {
        return false;
    }
    let mut count = 0usize;
    for seg in pkg.split('.') {
        let mut chars = seg.chars();
        let Some(first) = chars.next() else {
            return false;
        };
        if !first.is_ascii_alphabetic() || !chars.all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return false;
        }
        count += 1;
    }
    count >= 2
}

struct CmdReq {
    req_id: u32,
    op: u8,
    payload: Vec<u8>,
}

fn list_apps() -> (bool, String) {
    let mut lines = Vec::new();
    if let Some(third) = query("/system/bin/cmd", &["package", "list", "packages", "-3"]) {
        for line in third.lines() {
            if let Some(pkg) = line.strip_prefix("package:")
                && is_valid_pkg(pkg)
            {
                lines.push(format!("3|{pkg}"));
            }
        }
    }
    let (ok, all) = run_android_cmd("/system/bin/cmd", &["package", "list", "packages"]);
    if !ok {
        return (false, all);
    }
    let curated = [
        "com.android.settings",
        "com.android.gallery3d",
        "com.android.contacts",
        "com.android.camera2",
        "com.android.documentsui",
        "com.android.deskclock",
        "com.android.calculator2",
        "com.android.calendar",
    ];
    for pkg in curated {
        if all.lines().any(|l| l.strip_prefix("package:") == Some(pkg))
            && !lines
                .iter()
                .any(|l| l.split_once('|').is_some_and(|(_, p)| p == pkg))
        {
            lines.push(format!("s|{pkg}"));
        }
    }
    (true, lines.join("\n"))
}

fn native_bridge_info() -> (bool, String) {
    let bridge = property("ro.dalvik.vm.native.bridge");
    let abis = property("ro.product.cpu.abilist");
    let has_ndk = Path::new("/system/lib64/libndk_translation.so").is_file();
    let has_arm64_libs = Path::new("/system/lib64/arm64").is_dir();
    let arm64_abi = abis.split(',').any(|a| a.trim() == "arm64-v8a");
    (
        true,
        format!(
            "bridge={bridge} abilist={abis} libndk_translation={has_ndk} arm64_syslibs={has_arm64_libs} arm64_advertised={arm64_abi}"
        ),
    )
}

fn is_valid_component(pkg: &str, component: &str) -> bool {
    let Some(rest) = component
        .strip_prefix(pkg)
        .and_then(|s| s.strip_prefix('/'))
    else {
        return false;
    };
    !rest.is_empty()
        && rest.len() <= 256
        && rest
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'$'))
}

fn launch_android_pkg(pkg: &str) -> (bool, String) {
    if let Some(resolved) = query(
        "/system/bin/cmd",
        &[
            "package",
            "resolve-activity",
            "--brief",
            "-c",
            "android.intent.category.LAUNCHER",
            pkg,
        ],
    ) && let Some(component) = resolved
        .lines()
        .map(str::trim)
        .rfind(|line| is_valid_component(pkg, line))
    {
        let (ok, out) = run_android_cmd(
            "/system/bin/cmd",
            &[
                "activity",
                "start-activity",
                "-W",
                "-a",
                "android.intent.action.MAIN",
                "-c",
                "android.intent.category.LAUNCHER",
                "-n",
                component,
            ],
        );
        if ok {
            return (true, out);
        }
    }
    run_android_cmd(
        "/system/bin/sh",
        &[
            "/system/bin/monkey",
            "-p",
            pkg,
            "-c",
            "android.intent.category.LAUNCHER",
            "1",
        ],
    )
}

fn open_staging_apk() -> io::Result<File> {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(STAGING_DIR)?;
    let dir = OpenOptions::new()
        .read(true)
        .custom_flags(O_DIRECTORY | O_NOFOLLOW | O_NONBLOCK)
        .open(STAGING_DIR)?;
    // SAFETY: root-only staging directory owned by PID 1 helper (uid 0, gid 0, mode 0700).
    unsafe {
        if fchown(dir.as_raw_fd(), 0, 0) != 0 || fchmod(dir.as_raw_fd(), 0o700) != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    let _ = fs::remove_file(STAGING_APK);
    OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(O_NOFOLLOW)
        .open(STAGING_APK)
}

fn install_staged_file(mut file: File, total: u64) -> (bool, String) {
    if let Err(e) = file.seek(SeekFrom::Start(0)) {
        return (false, format!("cannot rewind staged APK: {e}"));
    }
    let size_arg = total.to_string();
    match Command::new("/system/bin/cmd")
        .args(["package", "install", "-r", "-S", &size_arg])
        .stdin(std::process::Stdio::from(file))
        .env("PATH", "/system/bin:/vendor/bin")
        .env("ANDROID_ROOT", "/system")
        .env("ANDROID_DATA", "/data")
        .output()
    {
        Ok(out) => {
            let mut text = String::from_utf8_lossy(&out.stdout).trim().to_owned();
            let err = String::from_utf8_lossy(&out.stderr).trim().to_owned();
            if !err.is_empty() {
                if !text.is_empty() {
                    text.push('\n');
                }
                text.push_str(&err);
            }
            let ok = out.status.success() && text.lines().any(|l| l.trim() == "Success");
            (ok, text)
        }
        Err(e) => (false, format!("cmd package install: {e}")),
    }
}

fn spawn_cmd_worker(tx: Arc<Mutex<File>>, rx: mpsc::Receiver<CmdReq>) {
    std::thread::spawn(move || {
        let mut apk_file: Option<(File, u64, u64)> = None;
        while let Ok(req) = rx.recv() {
            let (ok, body) = match req.op {
                OP_LIST_APPS => list_apps(),
                OP_LAUNCH_APP => match std::str::from_utf8(&req.payload) {
                    Ok(pkg) if is_valid_pkg(pkg) => launch_android_pkg(pkg),
                    _ => (false, "invalid package name".into()),
                },
                OP_STOP_APP => match std::str::from_utf8(&req.payload) {
                    Ok(pkg) if is_valid_pkg(pkg) => {
                        run_android_cmd("/system/bin/cmd", &["activity", "force-stop", pkg])
                    }
                    _ => (false, "invalid package name".into()),
                },
                OP_UNINSTALL_APP => match std::str::from_utf8(&req.payload) {
                    Ok(pkg) if is_valid_pkg(pkg) => {
                        let res =
                            run_android_cmd("/system/bin/cmd", &["package", "uninstall", pkg]);
                        if res.0 {
                            let _ = run_android_cmd("/system/bin/sync", &[]);
                        }
                        res
                    }
                    _ => (false, "invalid package name".into()),
                },
                OP_INSTALL_BEGIN => {
                    apk_file = None;
                    let _ = fs::remove_file(STAGING_APK);
                    if req.payload.len() != 8 {
                        (false, "invalid install header".into())
                    } else {
                        let total = u64::from_le_bytes(req.payload[..8].try_into().unwrap());
                        if total <= 4 || total > MAX_APK_BYTES {
                            (false, "APK size out of range (5 bytes..512 MiB)".into())
                        } else {
                            match open_staging_apk() {
                                Ok(f) => {
                                    apk_file = Some((f, 0, total));
                                    (true, "staging ready".into())
                                }
                                Err(e) => (false, format!("cannot stage APK: {e}")),
                            }
                        }
                    }
                }
                OP_INSTALL_CHUNK => match apk_file.as_mut() {
                    Some((f, written, total)) => {
                        let next = written.saturating_add(req.payload.len() as u64);
                        if next > *total {
                            apk_file = None;
                            let _ = fs::remove_file(STAGING_APK);
                            (false, "APK chunk exceeds declared size".into())
                        } else if let Err(e) = f.write_all(&req.payload) {
                            apk_file = None;
                            let _ = fs::remove_file(STAGING_APK);
                            (false, format!("APK write failed: {e}"))
                        } else {
                            *written = next;
                            (true, String::new())
                        }
                    }
                    None => (false, "no active APK install session".into()),
                },
                OP_INSTALL_COMMIT => match apk_file.take() {
                    Some((mut f, written, total)) => {
                        let synced = f.flush().and_then(|()| f.sync_data());
                        let res = if let Err(e) = synced {
                            drop(f);
                            (false, format!("APK sync failed: {e}"))
                        } else if written != total {
                            drop(f);
                            (false, format!("incomplete APK: {written}/{total} bytes"))
                        } else {
                            let out = install_staged_file(f, total);
                            if out.0 {
                                let _ = run_android_cmd("/system/bin/sync", &[]);
                            }
                            out
                        };
                        let _ = fs::remove_file(STAGING_APK);
                        res
                    }
                    None => (false, "no active APK install session".into()),
                },
                OP_INSTALL_ABORT => {
                    apk_file = None;
                    let _ = fs::remove_file(STAGING_APK);
                    (true, "aborted".into())
                }
                OP_SYNC => run_android_cmd("/system/bin/sync", &[]),
                OP_NATIVE_BRIDGE => native_bridge_info(),
                _ => (false, format!("unknown command op {}", req.op)),
            };
            send_reply(&tx, req.req_id, ok, &body);
        }
        drop(apk_file);
        let _ = fs::remove_file(STAGING_APK);
    });
}

fn spawn_nav_worker(rx: mpsc::Receiver<&'static str>) {
    std::thread::spawn(move || {
        while let Ok(key) = rx.recv() {
            let _ = Command::new("/system/bin/input")
                .args(["keyevent", key])
                .env("PATH", "/system/bin:/vendor/bin")
                .env("ANDROID_ROOT", "/system")
                .env("ANDROID_DATA", "/data")
                .status();
        }
    });
}

fn handle_commands(mut rx: File, tx: Arc<Mutex<File>>, stop: Arc<AtomicBool>) {
    let (nav_tx, nav_rx) = mpsc::sync_channel::<&'static str>(8);
    spawn_nav_worker(nav_rx);
    let (cmd_tx, cmd_rx) = mpsc::sync_channel::<CmdReq>(16);
    spawn_cmd_worker(Arc::clone(&tx), cmd_rx);
    let mut uinput: Option<File> = None;
    let mut header = [0u8; 12];
    let mut payload = Vec::new();
    while !stop.load(Ordering::Acquire) {
        match rx.read_exact(&mut header) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => break,
            Err(_) => {
                std::thread::sleep(Duration::from_millis(50));
                continue;
            }
        }
        if header[0..4] != MAGIC {
            continue;
        }
        let kind = header[4];
        let len = u32::from_le_bytes(header[8..12].try_into().unwrap()) as usize;
        if len > MAX_CMD_PAYLOAD {
            break;
        }
        payload.resize(len, 0);
        if len > 0 && rx.read_exact(&mut payload).is_err() {
            break;
        }
        if kind == KIND_CMD && payload.len() >= 8 {
            let req_id = u32::from_le_bytes(payload[0..4].try_into().unwrap());
            let op = payload[4];
            let req = CmdReq {
                req_id,
                op,
                payload: payload[8..].to_vec(),
            };
            match cmd_tx.try_send(req) {
                Ok(()) => {}
                Err(mpsc::TrySendError::Full(_)) => {
                    send_reply(&tx, req_id, false, "guest command queue full");
                }
                Err(mpsc::TrySendError::Disconnected(_)) => {
                    send_reply(&tx, req_id, false, "guest command worker stopped");
                }
            }
            continue;
        }
        if kind == KIND_NAV && !payload.is_empty() {
            let key = match payload[0] {
                1 => Some("4"),
                2 => Some("3"),
                3 => Some("187"),
                _ => None,
            };
            if let Some(code) = key {
                let _ = nav_tx.try_send(code);
            }
            continue;
        }
        if uinput.is_none()
            && let Ok(sock) = UnixStream::connect("/ipc/uinputd.sock")
        {
            uinput = recv_fd(&sock).ok();
        }
        let Some(dev) = uinput.as_mut() else {
            continue;
        };
        match kind {
            KIND_TOUCH if payload.len() >= 12 => {
                let action = payload[0];
                let x = u32::from_le_bytes(payload[4..8].try_into().unwrap()) as i32;
                let y = u32::from_le_bytes(payload[8..12].try_into().unwrap()) as i32;
                let res = if action == 0 {
                    write_ev(dev, EV_KEY, BTN_TOUCH, 0)
                        .and_then(|()| write_ev(dev, EV_SYN, SYN_REPORT, 0))
                } else {
                    write_ev(dev, EV_KEY, BTN_TOUCH, 1)
                        .and_then(|()| write_ev(dev, EV_ABS, ABS_MT_POSITION_X, x))
                        .and_then(|()| write_ev(dev, EV_ABS, ABS_MT_POSITION_Y, y))
                        .and_then(|()| write_ev(dev, EV_SYN, SYN_REPORT, 0))
                };
                if res.is_err() {
                    uinput = None;
                }
            }
            KIND_KEY if payload.len() >= 8 => {
                let pressed = i32::from(payload[0] != 0);
                let Ok(code) = u16::try_from(u32::from_le_bytes(payload[4..8].try_into().unwrap()))
                else {
                    continue;
                };
                let res = write_ev(dev, EV_KEY, code, pressed)
                    .and_then(|()| write_ev(dev, EV_SYN, SYN_REPORT, 0));
                if res.is_err() {
                    uinput = None;
                }
            }
            _ => {}
        }
    }
}

fn stream_agent(cfg: StreamConfig) -> ! {
    for _ in 0..50 {
        if Path::new("/dev/hvc0").exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let hvc = OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/hvc0")
        .expect("open /dev/hvc0");
    make_raw(hvc.as_raw_fd()).expect("configure /dev/hvc0 raw mode");
    let rx = hvc.try_clone().expect("clone /dev/hvc0");
    let tx = Arc::new(Mutex::new(hvc));
    let stop = Arc::new(AtomicBool::new(false));
    send_status(&tx, "Starting Android init...");

    let status_tx = Arc::clone(&tx);
    let status_stop = Arc::clone(&stop);
    std::thread::spawn(move || watch_status(status_tx, status_stop));

    let frame_tx = Arc::clone(&tx);
    let frame_stop = Arc::clone(&stop);
    std::thread::spawn(move || stream_frames(cfg, frame_tx, frame_stop));

    handle_commands(rx, tx, stop);
    std::process::exit(0)
}

fn main() {
    assert_eq!(std::process::id(), 1, "guest init only");
    let stream = read_stream_config();
    root(stream);
    // SAFETY: this static guest bootstrap is single-threaded. The forked helper runs
    // alongside Android while PID 1 replaces itself with Android init.
    let child = unsafe { fork() };
    check(child >= 0, "guest helper");
    if child == 0 {
        match stream {
            Some(cfg) => stream_agent(cfg),
            None => observe_headless(),
        }
    }
    let mut args = vec![
        "qemu=1".to_owned(),
        "androidboot.hardware=redroid".to_owned(),
        "androidboot.use_memfd=1".to_owned(),
        "androidboot.redroid_gpu_mode=guest".to_owned(),
    ];
    if let Some(cfg) = stream {
        args.push("androidboot.use_redroid_stream=1".to_owned());
        args.push(format!("androidboot.redroid_width={}", cfg.width));
        args.push(format!("androidboot.redroid_height={}", cfg.height));
        args.push(format!("androidboot.redroid_dpi={}", cfg.dpi));
        args.push(format!("androidboot.redroid_fps={}", cfg.fps));
    } else {
        args.push("androidboot.redroid_width=640".to_owned());
        args.push("androidboot.redroid_height=360".to_owned());
        args.push("androidboot.redroid_dpi=160".to_owned());
        args.push("androidboot.redroid_fps=10".to_owned());
    }
    let err = Command::new("/init").args(&args).exec();
    panic!("cannot execute Android init: {err}");
}
