use std::process::Command;
fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_featherdroid"))
}
#[test]
fn usage_and_errors() {
    let help = bin().arg("--help").output().unwrap();
    assert!(help.status.success());
    assert!(String::from_utf8_lossy(&help.stdout).contains("--check"));
    assert!(!bin().arg("--bogus").output().unwrap().status.success());
    let err = bin().env("SDL_VIDEODRIVER", "missing").output().unwrap();
    assert!(!err.status.success());
    assert!(String::from_utf8_lossy(&err.stderr).contains("--check"));
}
#[test]
#[ignore = "requires KVM"]
fn probes_without_desktop() {
    for mode in ["--general", "--lite"] {
        let out = bin()
            .env("SDL_VIDEODRIVER", "missing")
            .args([mode, "--check"])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(String::from_utf8_lossy(&out.stdout).contains("guest passed"));
    }
}
#[test]
fn bad_arguments_fail_cleanly() {
    use std::os::unix::ffi::OsStrExt;
    for bytes in [b"\xff".as_slice(), b"\x1b[31m"] {
        let out = bin()
            .arg(std::ffi::OsStr::from_bytes(bytes))
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1));
        assert!(!out.stderr.contains(&27));
    }
}
