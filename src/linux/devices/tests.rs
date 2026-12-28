use super::*;
use virtio_bindings::virtio_mmio::*;
use vm_memory::{Bytes, GuestAddress};

#[test]
fn protects_existing_disks_and_symlinks() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("existing");
    std::fs::write(&path, b"keep").unwrap();
    let link = tmp.path().join("link");
    std::os::unix::fs::symlink(&path, &link).unwrap();
    for p in [&link, &path] {
        assert!(disk::create(Some(p)).is_err());
    }
    assert_eq!(std::fs::read(path).unwrap(), b"keep");
}
#[test]
fn sector_and_frame_bounds() {
    assert_eq!(disk::offset(1, 512, disk::SIZE), Some(512));
    assert_eq!(disk::offset(16383, 512, disk::SIZE), Some(disk::SIZE - 512));
    for (sector, len) in [
        (0, 0),
        (3, 511),
        (16384, 512),
        (u64::MAX, 512),
        (16383, 1024),
    ] {
        assert_eq!(disk::offset(sector, len, disk::SIZE), None);
    }
    assert!(packet::reply(&[0; 12]).is_none());
    assert!(packet::reply(&[0; 2000]).is_none());
    let mut packet = vec![0; 12 + 60];
    packet[12..18].copy_from_slice(&[2, 0, 0, 0, 0, 2]);
    packet[18..24].copy_from_slice(&[2, 0, 0, 0, 0, 1]);
    packet[24..26].copy_from_slice(&[0x88, 0xb5]);
    packet[26..30].copy_from_slice(b"PING");
    let response = packet::reply(&packet).unwrap();
    assert_eq!(&response[12..18], &packet[18..24]);
    assert_eq!(&response[26..30], b"PONG");
}
#[test]
fn mmio_features_queue_setup_and_reset() -> Result<()> {
    let mem = GuestMemoryMmap::from_ranges(&[(GuestAddress(0), 0x10000)])?;
    let mut d = Transport::new(Kind::Block {
        readonly: false,
        size: disk::SIZE,
        userdata: false,
    })?;
    assert_eq!(d.register(VIRTIO_MMIO_MAGIC_VALUE), 0x74726976);
    assert_eq!(d.register(VIRTIO_MMIO_DEVICE_ID), 2);
    assert_eq!(d.register(VIRTIO_MMIO_VERSION), 2);
    d.configure(VIRTIO_MMIO_STATUS, 11, &mem)?;
    assert_eq!(d.register(VIRTIO_MMIO_STATUS) & 8, 0);
    d.configure(VIRTIO_MMIO_STATUS, 0, &mem)?;
    d.configure(VIRTIO_MMIO_DRIVER_FEATURES_SEL, 1, &mem)?;
    d.configure(VIRTIO_MMIO_DRIVER_FEATURES, 1, &mem)?;
    d.configure(VIRTIO_MMIO_STATUS, 11, &mem)?;
    assert_eq!(d.register(VIRTIO_MMIO_STATUS), 11);
    assert!(d.configure(VIRTIO_MMIO_QUEUE_NUM, 3, &mem).is_err());
    d.configure(VIRTIO_MMIO_QUEUE_NUM, 8, &mem)?;
    d.configure(VIRTIO_MMIO_QUEUE_DESC_LOW, 0x1000, &mem)?;
    d.configure(VIRTIO_MMIO_QUEUE_AVAIL_LOW, 0x2000, &mem)?;
    d.configure(VIRTIO_MMIO_QUEUE_USED_LOW, 0x3000, &mem)?;
    d.configure(VIRTIO_MMIO_QUEUE_READY, 1, &mem)?;
    assert_eq!(d.register(VIRTIO_MMIO_QUEUE_READY), 1);
    // Spurious/zero interrupt acks and non-queue register writes must not fail on a ready queue.
    d.configure(VIRTIO_MMIO_INTERRUPT_ACK, 0, &mem)?;
    d.configure(VIRTIO_MMIO_DRIVER_FEATURES_SEL, 2, &mem)?;
    d.configure(VIRTIO_MMIO_DRIVER_FEATURES, 0, &mem)?;
    assert!(d.configure(VIRTIO_MMIO_QUEUE_NUM, 8, &mem).is_err());
    mem.write_obj(9u16, GuestAddress(0x2002))?;
    assert!(ring::pop(&mut d.queues[0], &mem).is_err());
    d.configure(VIRTIO_MMIO_STATUS, 0, &mem)?;
    assert_eq!(d.register(VIRTIO_MMIO_QUEUE_READY), 0);
    Ok(())
}

use virtio_queue::{Queue, desc::split::Descriptor};
fn queue_with(mem: &GuestMemoryMmap, desc: &[Descriptor]) -> Result<Queue> {
    let mut q = Queue::new(8)?;
    q.try_set_desc_table_address(GuestAddress(0x1000))?;
    q.try_set_avail_ring_address(GuestAddress(0x2000))?;
    q.try_set_used_ring_address(GuestAddress(0x3000))?;
    for (i, d) in desc.iter().enumerate() {
        mem.write_obj(*d, GuestAddress(0x1000 + 16 * i as u64))?;
    }
    mem.write_obj(1u16, GuestAddress(0x2002))?;
    q.set_ready(true);
    Ok(q)
}
#[test]
fn rejects_malformed_chains_before_io() -> Result<()> {
    let mem = GuestMemoryMmap::from_ranges(&[(GuestAddress(0), 0x10000)])?;
    for bad in [
        Descriptor::new(0x4000, 16, 1, 0),
        Descriptor::new(0x4000, 16, 1, 9),
        Descriptor::new(0xfffd, 32, 0, 0),
        Descriptor::new(0x5000, 16, 4, 0),
        Descriptor::new(0x5000, 0, 0, 0),
        Descriptor::new(u64::MAX, 512, 0, 0),
    ] {
        let mut q = queue_with(&mem, &[bad])?;
        assert!(ring::pop(&mut q, &mem).is_err());
        assert_eq!(q.next_used(), 0);
    }
    Ok(())
}
#[test]
fn readonly_and_out_of_range_writes_preserve_disk_and_report_ioerr() -> Result<()> {
    use std::os::unix::fs::FileExt;
    let disk = disk::create(None)?;
    let mem = GuestMemoryMmap::from_ranges(&[(GuestAddress(0), 0x10000)])?;
    let desc = [
        Descriptor::new(0x4000, 16, 1, 1),
        Descriptor::new(0x5000, 512, 1, 2),
        Descriptor::new(0x6000, 1, 2, 0),
    ];
    mem.write_obj(1u32, GuestAddress(0x4000))?;
    mem.write_slice(&[0xab; 512], GuestAddress(0x5000))?;
    for (readonly, sector, status) in [(true, 0u64, 1u8), (false, u64::MAX, 1), (false, 0, 0)] {
        let mut q = queue_with(&mem, &desc)?;
        mem.write_obj(sector, GuestAddress(0x4008))?;
        mem.write_obj(255u8, GuestAddress(0x6000))?;
        assert!(disk::service(
            &mut Backing::direct(&disk)?,
            readonly,
            &mut q,
            &mem
        )?);
        assert_eq!(q.next_used(), 1);
        assert_eq!(mem.read_obj::<u8>(GuestAddress(0x6000))?, status);
        let mut data = [0; 512];
        disk.read_exact_at(&mut data, 0)?;
        assert_eq!(data, if status == 0 { [0xab; 512] } else { [0; 512] });
    }
    Ok(())
}
#[test]
fn input_and_network_config_are_bounded() -> Result<()> {
    let mem = GuestMemoryMmap::from_ranges(&[(GuestAddress(0), 0x10000)])?;
    let mut d = Transport::new(Kind::Keyboard)?;
    let mut data = [0; 4];
    d.write(256, &[0x11, 1], &mem)?;
    d.read(264, &mut data);
    assert_eq!(data, [0, 0, 0, 0x40]);
    d.read(4092, &mut data);
    assert_eq!(data, [0; 4]);
    assert!(
        d.write(VIRTIO_MMIO_QUEUE_NOTIFY, &3u32.to_le_bytes(), &mem)
            .is_err()
    );
    let net = Transport::new(Kind::Network)?;
    let mut addr = [0; 6];
    net.read(256, &mut addr);
    assert_eq!(addr, packet::MAC);
    Ok(())
}

#[test]
fn android_cow_keeps_source_unchanged_and_enforces_capacity() -> Result<()> {
    use std::os::unix::fs::FileExt;
    let base = tempfile::tempfile()?;
    base.set_len(32 << 20)?;
    base.write_all_at(&[42; 8192], 16 << 20)?;
    let mut disk = Backing::overlay_with_cap(&base, None, 3)?;
    // Partial write spanning two pages
    disk.write((16 << 20) + 3584, &[17; 1024])?;
    // Second partial write on already-dirty page preserves earlier bytes
    disk.write((16 << 20) + 3584, &[23; 512])?;
    let mut got = [0; 8192];
    disk.read(16 << 20, &mut got)?;
    assert_eq!(got[..3584], [42; 3584]);
    assert_eq!(got[3584..4096], [23; 512]);
    assert_eq!(got[4096..4608], [17; 512]);
    assert_eq!(got[4608..], [42; 3584]);
    // Full aligned page write (3rd dirty page, at cap) + flush
    disk.write(0, &[99; 4096])?;
    disk.flush()?;
    let mut page = [0; 4096];
    disk.read(0, &mut page)?;
    assert_eq!(page, [99; 4096]);
    // 4th distinct dirty page exceeds overlay cap; rewriting dirty page 0 still works
    assert!(disk.write(4096, &[1; 512]).is_err());
    disk.write(0, &[88; 512])?;
    // Out-of-bounds read/write rejected
    assert!(disk.write((32 << 20) - 512, &[1; 1024]).is_err());
    assert!(disk.write(u64::MAX, &[0; 512]).is_err());
    assert!(disk.read((32 << 20) - 512, &mut got[..1024]).is_err());
    assert!(disk.read(u64::MAX, &mut got[..512]).is_err());
    // Base image never modified
    base.read_exact_at(&mut got, 16 << 20)?;
    assert_eq!(got, [42; 8192]);
    base.read_exact_at(&mut page, 0)?;
    assert_eq!(page, [0; 4096]);
    Ok(())
}
#[test]
fn block_advertises_a_transfer_that_fits_the_queue() -> Result<()> {
    let d = Transport::new(Kind::Block {
        readonly: false,
        size: 4 << 30,
        userdata: false,
    })?;
    assert_eq!(d.register(VIRTIO_MMIO_DEVICE_FEATURES) & 6, 6);
    let mut cfg = [0u8; 16];
    d.read(VIRTIO_MMIO_CONFIG, &mut cfg);
    assert_eq!(u64::from_le_bytes(cfg[..8].try_into()?), 8388608);
    assert_eq!(u32::from_le_bytes(cfg[8..12].try_into()?), 128 * 1024);
    assert_eq!(u32::from_le_bytes(cfg[12..16].try_into()?), 4);
    Ok(())
}

#[test]
fn console_queues_transfer_frames_and_host_input() -> Result<()> {
    use crate::linux::channel::{ConsoleInbox, Decoder, GuestMessage, encode_guest};
    let mem = GuestMemoryMmap::from_ranges(&[(GuestAddress(0), 0x10000)])?;
    let d = Transport::new(Kind::Console)?;
    assert_eq!(d.register(VIRTIO_MMIO_DEVICE_ID), 3);

    // TX queue: guest -> host coalesced framed status messages
    let mut wire = encode_guest(&GuestMessage::Status("Booting".into()))?;
    wire.extend_from_slice(&encode_guest(&GuestMessage::Status(
        "Android 12 ready".into(),
    ))?);
    mem.write_slice(&wire, GuestAddress(0x4000))?;
    let mut txq = queue_with(&mem, &[Descriptor::new(0x4000, wire.len() as u32, 0, 0)])?;
    let mut dec = Decoder::default();
    let mut inbox = ConsoleInbox::default();
    assert!(console::service_tx(&mut txq, &mem, &mut dec, &mut inbox)?);
    assert_eq!(inbox.status.as_deref(), Some("Android 12 ready"));
    assert_eq!(txq.next_used(), 1);

    // RX queue: host -> guest chunked across writable descriptor
    let mut rxq = queue_with(&mem, &[Descriptor::new(0x5000, 8, 2, 0)])?;
    let mut pending: VecDeque<u8> = b"0123456789".iter().copied().collect();
    assert!(console::service_rx(&mut rxq, &mem, &mut pending)?);
    let mut got = [0u8; 8];
    mem.read_slice(&mut got, GuestAddress(0x5000))?;
    assert_eq!(&got, b"01234567");
    assert_eq!(pending.len(), 2);
    assert!(!console::service_rx(&mut rxq, &mem, &mut pending)?);
    Ok(())
}
