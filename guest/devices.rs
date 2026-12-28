//! Standalone x86-64 Linux init, linked statically for the device probe only.
use std::{
    ffi::{CStr, c_char, c_int, c_long, c_void},
    fs::{self, File, OpenOptions},
    io::{self, Read},
    os::unix::{
        fs::FileExt,
        io::{AsRawFd, FromRawFd},
    },
    path::Path,
};

unsafe extern "C" {
    fn mount(
        source: *const c_char,
        target: *const c_char,
        kind: *const c_char,
        flags: usize,
        data: *const c_void,
    ) -> c_int;
    fn syscall(number: c_long, ...) -> c_long;
    fn socket(domain: c_int, kind: c_int, protocol: c_int) -> c_int;
    fn if_nametoindex(name: *const c_char) -> u32;
    fn ioctl(fd: c_int, request: usize, ...) -> c_int;
    fn sendto(
        fd: c_int,
        buf: *const u8,
        len: usize,
        flags: c_int,
        to: *const Address,
        addrlen: u32,
    ) -> isize;
}
#[repr(C)]
struct Address {
    family: u16,
    protocol: u16,
    index: i32,
    hardware: u16,
    kind: u8,
    len: u8,
    address: [u8; 8],
}
fn check(result: bool, what: &str) {
    if !result {
        panic!("{what}: {}", io::Error::last_os_error());
    }
}
fn mount_guest(kind: &CStr, path: &CStr) {
    // SAFETY: strings are NUL-terminated and Linux accepts NULL mount data.
    check(
        unsafe {
            mount(
                kind.as_ptr(),
                path.as_ptr(),
                kind.as_ptr(),
                0,
                std::ptr::null(),
            )
        } == 0,
        "guest mount",
    );
}
fn drivers() {
    let devices = c"device=4K@0xd0000000:5 device=4K@0xd0001000:10 device=4K@0xd0002000:11";
    for name in [
        "failover",
        "net_failover",
        "virtio_net",
        "virtio_input",
        "virtio_mmio",
    ] {
        let file = File::open(format!("/{name}.ko.zst")).unwrap();
        let options = if name == "virtio_mmio" { devices } else { c"" };
        // SAFETY: x86-64 finit_module with compressed-file flag, valid fd and C string.
        check(
            unsafe { syscall(313, file.as_raw_fd(), options.as_ptr(), 4) } == 0,
            name,
        );
    }
}
fn disk() {
    let verify = Path::new("/verify").exists();
    let disk = OpenOptions::new()
        .read(true)
        .write(!verify)
        .open("/dev/vda")
        .unwrap();
    let mut expected = [0x5au8; 4096];
    expected[..16].copy_from_slice(b"FeatherDroidDisk");
    let mut buf = [0u8; 4096];
    disk.read_exact_at(&mut buf, 4096).unwrap();
    if verify {
        assert_eq!(buf, expected, "persistence failed");
    } else {
        assert!(buf.iter().all(|b| *b == 0), "test disk not empty");
        disk.write_all_at(&expected, 4096).unwrap();
        disk.sync_all().unwrap();
    }
    println!("FD_DISK_OK");
}
fn ethernet() {
    // AF_PACKET/SOCK_DGRAM lets Linux build the link header in this isolated guest.
    let protocol = 0x88b5_u16.to_be();
    // SAFETY: scalar arguments only. Convert the newly allocated fd once.
    let fd = unsafe { socket(17, 2, protocol.into()) };
    check(fd >= 0, "packet socket");
    let mut socket = unsafe { File::from_raw_fd(fd) };
    let mut request = [0u64; 5];
    request[0] = u64::from_le_bytes(*b"eth0\0\0\0\0");
    request[2] = 1; // ifr_flags = IFF_UP
    // SAFETY: the x86-64 ifreq buffer is 40 bytes, and the interface name is terminated.
    check(
        unsafe { ioctl(fd, 0x8914, request.as_mut_ptr()) } == 0,
        "bring up eth0",
    );
    let index = unsafe { if_nametoindex(c"eth0".as_ptr()) };
    check(index > 0, "eth0 index");
    let dest = Address {
        family: 17,
        protocol,
        index: index as i32,
        hardware: 0,
        kind: 0,
        len: 6,
        address: [2, 0, 0, 0, 0, 2, 0, 0],
    };
    let mut payload = [0x37; 46];
    payload[..4].copy_from_slice(b"PING");
    // SAFETY: payload and sockaddr_ll live through sendto with their exact lengths.
    let sent = unsafe {
        sendto(
            fd,
            payload.as_ptr(),
            payload.len(),
            0,
            &dest,
            size_of::<Address>() as u32,
        )
    };
    check(sent == payload.len() as isize, "transmit frame");
    payload[..4].copy_from_slice(b"PONG");
    let mut reply = [0; 1500];
    let n = socket.read(&mut reply).unwrap();
    assert_eq!(&reply[..n], &payload, "Ethernet reply mismatch");
    println!("FD_NET_OK");
}
fn keyboard() {
    let name = "FeatherDroid keyboard";
    let entry = fs::read_dir("/sys/class/input")
        .unwrap()
        .flatten()
        .find(|e| {
            e.file_name().as_encoded_bytes().starts_with(b"event")
                && fs::read_to_string(e.path().join("device/name")).is_ok_and(|s| s.trim() == name)
        })
        .expect("missing virtual keyboard");
    let mut file = File::open(Path::new("/dev/input").join(entry.file_name())).unwrap();
    println!("FD_INPUT_OPEN");
    for expected in [(1, 30, 1), (0, 0, 0), (1, 30, 0), (0, 0, 0)] {
        let mut event = [0u8; 24];
        file.read_exact(&mut event).unwrap();
        let kind = u16::from_le_bytes(event[16..18].try_into().unwrap());
        let key = u16::from_le_bytes(event[18..20].try_into().unwrap());
        let value = i32::from_le_bytes(event[20..24].try_into().unwrap());
        assert_eq!((kind, key, value), expected, "unexpected evdev event");
    }
    println!("FD_KEY_OK");
}
fn main() {
    assert_eq!(std::process::id(), 1, "guest init only");
    mount_guest(c"devtmpfs", c"/dev");
    mount_guest(c"proc", c"/proc");
    mount_guest(c"sysfs", c"/sys");
    let release = fs::read_to_string("/proc/sys/kernel/osrelease").unwrap();
    println!("\nFEATHERDROID_RELEASE {}", release.trim());
    drivers();
    disk();
    ethernet();
    keyboard();
    println!("FEATHERDROID_READY pid=1");
    loop {
        std::thread::park();
    }
}
