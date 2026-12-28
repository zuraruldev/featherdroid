use anyhow::{Context, Result, ensure};
use std::sync::atomic::Ordering;
use virtio_queue::{Queue, QueueT, desc::split::Descriptor};
use vm_memory::{Bytes, GuestAddress, GuestMemoryBackend, GuestMemoryMmap};

const MAX_REQUEST: usize = 1024 * 1024;
pub struct Request {
    head: u16,
    pub input: Vec<u8>,
    output: Vec<Descriptor>,
    pub capacity: usize,
}
impl Request {
    pub fn complete(self, q: &mut Queue, mem: &GuestMemoryMmap, bytes: &[u8]) -> Result<()> {
        ensure!(bytes.len() <= self.capacity, "short guest response buffer");
        let mut rest = bytes;
        for d in self.output {
            if rest.is_empty() {
                break;
            }
            let (part, tail) = rest.split_at(rest.len().min(d.len() as usize));
            mem.write_slice(part, d.addr())?;
            rest = tail;
        }
        q.add_used(mem, self.head, bytes.len() as u32)?;
        Ok(())
    }
    pub fn block_error(self, q: &mut Queue, mem: &GuestMemoryMmap, status: u8) -> Result<()> {
        let last = self.output.last().context("missing status buffer")?;
        mem.write_obj(
            status,
            GuestAddress(last.addr().0 + u64::from(last.len()) - 1),
        )?;
        q.add_used(mem, self.head, 1)?;
        Ok(())
    }
}
pub fn pop(q: &mut Queue, mem: &GuestMemoryMmap) -> Result<Option<Request>> {
    ensure!(q.is_valid(mem), "invalid virtqueue");
    let pending = q
        .avail_idx(mem, Ordering::Acquire)?
        .0
        .wrapping_sub(q.next_avail());
    ensure!(pending <= q.size(), "guest overfilled queue");
    if pending == 0 {
        return Ok(None);
    }
    let head = q
        .pop_descriptor_chain(mem)
        .context("invalid queue head")?
        .head_index();
    // Only direct chains are negotiated. Check every link before any device side effect.
    let mut req = Request {
        head,
        input: Vec::new(),
        output: Vec::new(),
        capacity: 0,
    };
    let mut index = head;
    for _ in 0..q.size() {
        ensure!(index < q.size(), "invalid descriptor index");
        let d: Descriptor = mem.read_obj(GuestAddress(q.desc_table() + u64::from(index) * 16))?;
        let len = d.len() as usize;
        ensure!(d.flags() & !3 == 0 && len > 0, "invalid direct descriptor");
        ensure!(
            req.capacity
                .checked_add(req.input.len())
                .and_then(|n| n.checked_add(len))
                .is_some_and(|n| n <= MAX_REQUEST)
                && mem.check_range(d.addr(), len),
            "descriptor outside request bounds: addr={:?}, len={len}, in={}, out={}",
            d.addr(),
            req.input.len(),
            req.capacity
        );
        if d.is_write_only() {
            req.output.push(d);
            req.capacity += len;
        } else {
            ensure!(req.output.is_empty(), "input follows writable descriptor");
            let start = req.input.len();
            req.input.resize(start + len, 0);
            mem.read_slice(&mut req.input[start..], d.addr())?;
        }
        if !d.has_next() {
            return Ok(Some(req));
        }
        index = d.next();
    }
    anyhow::bail!("cyclic descriptor chain")
}
