use anyhow::{Context, Result, ensure};
use cpio::newc::{Builder, trailer};
use std::{
    fs::{File, OpenOptions},
    io::{ErrorKind, Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};
const INIT: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/devices-init"));
const DRIVERS: [&str; 5] = [
    "net/core/failover.ko.zst",
    "drivers/net/net_failover.ko.zst",
    "drivers/net/virtio_net.ko.zst",
    "drivers/virtio/virtio_input.ko.zst",
    "drivers/virtio/virtio_mmio.ko.zst",
];
const ANDROID_DRIVERS: [&str; 23] = [
    "drivers/virtio/virtio_mmio.ko.zst",
    "drivers/block/loop.ko.zst",
    "drivers/input/misc/uinput.ko.zst",
    "drivers/net/dummy.ko.zst",
    "net/xfrm/xfrm_algo.ko.zst",
    "net/xfrm/xfrm_user.ko.zst",
    "net/ipv4/inet_diag.ko.zst",
    "net/ipv4/tcp_diag.ko.zst",
    "net/ipv4/udp_diag.ko.zst",
    "net/netfilter/nfnetlink_log.ko.zst",
    "net/netfilter/x_tables.ko.zst",
    "net/ipv4/netfilter/ip_tables.ko.zst",
    "net/ipv6/netfilter/ip6_tables.ko.zst",
    "net/ipv4/netfilter/iptable_filter.ko.zst",
    "net/ipv6/netfilter/ip6table_filter.ko.zst",
    "net/ipv4/netfilter/iptable_mangle.ko.zst",
    "net/ipv6/netfilter/ip6table_mangle.ko.zst",
    "net/ipv4/netfilter/iptable_raw.ko.zst",
    "net/ipv6/netfilter/ip6table_raw.ko.zst",
    "net/netfilter/xt_owner.ko.zst",
    "net/netfilter/xt_bpf.ko.zst",
    "net/netfilter/xt_mark.ko.zst",
    "net/netfilter/xt_tcpudp.ko.zst",
];
const MAX_MODULE: u64 = 4 << 20;
fn append(archive: &mut Vec<u8>, name: &str, bytes: &[u8], mode: u32) -> Result<()> {
    let mut out = Builder::new(name)
        .ino(archive.len() as u32 + 1)
        .mode(mode)
        .write(archive, bytes.len().try_into()?);
    out.write_all(bytes)?;
    out.finish()?;
    Ok(())
}
fn open_package(path: &Path) -> Result<(PathBuf, File)> {
    let kernel = path.canonicalize()?;
    let dir = kernel.parent().context("kernel package not found")?;
    ensure!(
        dir.parent() == Some(Path::new("/usr/lib/modules")) && kernel.ends_with("vmlinuz"),
        "requires /usr/lib/modules/<version>/vmlinuz with matching Arch drivers"
    );
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(&kernel)
        .with_context(|| format!("cannot open kernel {kernel:?}"))?;
    Ok((dir.to_owned(), file))
}
pub fn build(path: &Path, verify: bool) -> Result<(File, Vec<u8>)> {
    build_archive(path, verify, None, INIT, &[], &DRIVERS)
}
pub fn android(path: &Path) -> Result<(File, Vec<u8>)> {
    const ANDROID: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/android-init"));
    build_archive(
        path,
        false,
        None,
        ANDROID,
        &["net/netfilter/nfnetlink.ko.zst"],
        &ANDROID_DRIVERS,
    )
}
pub fn android_stream(
    path: &Path,
    width: u32,
    height: u32,
    dpi: u32,
    fps: u32,
    has_userdata: bool,
    network: bool,
) -> Result<(File, Vec<u8>)> {
    const ANDROID: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/android-init"));
    let epoch = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs();
    let cfg = format!(
        "{width} {height} {dpi} {fps} {} {} {epoch}\n",
        u8::from(has_userdata),
        u8::from(network)
    );
    let mut modules = ANDROID_DRIVERS.to_vec();
    if network {
        modules.extend_from_slice(&DRIVERS[..3]);
    }
    build_archive(
        path,
        false,
        Some(cfg.as_bytes()),
        ANDROID,
        &["net/netfilter/nfnetlink.ko.zst"],
        &modules,
    )
}
fn read_module(dir: &Path, driver: &str, required: bool) -> Result<Option<Vec<u8>>> {
    let opened = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(dir.join("kernel").join(driver));
    let file = match opened {
        Ok(f) => f,
        Err(e) if !required && e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).with_context(|| format!("missing guest module {driver}")),
    };
    ensure!(file.metadata()?.is_file(), "invalid module file");
    let mut data = Vec::new();
    file.take(MAX_MODULE + 1).read_to_end(&mut data)?;
    ensure!(
        !data.is_empty() && data.len() as u64 <= MAX_MODULE,
        "invalid module size"
    );
    Ok(Some(data))
}
fn build_archive(
    path: &Path,
    verify: bool,
    stream: Option<&[u8]>,
    init: &[u8],
    optional_prefix: &[&str],
    drivers: &[&str],
) -> Result<(File, Vec<u8>)> {
    let (dir, kernel) = open_package(path)?;
    let mut archive = Vec::new();
    for name in ["dev", "sys", "proc"] {
        append(&mut archive, name, &[], 0o40755)?;
    }
    Builder::new("dev/console")
        .ino(2)
        .mode(0o20600)
        .rdev_major(5)
        .rdev_minor(1)
        .write(&mut archive, 0)
        .finish()?;
    append(&mut archive, "init", init, 0o100755)?;
    if verify {
        append(&mut archive, "verify", &[], 0o100400)?;
    }
    if let Some(cfg) = stream {
        append(&mut archive, "stream", cfg, 0o100400)?;
    }
    let mut modules = String::new();
    for (driver, required) in optional_prefix
        .iter()
        .map(|&d| (d, false))
        .chain(drivers.iter().map(|&d| (d, true)))
    {
        let Some(data) = read_module(&dir, driver, required)? else {
            continue;
        };
        let filename = driver.rsplit('/').next().unwrap_or(driver);
        modules.push_str(filename.strip_suffix(".ko.zst").unwrap_or(filename));
        modules.push('\n');
        append(&mut archive, filename, &data, 0o100400)?;
    }
    append(&mut archive, "modules", modules.as_bytes(), 0o100400)?;
    trailer(&mut archive)?;
    Ok((kernel, archive))
}
