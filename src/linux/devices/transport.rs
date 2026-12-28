use super::{disk, packet};
use anyhow::{Result, bail, ensure};
use virtio_bindings::virtio_mmio::*;
use virtio_queue::{Queue, QueueT};
use vm_memory::{GuestAddress, GuestMemoryMmap};

const VERSION_1: u64 = 1 << 32;
const FEATURES_OK: u32 = 8;
const DRIVER_OK: u32 = 4;
const MAX_QUEUE: u16 = 128;
#[derive(Clone, Copy)]
pub enum Kind {
    Block {
        readonly: bool,
        size: u64,
        userdata: bool,
    },
    Network,
    Keyboard,
    Console,
}
impl Kind {
    fn features(self) -> u64 {
        VERSION_1
            | match self {
                Self::Block { readonly, .. } => {
                    (1 << 9) | (1 << 2) | (1 << 1) | (u64::from(readonly) << 5)
                }
                Self::Network => 1 << 5,
                Self::Keyboard | Self::Console => 0,
            }
    }
    fn id(self) -> u32 {
        match self {
            Self::Block { .. } => 2,
            Self::Network => 1,
            Self::Keyboard => 18,
            Self::Console => 3,
        }
    }
}
pub struct Transport {
    pub kind: Kind,
    pub queues: Vec<Queue>,
    selected: usize,
    status: u32,
    device_page: u32,
    driver_page: u32,
    features: u64,
    pub interrupt: bool,
    input_select: [u8; 2],
}
impl Transport {
    pub fn new(kind: Kind) -> Result<Self> {
        let count = if matches!(kind, Kind::Block { .. }) {
            1
        } else {
            2
        };
        let queues = (0..count)
            .map(|_| Queue::new(MAX_QUEUE))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            kind,
            queues,
            selected: 0,
            status: 0,
            device_page: 0,
            driver_page: 0,
            features: 0,
            interrupt: false,
            input_select: [0; 2],
        })
    }
    pub fn register(&self, reg: u32) -> u32 {
        let q = self.queues.get(self.selected);
        match reg {
            VIRTIO_MMIO_MAGIC_VALUE => 0x74726976,
            VIRTIO_MMIO_VERSION => 2,
            VIRTIO_MMIO_DEVICE_ID => self.kind.id(),
            VIRTIO_MMIO_VENDOR_ID => 0x4644,
            VIRTIO_MMIO_DEVICE_FEATURES if self.device_page < 2 => {
                (self.kind.features() >> (32 * self.device_page)) as u32
            }
            VIRTIO_MMIO_QUEUE_NUM_MAX => q.map_or(0, |q| u32::from(q.max_size())),
            VIRTIO_MMIO_QUEUE_READY => u32::from(q.is_some_and(QueueT::ready)),
            VIRTIO_MMIO_INTERRUPT_STATUS => self.interrupt.into(),
            VIRTIO_MMIO_STATUS => self.status,
            VIRTIO_MMIO_SHM_LEN_LOW | VIRTIO_MMIO_SHM_LEN_HIGH => u32::MAX,
            _ => 0,
        }
    }
    fn config(&self) -> [u8; 136] {
        let mut cfg = [0; 136];
        match self.kind {
            Kind::Block { size, .. } => {
                cfg[..8].copy_from_slice(&(size / disk::SECTOR).to_le_bytes());
                // Limit Linux read-ahead to four 128 KiB segments plus header/status.
                cfg[8..12].copy_from_slice(&(128u32 * 1024).to_le_bytes());
                cfg[12..16].copy_from_slice(&4u32.to_le_bytes());
            }
            Kind::Network => cfg[..6].copy_from_slice(&packet::MAC),
            Kind::Keyboard => {
                cfg[..2].copy_from_slice(&self.input_select);
                let data: &[u8] = match self.input_select {
                    [1, _] => b"FeatherDroid keyboard",
                    [3, _] => &[6, 0, 1, 0, 1, 0, 1, 0],
                    [0x11, 1] => &[0, 0, 0, 0x40], // EV_KEY, KEY_A (30)
                    _ => &[],
                };
                cfg[2] = data.len() as u8;
                cfg[8..8 + data.len()].copy_from_slice(data);
            }
            Kind::Console => {}
        }
        cfg
    }
    pub fn read(&self, reg: u32, bytes: &mut [u8]) {
        bytes.fill(0);
        if reg >= VIRTIO_MMIO_CONFIG {
            let off = (reg - VIRTIO_MMIO_CONFIG) as usize;
            if let Some(data) = self.config().get(off..off + bytes.len()) {
                bytes.copy_from_slice(data);
            }
        } else if bytes.len() == 4 {
            bytes.copy_from_slice(&self.register(reg).to_le_bytes());
        }
    }
    pub fn write(
        &mut self,
        reg: u32,
        bytes: &[u8],
        mem: &GuestMemoryMmap,
    ) -> Result<Option<usize>> {
        if reg >= VIRTIO_MMIO_CONFIG {
            let off = (reg - VIRTIO_MMIO_CONFIG) as usize;
            if let Some(data) = self.input_select.get_mut(off..off + bytes.len()) {
                data.copy_from_slice(bytes);
            }
            return Ok(None);
        }
        let v = u32::from_le_bytes(bytes.try_into()?);
        if reg == VIRTIO_MMIO_QUEUE_NOTIFY {
            ensure!((v as usize) < self.queues.len(), "invalid queue index");
            if self.active() {
                return Ok(Some(v as usize));
            }
        } else {
            self.configure(reg, v, mem)?;
        }
        Ok(None)
    }
    pub fn active(&self) -> bool {
        self.status & (FEATURES_OK | DRIVER_OK | 128) == FEATURES_OK | DRIVER_OK
    }
    pub fn configure(&mut self, reg: u32, v: u32, mem: &GuestMemoryMmap) -> Result<()> {
        match reg {
            VIRTIO_MMIO_STATUS if v == 0 => *self = Self::new(self.kind)?,
            VIRTIO_MMIO_STATUS => {
                let valid =
                    self.features & !self.kind.features() == 0 && self.features & VERSION_1 != 0;
                self.status = if valid { v } else { v & !FEATURES_OK };
            }
            VIRTIO_MMIO_DEVICE_FEATURES_SEL => self.device_page = v,
            VIRTIO_MMIO_DRIVER_FEATURES_SEL => self.driver_page = v,
            VIRTIO_MMIO_DRIVER_FEATURES => {
                if self.driver_page < 2 {
                    let shift = 32 * self.driver_page;
                    self.features =
                        (self.features & !(0xffff_ffffu64 << shift)) | (u64::from(v) << shift);
                }
            }
            VIRTIO_MMIO_QUEUE_SEL => self.selected = v as usize,
            VIRTIO_MMIO_INTERRUPT_ACK => {
                if v & 1 != 0 {
                    self.interrupt = false;
                }
            }
            VIRTIO_MMIO_QUEUE_NUM
            | VIRTIO_MMIO_QUEUE_DESC_LOW
            | VIRTIO_MMIO_QUEUE_DESC_HIGH
            | VIRTIO_MMIO_QUEUE_AVAIL_LOW
            | VIRTIO_MMIO_QUEUE_AVAIL_HIGH
            | VIRTIO_MMIO_QUEUE_USED_LOW
            | VIRTIO_MMIO_QUEUE_USED_HIGH
            | VIRTIO_MMIO_QUEUE_READY => {
                if let Some(q) = self.queues.get_mut(self.selected) {
                    set_queue(q, reg, v, mem)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
}
fn set_queue(q: &mut Queue, reg: u32, v: u32, mem: &GuestMemoryMmap) -> Result<()> {
    ensure!(
        !q.ready() || reg == VIRTIO_MMIO_QUEUE_READY,
        "cannot alter a ready queue"
    );
    match reg {
        VIRTIO_MMIO_QUEUE_NUM => q.try_set_size(u16::try_from(v)?)?,
        VIRTIO_MMIO_QUEUE_DESC_LOW => q.try_set_desc_table_address(GuestAddress(v.into()))?,
        VIRTIO_MMIO_QUEUE_AVAIL_LOW => q.try_set_avail_ring_address(GuestAddress(v.into()))?,
        VIRTIO_MMIO_QUEUE_USED_LOW => q.try_set_used_ring_address(GuestAddress(v.into()))?,
        VIRTIO_MMIO_QUEUE_DESC_HIGH
        | VIRTIO_MMIO_QUEUE_AVAIL_HIGH
        | VIRTIO_MMIO_QUEUE_USED_HIGH
            if v != 0 =>
        {
            bail!("queue exceeds 32-bit guest RAM")
        }
        VIRTIO_MMIO_QUEUE_READY => {
            q.set_ready(v == 1);
            ensure!(v == 0 || q.is_valid(mem), "invalid guest queue layout");
        }
        _ => {}
    }
    Ok(())
}
