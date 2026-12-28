mod devices;
mod image;
mod serial;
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
fn start_cpu(kvm: &Kvm, cpu: &VcpuFd) -> Result<()> {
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
) -> Result<()> {
    loop {
        match cpu.run() {
            Ok(VcpuExit::IoOut(port, buf)) if (COM1..COM1 + 8).contains(&port) => {
                for byte in buf {
                    console.write((port - COM1) as u8, *byte)?;
                }
                if let Some(devices) = bus.as_mut() {
                    let log = console.writer();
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
            Ok(other) => bail!("Linux stopped before PID 1: {other:?}"),
            Err(e) if e.errno() == libc::EINTR => continue,
            Err(e) => return Err(e).context("KVM_RUN failed"),
        }
    }
}
fn boot(
    path: &Path,
    ram: usize,
    initrd: &[u8],
    disk: Option<(&std::fs::File, bool)>,
) -> Result<String> {
    let memory = image::load(path, ram, initrd)?;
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
    let mut console = serial::attach(&vm)?;
    let mut cpu = vm.create_vcpu(0)?;
    start_cpu(&kvm, &cpu)?;
    let bus = disk
        .map(|(file, readonly)| devices::Bus::new(&vm, &memory, file, readonly))
        .transpose()?;
    run(&mut cpu, &mut console, bus)
        .with_context(|| format!("Guest serial tail:\n{}", console.writer().tail()))?;
    console
        .into_writer()
        .version
        .context("missing kernel release from PID 1")
}

// Only used by the one-shot CLI. Returning an error from main ends this process
// even if a broken kernel is still blocked inside KVM_RUN on the worker thread.
pub fn check(profile: Profile, path: &str, devices: bool, disk: Option<&str>) -> Result<()> {
    let mib = match profile {
        Profile::Lite => 256,
        Profile::General => 512,
    };
    let path = path.to_owned();
    let disk = disk.map(std::path::PathBuf::from);
    let (tx, rx) = mpsc::sync_channel(1);
    let start = Instant::now();
    let worker = std::thread::Builder::new()
        .name("linux-kvm".into())
        .spawn(move || {
            let outcome = if devices {
                devices::probe(Path::new(&path), mib << 20, disk.as_deref())
            } else {
                boot(Path::new(&path), mib << 20, image::INITRD, None)
            };
            let _ = tx.send(outcome);
        })?;
    let result = rx.recv_timeout(LIMIT).map_err(|err| match err {
        mpsc::RecvTimeoutError::Timeout => {
            anyhow::anyhow!("Linux check timed out after {}s", LIMIT.as_secs())
        }
        mpsc::RecvTimeoutError::Disconnected => anyhow::anyhow!("Linux worker failed before PID 1"),
    })?;
    worker
        .join()
        .map_err(|_| anyhow::anyhow!("Linux worker failed"))?;
    let version = result?;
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
