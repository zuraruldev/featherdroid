use std::{fs, process::Command};

fn player() -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_featherdroid"));
    cmd.env("SDL_VIDEODRIVER", "missing");
    cmd
}

#[test]
fn system_info_and_android_cli_validation() {
    let info = player().arg("--system-info").output().unwrap();
    assert!(
        info.status.success(),
        "{}",
        String::from_utf8_lossy(&info.stderr)
    );
    let stdout = String::from_utf8(info.stdout).unwrap();
    assert!(stdout.contains("FeatherDroid v1.1.0"), "{stdout}");
    assert!(stdout.contains("KVM (/dev/kvm):"), "{stdout}");
    assert!(stdout.contains("Edition General:"), "{stdout}");
    assert!(stdout.contains("Edition Lite:"), "{stdout}");
    assert!(stdout.contains("Magic Chess: Go Go"), "{stdout}");
    assert!(stdout.contains("Seven Knights Idle Adventure"), "{stdout}");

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
        vec!["--android-app-check"],
        vec!["--android-app-check", "kernel"],
        vec!["--screenshot", "out.ppm"],
        vec!["--android-check", "k", "i", "--screenshot", "out.ppm"],
        vec!["--persist", "--data-dir", "d", "--android", "k", "r"],
        vec![
            "--lite",
            "--android-app-check",
            "k",
            "r",
            "--launch",
            "com.android.settings",
        ],
        vec!["--android-app-check", "k", "r", "--graphics", "unknown"],
        vec!["--android-app-check", "k", "r", "--cpu-profile", "unknown"],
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
    assert!(fs::read(&shot).unwrap().starts_with(b"P6\n960 540\n255\n"));
}

#[test]
#[ignore = "requires KVM, a trusted Arch kernel package and local ReDroid 12 ext4 image"]
fn android_app_check_persistence_and_native_bridge() {
    let kernel = std::env::var_os("FEATHERDROID_TEST_KERNEL").unwrap();
    let image = std::env::var_os("FEATHERDROID_ANDROID_IMAGE").unwrap();
    let meta = fs::metadata(&image).unwrap();
    let before = (meta.modified().unwrap(), meta.len());
    let data_dir = tempfile::tempdir().unwrap();

    // General edition: persistent general-userdata.img, app listing, native bridge audit, launch Settings.
    let gen_out = player()
        .args(["--general", "--android-app-check"])
        .arg(&kernel)
        .arg(&image)
        .arg("--data-dir")
        .arg(data_dir.path())
        .output()
        .unwrap();
    assert!(
        gen_out.status.success(),
        "{}",
        String::from_utf8_lossy(&gen_out.stderr)
    );
    let gen_text = String::from_utf8(gen_out.stdout).unwrap();
    assert!(
        gen_text.contains("General:")
            && gen_text.contains("1280x720@30")
            && gen_text.contains("general-userdata.img")
            && gen_text.contains("launch=com.android.settings(")
            && gen_text.contains("native_bridge:"),
        "{gen_text}"
    );
    assert!(data_dir.path().join("general-userdata.img").is_file());

    // Lite edition: separate lite-userdata.img, 1536 MiB, balanced display & Eco CPU, clean stop.
    let lite_out = player()
        .args(["--lite", "--android-app-check"])
        .arg(&kernel)
        .arg(&image)
        .arg("--data-dir")
        .arg(data_dir.path())
        .output()
        .unwrap();
    assert!(
        lite_out.status.success(),
        "{}",
        String::from_utf8_lossy(&lite_out.stderr)
    );
    let lite_text = String::from_utf8(lite_out.stdout).unwrap();
    assert!(
        lite_text.contains("Lite:")
            && lite_text.contains("960x540@30")
            && lite_text.contains("1536 MiB")
            && lite_text.contains("lite-userdata.img")
            && lite_text.contains("native_bridge:"),
        "{lite_text}"
    );
    assert!(data_dir.path().join("lite-userdata.img").is_file());

    // Base rootfs image must remain completely unmodified.
    let after = fs::metadata(&image).unwrap();
    assert_eq!((after.modified().unwrap(), after.len()), before);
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

#[test]
fn network_check_is_explicit_and_isolated_from_diagnostics() {
    let help = player().arg("--help").output().unwrap();
    let help = String::from_utf8(help.stdout).unwrap();
    assert!(help.contains("--android-net-check"));
    assert!(help.contains("--offline"));
    for args in [
        vec!["--offline", "--check"],
        vec!["--android-net-check", "k", "r", "--offline"],
        vec!["--android-net-check", "k", "r", "--apk", "app.apk"],
        vec!["--android", "k", "r", "--offline", "--offline"],
    ] {
        assert!(!player().args(args).output().unwrap().status.success());
    }
}

#[test]
fn desktop_player_uses_the_installed_image_and_keeps_data() {
    let root = tempfile::tempdir().unwrap();
    let out = player()
        .env("XDG_DATA_HOME", root.path())
        .args(["--lite", "--player"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("redroid12.img"));
    assert!(!root.path().join("featherdroid/lite-userdata.img").exists());
}
