//! Static KVM guest init. All module and mount operations happen inside the VM.
use std::{
    ffi::{CStr, c_char, c_int, c_long, c_ulong, c_void},
    fs::{self, File},
    io,
    os::unix::{io::AsRawFd, process::CommandExt},
    process::Command,
    time::{Duration, Instant},
};

const SYS_FINIT_MODULE: c_long = 313;
const MODULE_INIT_COMPRESSED_FILE: c_int = 4;
const MS_BIND: c_ulong = 4096;
const MS_MOVE: c_ulong = 8192;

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
fn root() {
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
    load("virtio_mmio", c"device=4K@0xd0000000:5");
    fs::create_dir("/android").unwrap();
    mount_guest(c"/dev/vda", c"/android", c"ext4", 0);
    mount_guest(c"/dev", c"/android/dev", c"none", MS_BIND);
    std::env::set_current_dir("/android").unwrap();
    mount_guest(c".", c"/", c"none", MS_MOVE);
    // SAFETY: relative to the mounted guest root above, with a NUL-terminated path.
    check(unsafe { chroot(c".".as_ptr()) } == 0, "guest root");
    std::env::set_current_dir("/").unwrap();
}
fn query(program: &str, args: &[&str]) -> Option<String> {
    let output = Command::new(program)
        .args(args)
        .env("PATH", "/system/bin:/vendor/bin")
        .env("ANDROID_ROOT", "/system")
        .env("ANDROID_DATA", "/data")
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}
fn property(name: &str) -> String {
    query("/system/bin/getprop", &[name]).unwrap_or_default()
}
fn observe() -> ! {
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
fn main() {
    assert_eq!(std::process::id(), 1, "guest init only");
    root();
    // SAFETY: this static guest bootstrap is single-threaded. The observer keeps
    // the original console while PID 1 replaces itself with Android init.
    let child = unsafe { fork() };
    check(child >= 0, "guest observer");
    if child == 0 {
        observe();
    }
    let err = Command::new("/init")
        .args([
            "qemu=1",
            "androidboot.hardware=redroid",
            "androidboot.use_memfd=1",
            "androidboot.redroid_gpu_mode=guest",
            "androidboot.redroid_width=640",
            "androidboot.redroid_height=360",
            "androidboot.redroid_dpi=160",
            "androidboot.redroid_fps=10",
        ])
        .exec();
    panic!("cannot execute Android init: {err}");
}
