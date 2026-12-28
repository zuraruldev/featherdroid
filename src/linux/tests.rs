use super::*;
use linux_loader::loader::bootparam::setup_header;
use std::io::Write;

#[test]
fn archive_contains_console_and_a_static_x86_init() {
    use cpio::newc::Reader;
    let dir = Reader::new(image::INITRD).unwrap();
    assert_eq!(dir.entry().name(), "dev");
    let console = Reader::new(dir.finish().unwrap()).unwrap();
    let node = console.entry();
    assert_eq!(
        (
            node.name(),
            node.mode(),
            node.rdev_major(),
            node.rdev_minor()
        ),
        ("dev/console", 0o20600, 5, 1)
    );
    let init = Reader::new(console.finish().unwrap()).unwrap();
    assert_eq!(
        (init.entry().name(), init.entry().mode()),
        ("init", 0o100755)
    );
    let mut elf = vec![];
    let rest = init.to_writer(&mut elf).unwrap();
    assert!(elf.starts_with(b"\x7fELF\x02\x01"));
    assert_eq!(&elf[18..20], &62u16.to_le_bytes());
    assert!(Reader::new(rest).unwrap().entry().is_trailer());
    assert!(image::INITRD.len() < 65536);
}
#[test]
fn layout_rejects_incompatible_images_and_overlaps() {
    let good = setup_header {
        header: 0x53726448,
        boot_flag: 0xaa55,
        version: 0x20f,
        loadflags: 1,
        xloadflags: 1,
        relocatable_kernel: 1,
        kernel_alignment: 2 << 20,
        init_size: 72 << 20,
        syssize: 1 << 20,
        initrd_addr_max: 0x7fffffff,
        cmdline_size: 2047,
        setup_sects: 4,
        ..Default::default()
    };
    let valid = |h| image::validate(h, 17 << 20, 256 << 20, image::INITRD.len());
    assert!(valid(good).is_ok());
    for header in [
        setup_header { header: 0, ..good },
        setup_header {
            boot_flag: 0,
            ..good
        },
        setup_header {
            version: 0x200,
            ..good
        },
        setup_header {
            xloadflags: 0,
            ..good
        },
        setup_header {
            kernel_alignment: 0,
            ..good
        },
        setup_header {
            init_size: u32::MAX,
            ..good
        },
        setup_header {
            initrd_addr_max: 0x100000,
            ..good
        },
        setup_header {
            cmdline_size: 0,
            ..good
        },
        setup_header {
            syssize: u32::MAX,
            ..good
        },
    ] {
        assert!(valid(header).is_err());
    }
    assert!(image::validate(good, 4096, 256 << 20, image::INITRD.len()).is_err());
}
#[test]
fn serial_requires_kernel_then_exact_line_and_limits_output() {
    let mut log = serial::Log::default();
    log.write_all(b"FEATHERDROID_READY pid=1\n").unwrap();
    assert!(!log.ready());
    log.write_all(b"FEATHERDROID_RELEASE 6.18.71-test\r\ncmdline FEATHERDROID_READY pid=1\n")
        .unwrap();
    assert!(!log.ready());
    log.write_all(b"FEATHERDROID_READY pid=1\r\n").unwrap();
    assert!(log.ready());
    assert_eq!(log.version.as_deref(), Some("6.18.71-test"));
    assert!(log.write_all(&vec![0; 1024 * 1024 + 1]).is_err());
    let mut panic = serial::Log::default();
    assert!(
        panic
            .write_all(b"Kernel panic - not syncing: failure\n")
            .is_err()
    );
}

#[test]
fn android_needs_ordered_guest_evidence() {
    let mut non_android = serial::Log::default();
    writeln!(non_android, "FEATHERDROID_RELEASE 6.18.1").unwrap();
    writeln!(non_android, "FEATHERDROID_RELEASE spoofed").unwrap();
    writeln!(non_android, "FD_ANDROID_FAILED").unwrap();
    writeln!(non_android, "FD_ANDROID_RELEASE 12").unwrap();
    writeln!(non_android, "FD_ANDROID_BOOT 1").unwrap();
    writeln!(non_android, "FD_ANDROID_PACKAGE android").unwrap();
    assert_eq!(non_android.version.as_deref(), Some("6.18.1"));
    assert!(!non_android.android_ready());

    let mut log = serial::Log::android();
    for line in [
        "FEATHERDROID_RELEASE 6.18",
        "FEATHERDROID_READY pid=1",
        "FD_ANDROID_PACKAGE android",
        "FD_ANDROID_BOOT 1",
        "FD_ANDROID_RELEASE 12",
        "FD_ANDROID_BOOT 0",
        "FD_ANDROID_BOOT 1",
        "FD_ANDROID_PACKAGE android",
        "cmdline FD_ANDROID_BOOT 1",
    ] {
        writeln!(log, "{line}").unwrap();
        assert!(!log.android_ready());
    }
    log.write_all(b"FD_ANDROID_RELEASE 12\r\nFD_ANDROID_BOOT 1\r\nFD_ANDROID_PACKAGE android\r")
        .unwrap();
    assert!(!log.android_ready());
    log.write_all(b"\n").unwrap();
    assert!(log.android_ready());

    let mut failed = serial::Log::android();
    assert!(writeln!(failed, "FD_ANDROID_FAILED").is_err());

    let mut stream = serial::Log::streaming();
    for _ in 0..400 {
        writeln!(stream, "normal android log line 0123456789abcdef").unwrap();
    }
    assert!(stream.tail().contains("normal android log line"));
    assert!(writeln!(stream, "Kernel panic - not syncing: boom").is_err());
}
