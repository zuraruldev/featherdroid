use super::ring;
use anyhow::{Context, Result, ensure};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::{
    io::{Read, Write},
    net::Shutdown,
    os::unix::{fs::MetadataExt, net::UnixStream},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError},
    thread::{self, JoinHandle},
};
use virtio_queue::{Queue, QueueT};
use vm_memory::GuestMemoryMmap;

const HEADER: usize = 12; // virtio_net_hdr_v1, no negotiated offloads
const MAX_FRAME: usize = 1514;
const CAPACITY: usize = 128;

pub fn helper() -> Option<PathBuf> {
    let local = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .map(|p| p.join(".local/lib/featherdroid/passt"));
    // SAFETY: geteuid takes no arguments and has no preconditions.
    let uid = unsafe { libc::geteuid() };
    [(Some(PathBuf::from("/usr/bin/passt")), 0), (local, uid)]
        .into_iter()
        .find_map(|(candidate, owner)| {
            let path = candidate?;
            let parent = path.parent()?.symlink_metadata().ok()?;
            let file = path.symlink_metadata().ok()?;
            (parent.is_dir()
                && parent.uid() == owner
                && parent.mode() & 0o022 == 0
                && file.is_file()
                && file.uid() == owner
                && file.mode() & 0o022 == 0
                && file.mode() & 0o111 != 0)
                .then_some(path)
        })
}

fn read_frame(reader: &mut impl Read) -> Result<Vec<u8>> {
    let mut len = [0; 4];
    reader.read_exact(&mut len)?;
    let len = u32::from_be_bytes(len) as usize;
    ensure!(
        (14..=MAX_FRAME).contains(&len),
        "invalid Ethernet frame length {len}"
    );
    let mut data = vec![0; HEADER + len];
    reader.read_exact(&mut data[HEADER..])?;
    Ok(data)
}

fn write_frame(writer: &mut impl Write, data: &[u8]) -> Result<()> {
    ensure!(
        (HEADER + 14..=HEADER + MAX_FRAME).contains(&data.len()),
        "invalid guest frame"
    );
    let bytes = &data[HEADER..];
    writer.write_all(&(bytes.len() as u32).to_be_bytes())?;
    writer.write_all(bytes)?;
    Ok(())
}

pub struct Network {
    child: Child,
    connected: Arc<AtomicBool>,
    socket: UnixStream,
    tx: Option<SyncSender<Vec<u8>>>,
    rx: Receiver<Vec<u8>>,
    next: Option<Vec<u8>>,
    workers: Vec<JoinHandle<()>>,
}

impl Network {
    pub fn start(connected: Arc<AtomicBool>, wake: impl Fn() + Send + 'static) -> Result<Self> {
        let exe = helper().context("Install passt for Android networking, or use --offline")?;
        let (socket, peer) = UnixStream::pair()?;
        let mut reader = socket.try_clone()?;
        let mut writer = socket.try_clone()?;
        let (to_guest, rx) = mpsc::sync_channel(CAPACITY);
        let (tx, from_guest) = mpsc::sync_channel::<Vec<u8>>(CAPACITY);
        // The connected socket becomes stdin only in the child. No filesystem socket or host port.
        let child = Command::new(exe)
            .args([
                "-f",
                "-q",
                "-4",
                "--fd",
                "0",
                "--no-map-gw",
                "-t",
                "none",
                "-u",
                "none",
                "--mtu",
                "1500",
                "-a",
                "10.0.2.15/24",
                "-g",
                "10.0.2.2",
                "--no-dhcp",
                "--dns-forward",
                "10.0.2.3",
                "--no-dhcp-search",
            ])
            .stdin(Stdio::from(std::os::fd::OwnedFd::from(peer)))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .context("cannot start passt for Android")?;
        let mut net = Self {
            connected: Arc::clone(&connected),
            child,
            socket,
            tx: Some(tx),
            rx,
            next: None,
            workers: vec![],
        };
        connected.store(true, Ordering::Release);
        net.workers.push(
            thread::Builder::new()
                .name("android-rx".into())
                .spawn(move || {
                    while let Ok(data) = read_frame(&mut reader) {
                        match to_guest.try_send(data) {
                            Ok(()) => wake(),
                            Err(TrySendError::Full(_)) => continue,
                            Err(TrySendError::Disconnected(_)) => break,
                        }
                    }
                    connected.store(false, Ordering::Release);
                    drop(to_guest);
                    wake();
                })?,
        );
        net.workers.push(
            thread::Builder::new()
                .name("android-tx".into())
                .spawn(move || {
                    while let Ok(frame) = from_guest.recv() {
                        if write_frame(&mut writer, &frame).is_err() {
                            break;
                        }
                    }
                })?,
        );
        Ok(net)
    }

    pub fn transmit(&self, q: &mut Queue, mem: &GuestMemoryMmap) -> Result<bool> {
        let tx = self.tx.as_ref().context("network stopped")?;
        service_tx(tx, &self.connected, q, mem)
    }

    pub fn receive(&mut self, q: &mut Queue, mem: &GuestMemoryMmap) -> Result<bool> {
        service_rx(&self.connected, &self.rx, &mut self.next, q, mem)
    }
}

fn service_tx(
    tx: &SyncSender<Vec<u8>>,
    connected: &AtomicBool,
    q: &mut Queue,
    mem: &GuestMemoryMmap,
) -> Result<bool> {
    let mut done = false;
    for _ in 0..q.size() {
        let Some(mut req) = ring::pop(q, mem)? else {
            break;
        };
        ensure!(req.capacity == 0, "invalid network output descriptor");
        if (HEADER + 14..=HEADER + MAX_FRAME).contains(&req.input.len())
            && req.input[..3] == [0, 0, 0]
            && let Err(TrySendError::Disconnected(_)) = tx.try_send(std::mem::take(&mut req.input))
        {
            connected.store(false, Ordering::Release);
        }
        req.complete(q, mem, &[])?;
        done = true;
    }
    Ok(done)
}

fn service_rx(
    connected: &AtomicBool,
    rx: &Receiver<Vec<u8>>,
    next: &mut Option<Vec<u8>>,
    q: &mut Queue,
    mem: &GuestMemoryMmap,
) -> Result<bool> {
    if !q.ready() || !connected.load(Ordering::Acquire) {
        return Ok(false);
    }
    let mut done = false;
    for _ in 0..q.size() {
        if next.is_none() {
            *next = match rx.try_recv() {
                Ok(data) => Some(data),
                Err(TryRecvError::Empty) | Err(TryRecvError::Disconnected) => break,
            };
        }
        let Some(req) = ring::pop(q, mem)? else { break };
        ensure!(req.input.is_empty(), "invalid network receive descriptor");
        let frame = next.take().context("missing Ethernet frame")?;
        req.complete(q, mem, &frame)?;
        done = true;
    }
    Ok(done)
}

impl Drop for Network {
    fn drop(&mut self) {
        self.connected.store(false, Ordering::Release);
        self.tx.take();
        let _ = self.socket.shutdown(Shutdown::Both);
        let _ = self.child.kill();
        let _ = self.child.wait();
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ethernet_framing_round_trip_and_limits() -> Result<()> {
        let mut wire = vec![];
        for size in [14, 1514] {
            let mut bytes = vec![0; HEADER];
            bytes.extend(vec![0xab; size]);
            write_frame(&mut wire, &bytes)?;
        }
        assert_eq!(&wire[..4], &14u32.to_be_bytes());
        let mut input = std::io::BufReader::with_capacity(3, &wire[..]);
        for size in [14, 1514] {
            let frame = read_frame(&mut input)?;
            assert_eq!(frame[..HEADER], [0; HEADER]);
            assert_eq!(frame[HEADER..], vec![0xab; size]);
        }
        assert!(read_frame(&mut input).is_err());
        for n in [0u32, 13, 14, 1515, u32::MAX] {
            assert!(read_frame(&mut n.to_be_bytes().as_slice()).is_err());
        }
        assert!(write_frame(&mut wire, &[0; 25]).is_err());
        assert!(write_frame(&mut wire, &[0; 1527]).is_err());
        Ok(())
    }

    #[test]
    fn rx_delivers_frames_rejects_short_buffers_and_degrades_when_offline() -> Result<()> {
        use virtio_queue::desc::split::Descriptor;
        use vm_memory::{Bytes, GuestAddress};

        let mem = GuestMemoryMmap::from_ranges(&[(GuestAddress(0), 0x10000)])?;
        let make_q = |len: u32, flags: u16| -> Result<Queue> {
            let mut q = Queue::new(8)?;
            q.try_set_desc_table_address(GuestAddress(0x1000))?;
            q.try_set_avail_ring_address(GuestAddress(0x2000))?;
            q.try_set_used_ring_address(GuestAddress(0x3000))?;
            mem.write_obj(Descriptor::new(0x4000, len, flags, 0), GuestAddress(0x1000))?;
            mem.write_obj(1u16, GuestAddress(0x2002))?;
            q.set_ready(true);
            Ok(q)
        };

        // Full frame delivery
        let (tx_in, rx) = mpsc::sync_channel(4);
        let connected = AtomicBool::new(true);
        let mut next = None;
        let mut frame = vec![0u8; HEADER + 14];
        frame[HEADER..].fill(0x5a);
        tx_in.send(frame.clone())?;
        let mut q = make_q(1526, 2)?;
        assert!(service_rx(&connected, &rx, &mut next, &mut q, &mem)?);
        assert_eq!(q.next_used(), 1);
        let mut got = vec![0u8; frame.len()];
        mem.read_slice(&mut got, GuestAddress(0x4000))?;
        assert_eq!(got, frame);

        // Undersized RX descriptor must fail without completing a zero-length used entry
        tx_in.send(frame.clone())?;
        let mut short_q = make_q(HEADER as u32, 2)?;
        assert!(service_rx(&connected, &rx, &mut next, &mut short_q, &mem).is_err());
        assert_eq!(short_q.next_used(), 0);

        // Disconnected TX flips connected to false without failing the VM
        let (tx_out, rx_out) = mpsc::sync_channel(1);
        drop(rx_out);
        mem.write_slice(&frame, GuestAddress(0x4000))?;
        let mut tx_q = make_q(frame.len() as u32, 0)?;
        assert!(service_tx(&tx_out, &connected, &mut tx_q, &mem)?);
        assert!(!connected.load(Ordering::Acquire));

        // Offline RX is a clean no-op
        tx_in.send(frame)?;
        let mut offline_q = make_q(1526, 2)?;
        assert!(!service_rx(
            &connected,
            &rx,
            &mut next,
            &mut offline_q,
            &mem
        )?);
        assert_eq!(offline_q.next_used(), 0);
        Ok(())
    }
}
