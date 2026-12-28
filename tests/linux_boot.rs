use std::process::Command;

fn player() -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_featherdroid"));
    cmd.env("SDL_VIDEODRIVER", "missing");
    cmd
}
#[test]
fn rejects_bad_kernel_and_bad_combinations() {
    for (args, expected) in [
        (vec!["--linux-check"], "requires a kernel path"),
        (vec!["--linux-check", "Cargo.toml"], "bzImage"),
        (vec!["--linux-check", "."], "regular file"),
        (vec!["--linux-check", "missing-vmlinuz"], "open kernel"),
        (
            vec!["--check", "--linux-check", "Cargo.toml"],
            "conflicting",
        ),
    ] {
        let out = player().args(args).output().unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success() && err.contains(expected), "{err}");
        assert!(out.stdout.is_empty());
    }
}
#[test]
#[ignore = "requires KVM and FEATHERDROID_TEST_KERNEL pointing to a trusted bzImage"]
fn boots_linux_to_pid_one_in_both_profiles() {
    let kernel =
        std::env::var_os("FEATHERDROID_TEST_KERNEL").expect("set FEATHERDROID_TEST_KERNEL");
    for (mode, ram) in [("--lite", "256 MiB"), ("--general", "512 MiB")] {
        let out = player()
            .args([mode, "--linux-check"])
            .arg(&kernel)
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            stdout.contains(ram) && stdout.contains("Linux version "),
            "{stdout}"
        );
        assert_eq!(
            stdout
                .lines()
                .filter(|line| *line == "FEATHERDROID_READY pid=1")
                .count(),
            1
        );
    }
}
