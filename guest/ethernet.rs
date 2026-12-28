use super::{check, ioctl};
use std::{net::UdpSocket, os::fd::AsRawFd};

// Linux x86-64 ifreq and rtentry. ReDroid's ipconfigstore reads the interface and
// default route before Android starts netd; the container runtime normally sets them.
#[repr(C)]
struct Interface {
    name: [u8; 16],
    data: [u8; 24],
}

#[repr(C)]
struct Route {
    pad: u64,
    dest: [u8; 16],
    gateway: [u8; 16],
    mask: [u8; 16],
    flags: u16,
    reserved: [u8; 62],
}

const _: () = assert!(size_of::<Interface>() == 40 && size_of::<Route>() == 120);

fn sockaddr(ip: [u8; 4]) -> [u8; 16] {
    let mut address = [0; 16];
    address[..2].copy_from_slice(&2_u16.to_ne_bytes()); // AF_INET
    address[4..8].copy_from_slice(&ip);
    address
}

pub fn configure() {
    let control = UdpSocket::bind("0.0.0.0:0").expect("guest IPv4 control socket");
    let fd = control.as_raw_fd();
    let mut eth = Interface {
        name: [0; 16],
        data: [0; 24],
    };
    eth.name[..4].copy_from_slice(b"eth0");
    for (op, ip, what) in [
        (0x8916, [10, 0, 2, 15], "set eth0 address"),
        (0x891c, [255, 255, 255, 0], "set eth0 mask"),
    ] {
        eth.data[..16].copy_from_slice(&sockaddr(ip));
        // SAFETY: both interface operations consume the initialized ifreq above.
        check(unsafe { ioctl(fd, op, &mut eth) } == 0, what);
    }
    // SAFETY: SIOCGIFFLAGS writes into the initialized ifreq union.
    check(
        unsafe { ioctl(fd, 0x8913, &mut eth) } == 0,
        "read eth0 flags",
    );
    eth.data[0] |= 1; // IFF_UP on little-endian x86-64
    // SAFETY: SIOCSIFFLAGS reads the ifreq's first two union bytes.
    check(unsafe { ioctl(fd, 0x8914, &mut eth) } == 0, "bring up eth0");
    let mut route = Route {
        pad: 0,
        dest: sockaddr([0; 4]),
        gateway: sockaddr([10, 0, 2, 2]),
        mask: sockaddr([0; 4]),
        flags: 3,
        reserved: [0; 62],
    };
    // SAFETY: SIOCADDRT receives a fully initialized rtentry with a null device pointer.
    check(
        unsafe { ioctl(fd, 0x890b, &mut route) } == 0,
        "set guest default route",
    );
}
