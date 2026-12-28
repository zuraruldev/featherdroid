use anyhow::{Context, Result, ensure};
use cpio::newc::{Builder, trailer};
use std::{
    fs::OpenOptions,
    io::{Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};
const INIT: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/devices-init"));
const DRIVERS: [&str; 5] = [
    "net/core/failover.ko.zst",
    "drivers/net/net_failover.ko.zst",
    "drivers/net/virtio_net.ko.zst",
    "drivers/virtio/virtio_input.ko.zst",
    "drivers/virtio/virtio_mmio.ko.zst",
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
pub fn build(path: &Path, verify: bool) -> Result<Vec<u8>> {
    let kernel = path.canonicalize()?;
    let dir = kernel.parent().context("kernel package not found")?;
    ensure!(
        dir.parent() == Some(Path::new("/usr/lib/modules")) && kernel.ends_with("vmlinuz"),
        "device check needs /usr/lib/modules/<version>/vmlinuz with matching Arch drivers"
    );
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
    append(&mut archive, "init", INIT, 0o100755)?;
    if verify {
        append(&mut archive, "verify", &[], 0o100400)?;
    }
    for driver in DRIVERS {
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
            .open(dir.join("kernel").join(driver))
            .with_context(|| format!("missing guest module {driver}"))?;
        ensure!(file.metadata()?.is_file(), "invalid module file");
        let mut data = Vec::new();
        file.take(MAX_MODULE + 1).read_to_end(&mut data)?;
        ensure!(
            !data.is_empty() && data.len() as u64 <= MAX_MODULE,
            "invalid module size"
        );
        append(
            &mut archive,
            driver.rsplit('/').next().unwrap_or(driver),
            &data,
            0o100400,
        )?;
    }
    trailer(&mut archive)?;
    Ok(archive)
}
