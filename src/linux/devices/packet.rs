use super::ring;
use anyhow::{Context, Result, ensure};
use virtio_queue::{Queue, QueueT};
use vm_memory::GuestMemoryMmap;

pub const MAC: [u8; 6] = [2, 0, 0, 0, 0, 1];
const PEER: [u8; 6] = [2, 0, 0, 0, 0, 2];
const HEADER: usize = 12;

// This private link has one peer. Unrelated guest traffic never leaves the VM process.
pub fn reply(input: &[u8]) -> Option<Vec<u8>> {
    let frame = input.get(HEADER..)?;
    if !(18..=1514).contains(&frame.len())
        || frame[..6] != PEER
        || frame[6..12] != MAC
        || &frame[12..18] != b"\x88\xb5PING"
    {
        return None;
    }
    let mut out = vec![0; HEADER];
    out.extend_from_slice(&MAC);
    out.extend_from_slice(&PEER);
    out.extend_from_slice(b"\x88\xb5PONG");
    out.extend_from_slice(&frame[18..]);
    Some(out)
}
pub fn service(queues: &mut [Queue], mem: &GuestMemoryMmap) -> Result<bool> {
    let mut done = false;
    for _ in 0..queues[1].size() {
        let Some(tx) = ring::pop(&mut queues[1], mem)? else {
            break;
        };
        ensure!(tx.capacity == 0, "invalid net TX buffers");
        if let Some(data) = reply(&tx.input) {
            let rx = ring::pop(&mut queues[0], mem)?.context("no net RX buffers")?;
            ensure!(rx.input.is_empty(), "invalid net RX buffers");
            rx.complete(&mut queues[0], mem, &data)?;
        }
        tx.complete(&mut queues[1], mem, &[])?;
        done = true;
    }
    Ok(done)
}
