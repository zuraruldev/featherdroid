mod android;
pub mod channel;
mod devices;
pub(crate) use devices::network::helper as network_helper;
mod image;
mod serial;
pub mod session;
mod session_checks;
pub mod storage;
#[cfg(test)]
mod tests;

use anyhow::{Context, Result, bail, ensure};
use featherdroid::Profile;
use kvm_bindings::{
    KVM_API_VERSION, KVM_MAX_CPUID_ENTRIES, KVM_PIT_SPEAKER_DUMMY, kvm_dtable, kvm_pit_config,
    kvm_regs, kvm_segment, kvm_sregs, kvm_userspace_memory_region,
};
use kvm_ioctls::{Kvm, VcpuExit, VcpuFd};
use std::{
    path::Path,
    sync::mpsc,
    time::{Duration, Instant},
};
use vm_memory::{GuestAddress, GuestMemoryBackend};

const LIMIT: Duration = Duration::from_secs(20);
const ANDROID_LIMIT: Duration = Duration::from_secs(180);
const COM1: u16 = 0x3f8;
fn flat(selector: u16, kind: u8) -> kvm_segment {
    kvm_segment {
        selector,
        type_: kind,
        limit: u32::MAX,
        present: 1,
        db: 1,
        s: 1,
        g: 1,
        ..Default::default()
    }
}
pub(super) fn start_cpu(kvm: &Kvm, cpu: &VcpuFd) -> Result<()> {
    let mut cpuid = kvm.get_supported_cpuid(KVM_MAX_CPUID_ENTRIES)?;
    // The supported CPUID snapshot may contain the host thread's APIC ID.
    for leaf in cpuid.as_mut_slice() {
        match leaf.function {
            1 => leaf.ebx = (leaf.ebx & 0xffff) | (1 << 16),
            0xb | 0x1f => leaf.edx = 0,
            _ => {}
        }
    }
    cpu.set_cpuid2(&cpuid)?;
    let data = flat(0x18, 3);
    let old = cpu.get_sregs()?;
    cpu.set_sregs(&kvm_sregs {
        cs: flat(0x10, 11),
        ds: data,
        es: data,
        ss: data,
        fs: data,
        gs: data,
        cr0: old.cr0 | 1,
        gdt: kvm_dtable {
            base: image::GDT,
            limit: 31,
            ..Default::default()
        },
        ..old
    })?;
    cpu.set_regs(&kvm_regs {
        rip: image::ENTRY,
        rsi: image::PARAMS,
        rflags: 2,
        rsp: 0x80000,
        ..Default::default()
    })?;
    Ok(())
}
fn run(
    cpu: &mut VcpuFd,
    console: &mut serial::Console,
    mut bus: Option<devices::Bus<'_>>,
    android: bool,
) -> Result<()> {
    loop {
        match cpu.run() {
            Ok(VcpuExit::IoOut(port, buf)) if (COM1..COM1 + 8).contains(&port) => {
                for byte in buf {
                    console.write((port - COM1) as u8, *byte)?;
                }
                if let Some(devices) = bus.as_mut() {
                    let log = console.writer();
                    if android {
                        if log.android_ready() {
                            return Ok(());
                        }
                        continue;
                    }
                    if log.stage == 3 && !devices.injected {
                        devices.inject()?;
                    }
                    if log.ready() {
                        ensure!(
                            log.stage == 4 && devices.injected,
                            "guest omitted device checks"
                        );
                    }
                }
                if console.writer().ready() {
                    return Ok(());
                }
            }
            Ok(VcpuExit::IoIn(port, buf)) if (COM1..COM1 + 8).contains(&port) => {
                for b in buf {
                    *b = console.read((port - COM1) as u8);
                }
            }
            // Without a real-time clock, don't leave its update-in-progress bit set.
            Ok(VcpuExit::IoIn(0x71, buf)) => buf.fill(0),
            Ok(VcpuExit::MmioRead(addr, buf)) => match &bus {
                Some(devices) => devices.read(addr, buf),
                None => buf.fill(0xff),
            },
            Ok(VcpuExit::MmioWrite(addr, buf)) => {
                if let Some(devices) = bus.as_mut() {
                    devices.write(addr, buf)?;
                }
            }
            Ok(VcpuExit::IoIn(_, buf)) => buf.fill(0xff),
            Ok(VcpuExit::IoOut(_, _)) => {}
            Ok(other) => bail!("VM stopped before guest confirmation: {other:?}"),
            Err(e) if e.errno() == libc::EINTR => continue,
            Err(e) => return Err(e).context("KVM_RUN failed"),
        }
    }
}
enum GuestDisk<'a> {
    None,
    Probe(devices::Backing<'a>, bool),
    Android(devices::Backing<'a>),
}
fn boot(path: &Path, ram: usize, initrd: &[u8], disk: GuestDisk<'_>) -> Result<String> {
    let is_android = matches!(disk, GuestDisk::Android(_));
    let memory = image::load(path, ram, initrd, is_android)?;
    boot_memory(memory, ram, disk)
}
fn boot_file(
    file: std::fs::File,
    ram: usize,
    initrd: &[u8],
    disk: GuestDisk<'_>,
) -> Result<String> {
    let is_android = matches!(disk, GuestDisk::Android(_));
    let memory = image::load_file(file, ram, initrd, is_android)?;
    boot_memory(memory, ram, disk)
}
fn boot_memory(
    memory: vm_memory::GuestMemoryMmap,
    ram: usize,
    disk: GuestDisk<'_>,
) -> Result<String> {
    let is_android = matches!(disk, GuestDisk::Android(_));
    let kvm = Kvm::new().context("cannot open /dev/kvm; check virtualization and permissions")?;
    ensure!(
        kvm.get_api_version() == KVM_API_VERSION as i32,
        "unsupported KVM API"
    );
    let vm = kvm.create_vm()?;
    vm.set_tss_address(0xfffb_d000)?;
    vm.set_identity_map_address(0xfffb_c000)?;
    vm.create_irq_chip()?;
    vm.create_pit2(kvm_pit_config {
        flags: KVM_PIT_SPEAKER_DUMMY,
        ..Default::default()
    })?;
    let region = kvm_userspace_memory_region {
        memory_size: ram as u64,
        userspace_addr: memory.get_host_address(GuestAddress(0))? as u64,
        ..Default::default()
    };
    // SAFETY: one contiguous mapping covers all guest RAM. The VM and vCPU are
    // local to this thread and dropped before memory, including on error.
    unsafe {
        vm.set_user_memory_region(region)?;
    }
    let mut console = serial::attach(&vm, is_android)?;
    let mut cpu = vm.create_vcpu(0)?;
    start_cpu(&kvm, &cpu)?;
    let bus = match disk {
        GuestDisk::None => None,
        GuestDisk::Probe(file, readonly) => Some(devices::Bus::new(&vm, &memory, file, readonly)?),
        GuestDisk::Android(file) => Some(devices::Bus::block_only(&vm, &memory, file)?),
    };
    run(&mut cpu, &mut console, bus, is_android)
        .with_context(|| format!("Guest serial tail:\n{}", console.writer().tail()))?;
    console
        .into_writer()
        .version
        .context("missing kernel release from PID 1")
}

pub enum Check {
    Kernel,
    Devices(Option<std::path::PathBuf>),
    Android(std::path::PathBuf),
}
impl Check {
    fn execute(&self, kernel: &Path, ram: usize) -> Result<String> {
        match self {
            Self::Kernel => boot(kernel, ram, image::INITRD, GuestDisk::None),
            Self::Devices(disk) => devices::probe(kernel, ram, disk.as_deref()),
            Self::Android(root) => android::boot(kernel, root, ram),
        }
    }
    fn memory(&self, profile: Profile) -> usize {
        match (self, profile) {
            (Self::Android(_), Profile::Lite) => 1536,
            (Self::Android(_), Profile::General) => 2048,
            (_, Profile::Lite) => 256,
            (_, Profile::General) => 512,
        }
    }
}

// CLI only: returning an error from main ends the process even if a vCPU
// is blocked inside KVM_RUN. Never use this for a long-lived desktop worker.
pub fn check(profile: Profile, path: &str, check: Check) -> Result<()> {
    let devices = matches!(check, Check::Devices(_));
    let android = matches!(check, Check::Android(_));
    let limit = if android { ANDROID_LIMIT } else { LIMIT };
    let mib = check.memory(profile);
    let path = path.to_owned();
    let (tx, rx) = mpsc::sync_channel(1);
    let start = Instant::now();
    let worker = std::thread::Builder::new()
        .name("linux-kvm".into())
        .spawn(move || {
            let _ = tx.send(check.execute(Path::new(&path), mib << 20));
        })?;
    let result = rx.recv_timeout(limit).map_err(|err| match err {
        mpsc::RecvTimeoutError::Timeout => {
            anyhow::anyhow!("Guest check timed out after {}s", limit.as_secs())
        }
        mpsc::RecvTimeoutError::Disconnected => {
            anyhow::anyhow!("Guest worker stopped without a result")
        }
    })?;
    worker
        .join()
        .map_err(|_| anyhow::anyhow!("Linux worker failed"))?;
    let version = result?;
    if android {
        println!(
            "{profile:?}: KVM, {mib} MiB guest, Linux {version}, Android 12 in {} ms\nsys.boot_completed=1 package=android",
            start.elapsed().as_millis()
        );
        return Ok(());
    }
    if devices {
        println!(
            "{profile:?}: KVM, {mib} MiB guest, Linux version {version}, two boots in {} ms\ndisk=write+reboot+read ethernet=round-trip keyboard=down+up",
            start.elapsed().as_millis()
        );
        return Ok(());
    }
    println!(
        "{profile:?}: KVM, {mib} MiB guest, Linux version {version}, PID 1 in {} ms\n{}",
        start.elapsed().as_millis(),
        serial::READY
    );
    Ok(())
}
