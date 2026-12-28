use anyhow::{Context, Result};
use kvm_ioctls::VmFd;
use std::io::{self, Write};
use vm_superio::{Serial, Trigger, serial::NoEvents};
use vmm_sys_util::eventfd::EventFd;

const LIMIT: usize = 1 << 20;
const STREAM_TAIL: usize = 4096;
pub const READY: &str = "FEATHERDROID_READY pid=1";
#[derive(Default)]
pub struct Log {
    bytes: Vec<u8>,
    start: usize,
    pub version: Option<String>,
    success: bool,
    pub stage: u8,
    android: bool,
    streaming: bool,
    android_stage: u8,
}
impl Log {
    pub fn android() -> Self {
        Self {
            android: true,
            ..Self::default()
        }
    }
    pub fn streaming() -> Self {
        Self {
            streaming: true,
            ..Self::default()
        }
    }
    pub fn ready(&self) -> bool {
        self.success
    }
    pub fn android_ready(&self) -> bool {
        self.android && self.android_stage == 3
    }
    fn finish_line(&mut self) -> io::Result<()> {
        let raw = &self.bytes[self.start..self.bytes.len() - 1];
        let line = raw.strip_suffix(b"\r").unwrap_or(raw);
        self.start = self.bytes.len();
        if self.android {
            self.android_stage = match (self.android_stage, line) {
                (0, b"FD_ANDROID_RELEASE 12") => 1,
                (1, b"FD_ANDROID_BOOT 1") => 2,
                (2, b"FD_ANDROID_PACKAGE android") => 3,
                (_, line) if line.starts_with(b"FD_ANDROID_") => 0,
                (stage, _) => stage,
            };
            if line == b"FD_ANDROID_FAILED" {
                return Err(io::Error::other("Android guest startup failed"));
            }
        }
        self.stage = match (self.stage, line) {
            (0, b"FD_DISK_OK") => 1,
            (1, b"FD_NET_OK") => 2,
            (2, b"FD_INPUT_OPEN") => 3,
            (3, b"FD_KEY_OK") => 4,
            (stage, _) => stage,
        };
        if line == READY.as_bytes() && self.version.is_some() {
            self.success = true;
        }
        let text = String::from_utf8_lossy(line);
        if text.contains("Kernel panic") || text.contains("panicked at") {
            return Err(io::Error::other("guest kernel panic"));
        }
        if self.version.is_none()
            && let Some(version) = text.strip_prefix("FEATHERDROID_RELEASE ")
            && (1..=64).contains(&version.len())
            && version.bytes().all(|b| b.is_ascii_graphic())
        {
            self.version = Some(version.to_owned());
        }
        Ok(())
    }
    pub fn tail(&self) -> String {
        let bytes = &self.bytes[self.bytes.len().saturating_sub(1024)..];
        bytes
            .iter()
            .map(|&b| match b {
                b' '..=b'~' | b'\n' => b as char,
                _ => ' ',
            })
            .collect()
    }
}
impl Write for Log {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if !self.streaming && buf.len() > LIMIT - self.bytes.len() {
            return Err(io::Error::other("serial log exceeds 1 MiB"));
        }
        for &b in buf {
            self.bytes.push(b);
            if b == b'\n' {
                self.finish_line()?;
                if self.streaming && self.bytes.len() > STREAM_TAIL * 2 {
                    let drop = self.bytes.len() - STREAM_TAIL;
                    self.bytes.drain(..drop);
                    self.start = self.bytes.len();
                }
            }
        }
        if self.streaming && self.bytes.len() > STREAM_TAIL * 4 {
            let drop = self.bytes.len() - STREAM_TAIL;
            self.bytes.drain(..drop);
            self.start = self.start.saturating_sub(drop);
        }
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub struct Irq(EventFd);
impl Trigger for Irq {
    type E = io::Error;
    fn trigger(&self) -> io::Result<()> {
        self.0.write(1)
    }
}
pub type Console = Serial<Irq, NoEvents, Log>;
pub fn attach(vm: &VmFd, android: bool) -> Result<Console> {
    let irq = EventFd::new(libc::EFD_NONBLOCK | libc::EFD_CLOEXEC)?;
    vm.register_irqfd(&irq, 4)
        .context("register COM1 interrupt")?;
    let log = if android {
        Log::android()
    } else {
        Log::default()
    };
    Ok(Serial::new(Irq(irq), log))
}
pub fn attach_streaming(vm: &VmFd) -> Result<Console> {
    let irq = EventFd::new(libc::EFD_NONBLOCK | libc::EFD_CLOEXEC)?;
    vm.register_irqfd(&irq, 4)
        .context("register COM1 interrupt")?;
    Ok(Serial::new(Irq(irq), Log::streaming()))
}
