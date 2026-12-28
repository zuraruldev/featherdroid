use super::backing::Backing;
use super::ring;
use anyhow::{Context, Result, ensure};
use std::{
    fs::{File, OpenOptions},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};
use virtio_bindings::virtio_blk::*;
use virtio_queue::{Queue, QueueT};
use vm_memory::GuestMemoryMmap;

pub const SIZE: u64 = 8 << 20;
pub const SECTOR: u64 = 512;
pub fn create(path: Option<&Path>) -> Result<File> {
    let f = match path {
        None => tempfile::tempfile()?,
        Some(p) => OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(p)
            .context("cannot create a fresh disk; choose an unused path")?,
    };
    ensure!(f.metadata()?.is_file(), "not a regular file");
    f.set_len(SIZE)?;
    Ok(f)
}
pub fn offset(sector: u64, len: usize, size: u64) -> Option<u64> {
    let pos = sector.checked_mul(SECTOR)?;
    (len != 0 && (len as u64).is_multiple_of(SECTOR) && pos.checked_add(len as u64)? <= size)
        .then_some(pos)
}
fn transfer(
    file: &mut Backing,
    readonly: bool,
    req: &ring::Request,
) -> Result<std::result::Result<Vec<u8>, u8>> {
    let bad = Err(VIRTIO_BLK_S_IOERR as u8);
    if req.input.len() < 16 || req.capacity == 0 {
        return Ok(bad);
    }
    let op = u32::from_le_bytes(req.input[..4].try_into()?);
    let sector = u64::from_le_bytes(req.input[8..16].try_into()?);
    let payload = &req.input[16..];
    let mut response = match op {
        VIRTIO_BLK_T_IN if payload.is_empty() => {
            let Some(pos) = offset(sector, req.capacity - 1, file.size()) else {
                return Ok(bad);
            };
            let mut data = vec![0; req.capacity - 1];
            file.read(pos, &mut data)?;
            data
        }
        VIRTIO_BLK_T_OUT if !readonly && req.capacity == 1 => {
            let Some(pos) = offset(sector, payload.len(), file.size()) else {
                return Ok(bad);
            };
            file.write(pos, payload)?;
            vec![]
        }
        VIRTIO_BLK_T_FLUSH if req.capacity == 1 && payload.is_empty() => {
            file.flush()?;
            vec![]
        }
        VIRTIO_BLK_T_IN | VIRTIO_BLK_T_OUT | VIRTIO_BLK_T_FLUSH => return Ok(bad),
        _ => return Ok(Err(VIRTIO_BLK_S_UNSUPP as u8)),
    };
    response.push(VIRTIO_BLK_S_OK as u8);
    Ok(Ok(response))
}
pub fn service(
    file: &mut Backing,
    readonly: bool,
    q: &mut Queue,
    mem: &GuestMemoryMmap,
) -> Result<bool> {
    let mut done = false;
    for _ in 0..q.size() {
        let Some(req) = ring::pop(q, mem)? else { break };
        match transfer(file, readonly, &req)? {
            Ok(data) => req.complete(q, mem, &data)?,
            Err(code) => req.block_error(q, mem, code)?,
        }
        done = true;
    }
    Ok(done)
}
