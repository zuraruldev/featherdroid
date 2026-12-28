use std::{fs, process::Command};
fn check() -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_featherdroid"));
    cmd.env("SDL_VIDEODRIVER", "missing");
    cmd
}
#[test]
fn rejects_invalid_device_arguments_without_touching_files() {
    for args in [
        vec!["--devices-check"],
        vec!["--disk", "unused"],
        vec!["--check", "--devices-check", "foo"],
        vec!["--linux-check", "foo", "--devices-check", "foo"],
        vec!["--devices-check", "foo", "--disk"],
    ] {
        let out = check().args(args).output().unwrap();
        assert!(!out.status.success());
        assert!(out.stdout.is_empty());
    }
    let out = check()
        .args(["--devices-check", "Cargo.toml"])
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&out.stderr).contains("matching Arch drivers"));
}
#[test]
#[ignore = "requires a trusted Arch kernel package with matching modules and KVM"]
fn verifies_all_devices_on_two_boots_in_both_profiles() {
    let kernel = std::env::var_os("FEATHERDROID_TEST_KERNEL").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let disk = dir.path().join("probe.img");
    for mode in ["--lite", "--general"] {
        let mut cmd = check();
        cmd.args([mode, "--devices-check"]).arg(&kernel);
        if mode == "--lite" {
            cmd.arg("--disk").arg(&disk);
        }
        let out = cmd.output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let text = String::from_utf8(out.stdout).unwrap();
        assert!(
            text.contains("disk=write+reboot+read")
                && text.contains("ethernet=round-trip")
                && text.contains("keyboard=down+up"),
            "{text}"
        );
    }
    assert_eq!(fs::metadata(&disk).unwrap().len(), 8 << 20);
    let bytes = fs::read(&disk).unwrap();
    assert_eq!(&bytes[4096..4112], b"FeatherDroidDisk");
    assert!(bytes[4112..8192].iter().all(|&b| b == 0x5a));
    let retry = check()
        .arg("--devices-check")
        .arg(kernel)
        .arg("--disk")
        .arg(&disk)
        .output()
        .unwrap();
    assert!(!retry.status.success());
    assert_eq!(fs::read(&disk).unwrap(), bytes);
}
