pub(super) mod archive;
mod backing;
pub(super) use backing::Backing;
mod console;
mod disk;
pub(crate) mod network;
mod packet;
mod ring;
#[cfg(test)]
mod tests;
mod transport;
use crate::linux::channel::{ConsoleInbox, Decoder};
use anyhow::{Context, Result, ensure};
use kvm_ioctls::VmFd;
use std::collections::VecDeque;

use transport::{Kind, Transport};
use virtio_queue::QueueT;
use vm_memory::GuestMemoryMmap;

const FIRST: u64 = 0xd000_0000;
const IRQS: [u32; 4] = [5, 10, 11, 12];
const MAX_CONSOLE_IN: usize = 256 << 10;

pub struct Bus<'a> {
    vm: &'a VmFd,
    mem: &'a GuestMemoryMmap,
    file: Backing<'a>,
    userdata: Option<Backing<'a>>,
    network: Option<network::Network>,
    devices: Vec<Transport>,
    console_decoder: Decoder,
    console_inbox: ConsoleInbox,
    console_in: VecDeque<u8>,
    pub injected: bool,
}
impl<'a> Bus<'a> {
    pub fn new(
        vm: &'a VmFd,
        mem: &'a GuestMemoryMmap,
        file: Backing<'a>,
        readonly: bool,
    ) -> Result<Self> {
        Ok(Self {
            vm,
            mem,
            devices: vec![
                Transport::new(Kind::Block {
                    readonly,
                    size: file.size(),
                    userdata: false,
                })?,
                Transport::new(Kind::Network)?,
                Transport::new(Kind::Keyboard)?,
            ],
            file,
            userdata: None,
            network: None,
            console_decoder: Decoder::default(),
            console_inbox: ConsoleInbox::default(),
            console_in: VecDeque::new(),
            injected: false,
        })
    }
    pub fn block_only(vm: &'a VmFd, mem: &'a GuestMemoryMmap, file: Backing<'a>) -> Result<Self> {
        Ok(Self {
            vm,
            mem,
            devices: vec![Transport::new(Kind::Block {
                readonly: false,
                size: file.size(),
                userdata: false,
            })?],
            file,
            userdata: None,
            network: None,
            console_decoder: Decoder::default(),
            console_inbox: ConsoleInbox::default(),
            console_in: VecDeque::new(),
            injected: false,
        })
    }
    pub fn android_stream(
        vm: &'a VmFd,
        mem: &'a GuestMemoryMmap,
        file: Backing<'a>,
        userdata: Option<Backing<'a>>,
        network: Option<network::Network>,
        width: u32,
        height: u32,
    ) -> Result<Self> {
        let mut devices = vec![
            Transport::new(Kind::Block {
                readonly: false,
                size: file.size(),
                userdata: false,
            })?,
            Transport::new(Kind::Console)?,
        ];
        if let Some(ud) = &userdata {
            devices.push(Transport::new(Kind::Block {
                readonly: false,
                size: ud.size(),
                userdata: true,
            })?);
        }
        if network.is_some() {
            devices.push(Transport::new(Kind::Network)?);
        }
        Ok(Self {
            vm,
            mem,
            network,
            devices,
            file,
            userdata,
            console_decoder: Decoder::with_expected_frame(width, height),
            console_inbox: ConsoleInbox::default(),
            console_in: VecDeque::new(),
            injected: false,
        })
    }
    pub fn flush_network(&mut self) -> Result<()> {
        let Some(net) = self.network.as_mut() else {
            return Ok(());
        };
        let index = self.devices.len() - 1;
        let nic = &mut self.devices[index];
        debug_assert!(matches!(nic.kind, Kind::Network));
        if nic.active() && net.receive(&mut nic.queues[0], self.mem)? {
            self.signal(index)?;
        }
        Ok(())
    }
    pub fn console_rx_room(&self) -> usize {
        MAX_CONSOLE_IN.saturating_sub(self.console_in.len())
    }
    pub fn queue_console_rx(&mut self, bytes: &[u8]) {
        let take = bytes.len().min(self.console_rx_room());
        self.console_in.extend(&bytes[..take]);
    }
    pub fn flush_console_rx(&mut self) -> Result<()> {
        let Some(dev) = self.devices.get_mut(1) else {
            return Ok(());
        };
        if !matches!(dev.kind, Kind::Console) || !dev.active() {
            return Ok(());
        }
        if console::service_rx(&mut dev.queues[0], self.mem, &mut self.console_in)? {
            self.signal(1)?;
        }
        Ok(())
    }
    pub fn take_inbox(&mut self) -> ConsoleInbox {
        std::mem::take(&mut self.console_inbox)
    }
    fn locate(&self, addr: u64) -> Option<(usize, u32)> {
        let relative = addr.checked_sub(FIRST)?;
        let index = (relative / 4096) as usize;
        (index < self.devices.len()).then_some((index, (relative % 4096) as u32))
    }
    pub fn read(&self, addr: u64, data: &mut [u8]) {
        if let Some((i, reg)) = self.locate(addr) {
            self.devices[i].read(reg, data);
        } else {
            data.fill(0xff);
        }
    }
    pub fn write(&mut self, addr: u64, data: &[u8]) -> Result<()> {
        let Some((i, reg)) = self.locate(addr) else {
            return Ok(());
        };
        let d = &mut self.devices[i];
        let Some(q) = d.write(reg, data, self.mem)? else {
            return Ok(());
        };
        let done = match (d.kind, q) {
            (
                Kind::Block {
                    readonly, userdata, ..
                },
                0,
            ) => {
                let backing = if userdata {
                    self.userdata.as_mut().context("userdata disk missing")?
                } else {
                    &mut self.file
                };
                disk::service(backing, readonly, &mut d.queues[0], self.mem)?
            }
            (Kind::Network, 1) => match self.network.as_ref() {
                Some(net) => net.transmit(&mut d.queues[1], self.mem)?,
                None => packet::service(&mut d.queues, self.mem)?,
            },
            // RX refills are serviced before the next KVM_RUN, even without a TX kick.
            (Kind::Keyboard, 1) => {
                let queue = &mut d.queues[1];
                let mut done = false;
                for _ in 0..queue.size() {
                    let Some(req) = ring::pop(queue, self.mem)? else {
                        break;
                    };
                    req.complete(queue, self.mem, &[])?;
                    done = true;
                }
                done
            }
            (Kind::Console, 0) => {
                console::service_rx(&mut d.queues[0], self.mem, &mut self.console_in)?
            }
            (Kind::Console, 1) => console::service_tx(
                &mut d.queues[1],
                self.mem,
                &mut self.console_decoder,
                &mut self.console_inbox,
            )?,
            _ => false,
        };
        if done {
            self.signal(i)?;
        }
        Ok(())
    }
    fn signal(&mut self, index: usize) -> Result<()> {
        self.devices[index].interrupt = true;
        self.vm.set_irq_line(IRQS[index], true)?;
        self.vm.set_irq_line(IRQS[index], false)?;
        Ok(())
    }
    pub fn inject(&mut self) -> Result<()> {
        let keyboard = self
            .devices
            .get_mut(2)
            .context("keyboard is not attached")?;
        ensure!(
            matches!(keyboard.kind, Kind::Keyboard),
            "slot 2 is not a VirtIO keyboard"
        );
        ensure!(keyboard.active() && !self.injected, "keyboard is not ready");
        let q = &mut keyboard.queues[0];
        for event in [
            [1, 0, 30, 0, 1, 0, 0, 0],
            [0; 8],
            [1, 0, 30, 0, 0, 0, 0, 0],
            [0; 8],
        ] {
            let req = ring::pop(q, self.mem)?.context("keyboard has no event buffers")?;
            ensure!(req.input.is_empty(), "invalid input event buffer");
            req.complete(q, self.mem, &event)?;
        }
        self.injected = true;
        self.signal(2)
    }
}

pub fn probe(
    kernel: &std::path::Path,
    ram: usize,
    path: Option<&std::path::Path>,
) -> Result<String> {
    use std::os::unix::fs::FileExt;
    let (kernel_file, archive) = archive::build(kernel, false)?;
    let disk = disk::create(path)?;
    let release = super::boot_file(
        kernel_file,
        ram,
        &archive,
        super::GuestDisk::Probe(Backing::direct(&disk)?, false),
    )
    .context("first device boot")?;
    disk.sync_data()?;
    let mut marker = [0; 16];
    disk.read_exact_at(&mut marker, 4096)?;
    ensure!(
        &marker == b"FeatherDroidDisk",
        "guest did not persist disk marker"
    );
    let (verify_kernel, verify) = archive::build(kernel, true)?;
    let second = super::boot_file(
        verify_kernel,
        ram,
        &verify,
        super::GuestDisk::Probe(Backing::direct(&disk)?, true),
    )
    .context("read-only verification boot")?;
    ensure!(release == second, "kernel version changed between boots");
    Ok(release)
}
