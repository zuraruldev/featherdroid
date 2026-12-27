use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=guest/diagnostic.S");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let object = out.join("diagnostic.o");
    let assembled = Command::new("as")
        .args(["--32", "guest/diagnostic.S", "-o"])
        .arg(&object)
        .status()
        .expect("install GNU binutils (as)");
    assert!(assembled.success(), "guest assembly failed");
    let linked = Command::new("ld")
        .args(["-m", "elf_i386", "-Ttext=0x10000", "--oformat=binary", "-o"])
        .arg(out.join("guest.bin"))
        .arg(object)
        .status()
        .expect("install GNU binutils (ld)");
    assert!(linked.success(), "guest link failed");
}
