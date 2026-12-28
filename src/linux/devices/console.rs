use super::ring;
use crate::linux::channel::{ConsoleInbox, Decoder};
use anyhow::{Result, ensure};
use std::collections::VecDeque;
use virtio_queue::{Queue, QueueT};
use vm_memory::GuestMemoryMmap;

pub fn service_tx(
    q: &mut Queue,
    mem: &GuestMemoryMmap,
    decoder: &mut Decoder,
    inbox: &mut ConsoleInbox,
) -> Result<bool> {
    let mut done = false;
    for _ in 0..q.size() {
        let Some(req) = ring::pop(q, mem)? else {
            break;
        };
        if !req.input.is_empty() {
            decoder.push_into(&req.input, &mut |msg| inbox.push(msg))?;
        }
        req.complete(q, mem, &[])?;
        done = true;
    }
    Ok(done)
}

pub fn service_rx(
    q: &mut Queue,
    mem: &GuestMemoryMmap,
    pending: &mut VecDeque<u8>,
) -> Result<bool> {
    if pending.is_empty() || !q.ready() {
        return Ok(false);
    }
    let mut done = false;
    for _ in 0..q.size() {
        if pending.is_empty() {
            break;
        }
        let Some(req) = ring::pop(q, mem)? else {
            break;
        };
        ensure!(
            req.input.is_empty() && req.capacity > 0,
            "invalid console receive buffer"
        );
        let slice = pending.make_contiguous();
        let n = req.capacity.min(slice.len());
        req.complete(q, mem, &slice[..n])?;
        pending.drain(..n);
        done = true;
    }
    Ok(done)
}
