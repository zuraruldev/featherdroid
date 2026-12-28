use anyhow::{Result, ensure};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CpuProfile {
    Eco,
    Balanced,
    Performance,
}

impl CpuProfile {
    #[must_use]
    pub fn default_for(profile: featherdroid::Profile) -> Self {
        match profile {
            featherdroid::Profile::Lite => Self::Eco,
            featherdroid::Profile::General => Self::Balanced,
        }
    }

    pub fn parse(s: &str) -> Result<Self> {
        match s.to_ascii_lowercase().as_str() {
            "eco" => Ok(Self::Eco),
            "balanced" => Ok(Self::Balanced),
            "performance" | "perf" => Ok(Self::Performance),
            _ => anyhow::bail!("unknown CPU profile {s:?}; expected eco, balanced, or performance"),
        }
    }

    #[must_use]
    pub fn next(self) -> Self {
        match self {
            Self::Eco => Self::Balanced,
            Self::Balanced => Self::Performance,
            Self::Performance => Self::Eco,
        }
    }

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Eco => "Eco",
            Self::Balanced => "Balanced",
            Self::Performance => "Perf",
        }
    }

    #[must_use]
    pub fn nice(self) -> i32 {
        match self {
            Self::Eco => 10,
            Self::Balanced => 4,
            Self::Performance => 0,
        }
    }

    /// Best-effort nice adjustment for the current thread (Linux `setpriority` on tid 0
    /// adjusts the calling thread's scheduling priority within unprivileged bounds).
    pub fn apply_current_thread(self) {
        // SAFETY: PRIO_PROCESS with who=0 targets the calling thread on Linux; errors
        // (e.g. lowering nice without CAP_SYS_NICE) are non-fatal and ignored.
        unsafe {
            let _ = libc::setpriority(libc::PRIO_PROCESS, 0, self.nice());
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostMemory {
    pub total_mib: u64,
    pub available_mib: u64,
    pub swap_total_mib: u64,
    pub swap_free_mib: u64,
}

#[must_use]
pub fn parse_meminfo(text: &str) -> Option<HostMemory> {
    let mut total = None;
    let mut avail = None;
    let mut swap_total = 0u64;
    let mut swap_free = 0u64;
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let Some(key) = parts.next() else { continue };
        let Some(val) = parts.next().and_then(|v| v.parse::<u64>().ok()) else {
            continue;
        };
        match key {
            "MemTotal:" => total = Some(val / 1024),
            "MemAvailable:" => avail = Some(val / 1024),
            "SwapTotal:" => swap_total = val / 1024,
            "SwapFree:" => swap_free = val / 1024,
            _ => {}
        }
    }
    Some(HostMemory {
        total_mib: total?,
        available_mib: avail?,
        swap_total_mib: swap_total,
        swap_free_mib: swap_free,
    })
}

#[must_use]
pub fn host_memory() -> Option<HostMemory> {
    let text = std::fs::read_to_string("/proc/meminfo").ok()?;
    parse_meminfo(&text)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryAdvisory {
    pub can_start: bool,
    pub warning: Option<String>,
}

#[must_use]
pub fn check_headroom(guest_mib: usize, mem: HostMemory) -> MemoryAdvisory {
    let needed = guest_mib as u64;
    let total_headroom = mem.available_mib.saturating_add(mem.swap_free_mib);
    if total_headroom < needed {
        return MemoryAdvisory {
            can_start: false,
            warning: Some(format!(
                "Host memory too low: {} MiB available + {} MiB swap free < {} MiB guest",
                mem.available_mib, mem.swap_free_mib, needed
            )),
        };
    }
    if mem.available_mib < needed.saturating_add(384) {
        return MemoryAdvisory {
            can_start: true,
            warning: Some(format!(
                "Tight host RAM: {} MiB available for {} MiB guest (Lite recommended)",
                mem.available_mib, needed
            )),
        };
    }
    MemoryAdvisory {
        can_start: true,
        warning: None,
    }
}

pub fn enforce_headroom(guest_mib: usize) -> Result<Option<String>> {
    let Some(mem) = host_memory() else {
        return Ok(None);
    };
    let adv = check_headroom(guest_mib, mem);
    ensure!(
        adv.can_start,
        "{}",
        adv.warning
            .unwrap_or_else(|| "Insufficient host memory".into())
    );
    Ok(adv.warning)
}

#[must_use]
pub fn available_ram_summary() -> String {
    host_memory().map_or_else(
        || "unavailable".into(),
        |m| format!("{:.1} GiB free", m.available_mib as f64 / 1024.0),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_meminfo_and_checks_headroom() {
        let sample = "MemTotal:        7790000 kB\nMemAvailable:    3500000 kB\nSwapTotal:       3800000 kB\nSwapFree:        3600000 kB\n";
        let mem = parse_meminfo(sample).unwrap();
        assert_eq!(mem.total_mib, 7607);
        assert_eq!(mem.available_mib, 3417);
        assert!(check_headroom(1536, mem).can_start);
        assert!(check_headroom(1536, mem).warning.is_none());

        let tight = HostMemory {
            total_mib: 7600,
            available_mib: 1600,
            swap_total_mib: 3800,
            swap_free_mib: 3000,
        };
        let adv = check_headroom(2048, tight);
        assert!(adv.can_start && adv.warning.is_some());

        let oom = HostMemory {
            total_mib: 2048,
            available_mib: 400,
            swap_total_mib: 512,
            swap_free_mib: 200,
        };
        assert!(!check_headroom(1536, oom).can_start);
    }

    #[test]
    fn cpu_profile_parsing_and_cycling() {
        assert_eq!(CpuProfile::parse("eco").unwrap(), CpuProfile::Eco);
        assert_eq!(CpuProfile::parse("BALANCED").unwrap(), CpuProfile::Balanced);
        assert_eq!(CpuProfile::parse("perf").unwrap(), CpuProfile::Performance);
        assert!(CpuProfile::parse("turbo").is_err());
        assert_eq!(CpuProfile::Eco.next(), CpuProfile::Balanced);
        assert_eq!(CpuProfile::Balanced.next(), CpuProfile::Performance);
        assert_eq!(CpuProfile::Performance.next(), CpuProfile::Eco);
        assert!(CpuProfile::Eco.nice() > CpuProfile::Performance.nice());
    }
}
