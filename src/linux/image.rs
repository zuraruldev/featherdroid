use anyhow::{Context, Result, ensure};
use linux_loader::loader::{
    BzImage, KernelLoader,
    bootparam::{boot_e820_entry, boot_params, setup_header},
};
use std::{
    fs::OpenOptions,
    io::{Cursor, Read},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};
use vm_memory::{ByteValued, Bytes, GuestAddress, GuestMemoryMmap};

pub const INITRD: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/initramfs.cpio"));
pub const ENTRY: u64 = 16 << 20;
pub const PARAMS: u64 = 0x7000;
pub const GDT: u64 = 0x500;
const COMMAND: u64 = 0x20000;
const HEADER: usize = 0x1f1;
const MAX_BYTES: u64 = 128 << 20;
const CMD: &[u8] = b"console=ttyS0,115200n8 earlycon=uart8250,io,0x3f8,115200n8 rdinit=/init loglevel=4 acpi=off pci=off noapic i8042.nokbd i8042.noaux panic=-1\0";

pub fn validate(h: setup_header, size: usize, ram: usize, init_size: usize) -> Result<u64> {
    ensure!(
        h.header == 0x53726448 && h.boot_flag == 0xaa55 && h.loadflags & 1 != 0,
        "invalid Linux bzImage header"
    );
    ensure!(
        h.version >= 0x20c && h.xloadflags & 1 != 0 && h.relocatable_kernel == 1,
        "requires a relocatable x86-64 bzImage (protocol 2.12+)"
    );
    ensure!(
        h.kernel_alignment.is_power_of_two() && ENTRY.is_multiple_of(u64::from(h.kernel_alignment)),
        "unsupported bzImage alignment"
    );
    let setup = if h.setup_sects == 0 {
        4
    } else {
        usize::from(h.setup_sects)
    };
    let payload = size
        .checked_sub((setup + 1) * 512)
        .context("truncated bzImage setup")?;
    ensure!(
        h.syssize != 0 && (h.syssize as usize) * 16 <= payload,
        "truncated bzImage payload"
    );
    ensure!(
        h.cmdline_size as usize >= CMD.len() - 1,
        "bzImage command line capacity too small"
    );
    let initrd = (ram.checked_sub(init_size).context("initramfs too large")? & !4095) as u64;
    ensure!(
        initrd + init_size as u64 <= u64::from(h.initrd_addr_max) + 1,
        "initramfs exceeds kernel address limit"
    );
    ensure!(
        h.init_size != 0 && ENTRY + u64::from(h.init_size).max(payload as u64) <= initrd,
        "kernel overlaps initramfs"
    );
    Ok(initrd)
}

fn read_file(file: std::fs::File) -> Result<Vec<u8>> {
    let meta = file.metadata()?;
    ensure!(meta.is_file(), "kernel must be a regular file");
    ensure!(meta.len() <= MAX_BYTES, "bzImage exceeds 128 MiB");
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 == meta.len(),
        "kernel changed while reading"
    );
    Ok(bytes)
}

fn open(path: &Path) -> Result<std::fs::File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
        .with_context(|| format!("cannot open kernel {path:?}"))
}

fn e820(addr: u64, size: u64, kind: u32) -> boot_e820_entry {
    boot_e820_entry {
        addr,
        size,
        r#type: kind,
    }
}

pub fn load(
    path: &Path,
    ram: usize,
    initrd_bytes: &[u8],
    android: bool,
) -> Result<GuestMemoryMmap> {
    load_file(open(path)?, ram, initrd_bytes, android)
}

pub fn load_file(
    file: std::fs::File,
    ram: usize,
    initrd_bytes: &[u8],
    android: bool,
) -> Result<GuestMemoryMmap> {
    let bytes = read_file(file)?;
    let header = bytes
        .get(HEADER..HEADER + size_of::<setup_header>())
        .and_then(setup_header::from_slice)
        .context("truncated bzImage header")?;
    let init_size = initrd_bytes.len();
    let initrd = validate(*header, bytes.len(), ram, init_size)?;
    let mem = GuestMemoryMmap::from_ranges(&[(GuestAddress(0), ram)])?;
    let loaded = BzImage::load(
        &mem,
        Some(GuestAddress(ENTRY)),
        &mut Cursor::new(bytes),
        None,
    )?;
    let hdr = setup_header {
        type_of_loader: 0xff,
        cmd_line_ptr: COMMAND as u32,
        ramdisk_image: initrd as u32,
        ramdisk_size: init_size as u32,
        ..loaded.setup_header.context("missing bzImage header")?
    };
    let mut params = boot_params {
        hdr,
        e820_entries: 3,
        ..Default::default()
    };
    params.e820_table[..3].copy_from_slice(&[
        e820(0, 0x9fc00, 1),
        e820(0x9fc00, 0x60400, 2),
        e820(1 << 20, ram as u64 - (1 << 20), 1),
    ]);
    mem.write_obj(params, GuestAddress(PARAMS))?;
    let cmd = if android {
        b"console=ttyS0,115200n8 rdinit=/init loglevel=6 acpi=off pci=off noapic i8042.nokbd i8042.noaux panic=-1 androidboot.hardware=redroid androidboot.use_memfd=1\0".as_slice()
    } else {
        CMD
    };
    ensure!(
        cmd.len() - 1 <= hdr.cmdline_size as usize,
        "command line exceeds kernel limit"
    );
    mem.write_slice(cmd, GuestAddress(COMMAND))?;
    mem.write_slice(initrd_bytes, GuestAddress(initrd))?;
    // The Linux 32-bit entry protocol requires flat code/data at 0x10/0x18.
    mem.write_obj(0x00cf_9b00_0000_ffff_u64, GuestAddress(GDT + 16))?;
    mem.write_obj(0x00cf_9300_0000_ffff_u64, GuestAddress(GDT + 24))?;
    Ok(mem)
}
