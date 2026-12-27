use anyhow::{Context, Result, ensure};
use std::ops::Range;
mod machine;
pub use machine::Machine;
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Profile {
    General,
    Lite,
}
impl Profile {
    pub fn geometry(self) -> (u32, u32) {
        match self {
            Self::General => (640, 360),
            Self::Lite => (480, 270),
        }
    }
    pub fn mib(self) -> usize {
        match self {
            Self::General => 64,
            Self::Lite => 16,
        }
    }
    pub fn hz(self) -> u32 {
        match self {
            Self::General => 60,
            Self::Lite => 30,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Input {
    Left,
    Right,
    Up,
    Down,
    Click(u32, u32),
}

#[derive(Debug, Clone, Copy)]
pub struct Viewport {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}
impl Viewport {
    pub fn fit(w: u32, h: u32) -> Self {
        let scale = (w / 16).min(h / 9);
        let (width, height) = (scale * 16, scale * 9);
        Self {
            x: (w - width) / 2,
            y: (h - height) / 2,
            width,
            height,
        }
    }
    pub fn map(self, x: u32, y: u32, profile: Profile) -> Option<Input> {
        let (dx, dy) = (x.checked_sub(self.x)?, y.checked_sub(self.y)?);
        let (w, h) = profile.geometry();
        (dx < self.width && dy < self.height).then(|| {
            Input::Click(
                (u64::from(dx) * u64::from(w) / u64::from(self.width)) as u32,
                (u64::from(dy) * u64::from(h) / u64::from(self.height)) as u32,
            )
        })
    }
}

const FRAME: usize = 0x100000;
fn frame_range(w: u32, h: u32, ram: usize) -> Result<Range<usize>> {
    ensure!(w > 0 && h > 0, "empty guest screen");
    let end = (w as usize)
        .checked_mul(h as usize)
        .and_then(|n| n.checked_mul(4))
        .and_then(|n| FRAME.checked_add(n))
        .context("guest framebuffer overflow")?;
    ensure!(end <= ram, "framebuffer exceeds guest RAM");
    Ok(FRAME..end)
}
