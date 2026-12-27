use crate::{Input, Profile, frame_range};
use anyhow::{Context, Result, bail, ensure};
use kvm_bindings::{KVM_API_VERSION, kvm_regs, kvm_segment, kvm_userspace_memory_region};
use kvm_ioctls::{Kvm, VcpuExit, VcpuFd, VmFd};
use memmap2::MmapMut;
use std::ops::Range;

const CODE: usize = 0x10000;
const PROGRAM: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/guest.bin"));

// Drop the vCPU and VM before releasing their anonymous mapping.
pub struct Machine {
    cpu: VcpuFd,
    _vm: VmFd,
    ram: MmapMut,
    frame: Range<usize>,
    profile: Profile,
}

fn flat_segment(selector: u16, type_: u8) -> kvm_segment {
    kvm_segment {
        selector,
        type_,
        limit: u32::MAX,
        present: 1,
        db: 1,
        s: 1,
        g: 1,
        ..Default::default()
    }
}

fn setup(cpu: &VcpuFd, profile: Profile) -> Result<()> {
    let data = flat_segment(16, 3);
    let old = cpu.get_sregs()?;
    cpu.set_sregs(&kvm_bindings::kvm_sregs {
        cs: flat_segment(8, 11),
        ds: data,
        es: data,
        ss: data,
        fs: data,
        gs: data,
        cr0: old.cr0 | 1,
        ..old
    })?;
    let (w, h) = profile.geometry();
    cpu.set_regs(&kvm_regs {
        rip: CODE as u64,
        rflags: 2,
        rbx: w.into(),
        rcx: h.into(),
        rsp: 0x80000,
        ..Default::default()
    })?;
    Ok(())
}

impl Machine {
    pub fn boot(profile: Profile) -> Result<Self> {
        let kvm =
            Kvm::new().context("Cannot open /dev/kvm. Check virtualization and your KVM access")?;
        ensure!(
            kvm.get_api_version() == KVM_API_VERSION as i32,
            "unsupported KVM API"
        );
        let mut ram = MmapMut::map_anon(profile.mib() << 20)?;
        let (w, h) = profile.geometry();
        let frame = frame_range(w, h, ram.len())?;
        ensure!(CODE + PROGRAM.len() <= 0x70000, "guest overlaps stack");
        ram[CODE..CODE + PROGRAM.len()].copy_from_slice(PROGRAM);
        let vm = kvm.create_vm().context("KVM could not create the VM")?;
        vm.set_tss_address(0xfffb_d000)?;
        let slot = kvm_userspace_memory_region {
            memory_size: ram.len() as u64,
            userspace_addr: ram.as_mut_ptr() as u64,
            ..Default::default()
        };
        // SAFETY: the mapping is page-aligned, never resized, and outlives both fds.
        // The only vCPU runs synchronously with exclusive access to this machine.
        unsafe {
            vm.set_user_memory_region(slot)?;
        }
        let cpu = vm.create_vcpu(0)?;
        setup(&cpu, profile)?;
        let mut machine = Self {
            cpu,
            _vm: vm,
            ram,
            frame,
            profile,
        };
        machine.draw()?;
        Ok(machine)
    }

    fn draw(&mut self) -> Result<()> {
        loop {
            match self.cpu.run() {
                Ok(VcpuExit::Hlt) => return Ok(()),
                Err(e)
                    if std::io::Error::from_raw_os_error(e.errno()).kind()
                        == std::io::ErrorKind::Interrupted =>
                {
                    continue;
                }
                Ok(exit) => bail!("unexpected KVM exit: {exit:?}"),
                Err(e) => return Err(e).context("KVM_RUN failed"),
            }
        }
    }

    pub fn send(&mut self, event: Input) -> Result<()> {
        let (w, h) = self.profile.geometry();
        let (op, x, y) = match event {
            Input::Left => (1, 0, 0),
            Input::Right => (2, 0, 0),
            Input::Up => (3, 0, 0),
            Input::Down => (4, 0, 0),
            Input::Click(x, y) => {
                ensure!(x < w && y < h, "click outside display");
                (5, x, y)
            }
        };
        self.cpu.set_regs(&kvm_regs {
            rax: op,
            rbx: x.into(),
            rcx: y.into(),
            ..self.cpu.get_regs()?
        })?;
        self.draw()
    }
    pub fn pixels(&self) -> &[u8] {
        &self.ram[self.frame.clone()]
    }
    pub fn pixel(&self, x: u32, y: u32) -> Option<u32> {
        let (w, h) = self.profile.geometry();
        if x >= w || y >= h {
            return None;
        }
        let i = (y as usize * w as usize + x as usize) * 4;
        Some(u32::from_le_bytes(self.pixels()[i..i + 4].try_into().ok()?) & 0xffffff)
    }
}
