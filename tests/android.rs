use std::{fs, process::Command};
fn player() -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_featherdroid"));
    cmd.env("SDL_VIDEODRIVER", "missing");
    cmd
}
#[test]
fn android_requires_an_explicit_safe_image() {
    let tmp = tempfile::tempdir().unwrap();
    let bad = tmp.path().join("bad.img");
    fs::write(&bad, b"never overwrite").unwrap();
    let link = tmp.path().join("link.img");
    std::os::unix::fs::symlink(&bad, &link).unwrap();
    let non_ext4 = tmp.path().join("non_ext4.img");
    fs::write(&non_ext4, vec![0u8; 4096]).unwrap();
    let unaligned = tmp.path().join("unaligned.img");
    fs::write(&unaligned, vec![0u8; 4097]).unwrap();
    let huge = tmp.path().join("huge.img");
    fs::File::create(&huge)
        .unwrap()
        .set_len((16u64 << 30) + 4096)
        .unwrap();
    for path in [
        &bad,
        &link,
        &non_ext4,
        &unaligned,
        &huge,
        &tmp.path().join("absent.img"),
    ] {
        let out = player()
            .args(["--android-check", "kernel"])
            .arg(path)
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("Android image"),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(out.stdout.is_empty());
    }
    assert_eq!(fs::read(&bad).unwrap(), b"never overwrite");
    for args in [
        vec!["--android-check"],
        vec!["--android-check", "kernel"],
        vec!["--android-check", "k", "i", "--disk", "test.img"],
        vec!["--check", "--android-check", "k", "i"],
        vec!["--android"],
        vec!["--android", "kernel"],
        vec!["--android-frame-check"],
        vec!["--android-frame-check", "kernel"],
        vec!["--screenshot", "out.ppm"],
        vec!["--android-check", "k", "i", "--screenshot", "out.ppm"],
    ] {
        assert!(!player().args(args).output().unwrap().status.success());
    }
}
#[test]
#[ignore = "requires KVM, a trusted Arch kernel package and local ReDroid 12 ext4 image"]
fn android_stream_renders_frames_and_accepts_input() {
    let kernel = std::env::var_os("FEATHERDROID_TEST_KERNEL").unwrap();
    let image = std::env::var_os("FEATHERDROID_ANDROID_IMAGE").unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let shot = tmp.path().join("android.ppm");
    let out = player()
        .args(["--lite", "--android-frame-check"])
        .arg(&kernel)
        .arg(&image)
        .arg("--screenshot")
        .arg(&shot)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(
        text.contains("Android 12 frames=") && text.contains("clean stop in"),
        "{text}"
    );
    assert!(fs::read(&shot).unwrap().starts_with(b"P6\n640 360\n255\n"));
}
#[test]
#[ignore = "requires KVM, a trusted Arch kernel package and local ReDroid 12 ext4 image"]
fn android_framework_responds_in_both_profiles() {
    let kernel = std::env::var_os("FEATHERDROID_TEST_KERNEL").unwrap();
    let image = std::env::var_os("FEATHERDROID_ANDROID_IMAGE").unwrap();
    let meta = fs::metadata(&image).unwrap();
    let before = (meta.modified().unwrap(), meta.len());
    for mode in ["--lite", "--general"] {
        let out = player()
            .args([mode, "--android-check"])
            .arg(&kernel)
            .arg(&image)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let text = String::from_utf8(out.stdout).unwrap();
        assert!(
            text.contains("Android 12")
                && text.contains("sys.boot_completed=1")
                && text.contains("package=android"),
            "{text}"
        );
        let after = fs::metadata(&image).unwrap();
        assert_eq!((after.modified().unwrap(), after.len()), before);
    }
}
