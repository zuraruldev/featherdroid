use super::devices::{Backing, archive};
use anyhow::{Context, Result, ensure};
use std::{
    fs::OpenOptions,
    os::unix::fs::{FileExt, OpenOptionsExt},
    path::Path,
};

pub fn boot(kernel: &Path, root: &Path, ram: usize) -> Result<String> {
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
    let disk = Backing::overlay(&file).context("cannot create temporary overlay")?;
    let (kernel_file, initrd) = archive::android(kernel)?;
    super::boot_file(kernel_file, ram, &initrd, super::GuestDisk::Android(disk))
}
