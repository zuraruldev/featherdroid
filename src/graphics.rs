use anyhow::{Result, bail};
use featherdroid::Profile;
use std::{fs, sync::OnceLock};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayPreset {
    Eco,
    Balanced,
    Hd,
    Smooth,
}

impl DisplayPreset {
    #[must_use]
    pub fn default_for(profile: Profile) -> Self {
        match profile {
            Profile::Lite => Self::Balanced,
            Profile::General => Self::Hd,
        }
    }

    pub fn parse(s: &str) -> Result<Self> {
        match s.to_ascii_lowercase().as_str() {
            "eco" => Ok(Self::Eco),
            "balanced" => Ok(Self::Balanced),
            "hd" => Ok(Self::Hd),
            "smooth" => Ok(Self::Smooth),
            _ => bail!("unknown graphics preset {s:?}; expected eco, balanced, hd, or smooth"),
        }
    }

    #[must_use]
    pub fn next(self) -> Self {
        match self {
            Self::Eco => Self::Balanced,
            Self::Balanced => Self::Hd,
            Self::Hd => Self::Smooth,
            Self::Smooth => Self::Eco,
        }
    }

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Eco => "Eco 360p",
            Self::Balanced => "Balanced 540p",
            Self::Hd => "HD 720p",
            Self::Smooth => "720p 60",
        }
    }

    #[must_use]
    pub fn params(self) -> (u32, u32, u32, u32) {
        match self {
            Self::Eco => (640, 360, 160, 15),
            Self::Balanced => (960, 540, 200, 30),
            Self::Hd => (1280, 720, 240, 30),
            Self::Smooth => (1280, 720, 240, 60),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuAdapter {
    pub node: String,
    pub driver: String,
    pub pci_id: String,
    pub mesa_render_capable: bool,
}

#[must_use]
pub fn parse_drm_uevent(node: &str, text: &str) -> Option<GpuAdapter> {
    let mut driver = None;
    let mut pci_id = String::new();
    for line in text.lines() {
        if let Some(d) = line.strip_prefix("DRIVER=") {
            driver = Some(d.trim().to_owned());
        } else if let Some(id) = line.strip_prefix("PCI_ID=") {
            pci_id = id.trim().to_owned();
        }
    }
    let driver = driver?;
    let mesa_render_capable = matches!(
        driver.as_str(),
        "i915" | "xe" | "amdgpu" | "radeon" | "nouveau" | "virtio-pci"
    );
    Some(GpuAdapter {
        node: node.to_owned(),
        driver,
        pci_id,
        mesa_render_capable,
    })
}

#[must_use]
pub fn detect_gpus() -> Vec<GpuAdapter> {
    let Ok(entries) = fs::read_dir("/sys/class/drm") else {
        return Vec::new();
    };
    let mut nodes: Vec<String> = entries
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.starts_with("renderD"))
        .collect();
    nodes.sort();
    nodes
        .into_iter()
        .filter_map(|node| {
            let uevent = fs::read_to_string(format!("/sys/class/drm/{node}/device/uevent")).ok()?;
            parse_drm_uevent(&node, &uevent)
        })
        .collect()
}

#[must_use]
pub fn format_gpu_summary(gpus: &[GpuAdapter]) -> String {
    if gpus.is_empty() {
        return "Guest software EGL (no host DRM render node)".into();
    }
    let list: Vec<String> = gpus
        .iter()
        .map(|g| format!("{} ({})", g.driver, g.node))
        .collect();
    format!("Host: {} | Guest: software EGL", list.join(", "))
}

#[must_use]
pub fn gpu_summary() -> &'static str {
    static CACHED: OnceLock<String> = OnceLock::new();
    CACHED.get_or_init(|| format_gpu_summary(&detect_gpus()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_drm_adapters_and_presets() {
        let intel = parse_drm_uevent("renderD128", "DRIVER=i915\nPCI_ID=8086:9A49\n").unwrap();
        assert!(intel.mesa_render_capable);
        assert_eq!(intel.driver, "i915");
        let nvidia = parse_drm_uevent("renderD129", "DRIVER=nvidia\nPCI_ID=10DE:1C94\n").unwrap();
        assert!(!nvidia.mesa_render_capable);

        assert_eq!(
            DisplayPreset::parse("eco").unwrap().params(),
            (640, 360, 160, 15)
        );
        assert_eq!(
            DisplayPreset::parse("hd").unwrap().params(),
            (1280, 720, 240, 30)
        );
        assert_eq!(
            DisplayPreset::parse("smooth").unwrap().params(),
            (1280, 720, 240, 60)
        );
        assert!(DisplayPreset::parse("4k").is_err());
        assert_eq!(
            DisplayPreset::Eco.next().next().next().next(),
            DisplayPreset::Eco
        );
    }
}
