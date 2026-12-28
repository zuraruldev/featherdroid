use cpio::newc::{Builder, trailer};
use std::{
    env, fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
};

fn assemble(out: &Path, source: &str, bits: &str, flags: &[&str], name: &str) {
    println!("cargo:rerun-if-changed={source}");
    let object = out.join(format!("{name}.o"));
    let assembled = Command::new("as")
        .args([bits, source, "-o"])
        .arg(&object)
        .status()
        .expect("install GNU binutils (as)");
    assert!(assembled.success(), "assembly failed for {source}");
    let linked = Command::new("ld")
        .args(flags)
        .arg("-o")
        .arg(out.join(name))
        .arg(object)
        .status()
        .expect("install GNU binutils (ld)");
    assert!(linked.success(), "link failed for {source}");
}
fn main() -> std::io::Result<()> {
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    assemble(
        &out,
        "guest/diagnostic.S",
        "--32",
        &["-m", "elf_i386", "-Ttext=0x10000", "--oformat=binary"],
        "guest.bin",
    );
    assemble(
        &out,
        "guest/init.S",
        "--64",
        &["-m", "elf_x86_64", "-static", "-s"],
        "init",
    );
    println!("cargo:rerun-if-changed=guest/apk.rs");
    println!("cargo:rerun-if-changed=guest/ethernet.rs");
    for name in ["devices", "android"] {
        let source = format!("guest/{name}.rs");
        println!("cargo:rerun-if-changed={source}");
        let status = Command::new(env::var_os("RUSTC").unwrap())
            .args([
                "--edition=2024",
                "--target=x86_64-unknown-linux-gnu",
                "-Ctarget-feature=+crt-static",
                "-Cpanic=abort",
                "-Copt-level=s",
                "-Cstrip=symbols",
                &source,
                "-o",
            ])
            .arg(out.join(format!("{name}-init")))
            .status()?;
        assert!(status.success(), "building static {name} init failed");
    }
    let init = fs::read(out.join("init"))?;
    let mut archive = Vec::new();
    Builder::new("dev")
        .ino(1)
        .mode(0o40755)
        .write(&mut archive, 0)
        .finish()?;
    // Encode the device in the guest archive only; the host never creates a node.
    Builder::new("dev/console")
        .ino(2)
        .mode(0o20600)
        .rdev_major(5)
        .rdev_minor(1)
        .write(&mut archive, 0)
        .finish()?;
    let mut file = Builder::new("init")
        .ino(3)
        .mode(0o100755)
        .write(&mut archive, u32::try_from(init.len()).unwrap());
    file.write_all(&init)?;
    file.finish()?;
    trailer(&mut archive)?;
    fs::write(out.join("initramfs.cpio"), archive)
}
