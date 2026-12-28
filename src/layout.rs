use crate::{
    linux::channel::TouchAction,
    player::{Action, Button, Player, ViewMode},
};
use featherdroid::Viewport;
use sdl2::rect::Rect;

pub const SIDE: u32 = 206;
pub const TOP: u32 = 56;
pub const FOOT: u32 = 44;

pub struct Layout {
    pub w: u32,
    pub h: u32,
    pub viewport: Viewport,
}

impl Layout {
    pub fn new((w, h): (u32, u32)) -> Self {
        let v = Viewport::fit(w.saturating_sub(SIDE), h.saturating_sub(TOP + FOOT));
        Self {
            w,
            h,
            viewport: Viewport { y: v.y + TOP, ..v },
        }
    }

    pub fn stage_width(&self) -> u32 {
        self.w.saturating_sub(SIDE)
    }

    pub fn button_for(&self, b: Button, android: bool) -> Rect {
        let x = self.w as i32 - SIDE as i32 + 12;
        let width = SIDE - 24;
        if !android {
            let index = match b {
                Button::Power => 0,
                Button::Restart => 1,
                Button::Profile => 2,
                Button::Fullscreen => 3,
                _ => 0,
            };
            return Rect::new(x, TOP as i32 + 16 + index * 56, width, 44);
        }
        let (index, extra_gap) = match b {
            Button::Power => (0, 0),
            Button::View => (1, 0),
            Button::Restart => (2, 0),
            Button::Profile => (3, 0),
            Button::Graphics => (4, 0),
            Button::Cpu => (5, 0),
            Button::Fullscreen => (6, 0),
            Button::Home => (7, 12),
            Button::Back => (8, 12),
            Button::Recents => (9, 12),
            Button::Shot => (10, 12),
        };
        Rect::new(x, TOP as i32 + 8 + index * 48 + extra_gap, width, 44)
    }

    pub fn library_refresh_rect(&self) -> Rect {
        let sw = self.stage_width() as i32;
        Rect::new((sw - 136).max(28), TOP as i32 + 28, 108, 44)
    }

    pub fn library_install_rect(&self, running: bool) -> Rect {
        let right = if running {
            self.library_refresh_rect().x() - 10
        } else {
            self.stage_width() as i32 - 28
        };
        Rect::new(right - 152, TOP as i32 + 28, 152, 44)
    }

    pub fn library_max_rows(&self) -> usize {
        let avail = self.h.saturating_sub(TOP + FOOT + 196) as usize;
        (avail / 78).max(1)
    }

    pub fn library_row(&self, visible_idx: usize) -> Rect {
        let width = self.stage_width().saturating_sub(56).max(120);
        Rect::new(28, TOP as i32 + 122 + visible_idx as i32 * 78, width, 70)
    }

    pub fn library_stop_rect(&self, visible_idx: usize) -> Rect {
        let row = self.library_row(visible_idx);
        Rect::new(row.right() - 88, row.y() + 13, 78, 44)
    }

    pub fn hit(&self, x: i32, y: i32, p: &Player) -> Option<Button> {
        let android = p.is_android();
        p.buttons()
            .iter()
            .copied()
            .find(|&b| p.enabled(b) && self.button_for(b, android).contains_point((x, y)))
    }

    pub fn hit_library_row(&self, x: i32, y: i32, p: &Player) -> Option<usize> {
        if !p.rows_enabled() {
            return None;
        }
        let max_rows = self.library_max_rows();
        let remaining = p.apps.len().saturating_sub(p.scroll_offset);
        let visible = max_rows.min(remaining);
        (0..visible)
            .find(|&slot| self.library_row(slot).contains_point((x, y)))
            .map(|slot| p.scroll_offset + slot)
    }

    pub fn map_android(&self, x: i32, y: i32, w: u32, h: u32, clamp: bool) -> Option<(u32, u32)> {
        let v = self.viewport;
        if v.width == 0 || v.height == 0 {
            return None;
        }
        let vx = v.x as i32;
        let vy = v.y as i32;
        let vw = v.width as i32;
        let vh = v.height as i32;
        if !clamp && (x < vx || y < vy || x >= vx + vw || y >= vy + vh) {
            return None;
        }
        let dx = x.saturating_sub(vx).clamp(0, vw - 1) as u64;
        let dy = y.saturating_sub(vy).clamp(0, vh - 1) as u64;
        Some((
            (dx * u64::from(w) / u64::from(v.width)) as u32,
            (dy * u64::from(h) / u64::from(v.height)) as u32,
        ))
    }

    pub fn click(&self, x: i32, y: i32, p: &Player) -> Option<Action> {
        if let Some(b) = self.hit(x, y, p) {
            return Some(Action::Press(b));
        }
        if p.is_android() && p.view == ViewMode::Library {
            if p.can_install()
                && self
                    .library_install_rect(p.running())
                    .contains_point((x, y))
            {
                return Some(Action::ChooseApk);
            }
            if p.android_boot_complete()
                && !p.app_busy()
                && self.library_refresh_rect().contains_point((x, y))
            {
                return Some(Action::RefreshApps);
            }
            if let Some(idx) = self.hit_library_row(x, y, p) {
                let entry = &p.apps[idx];
                let slot = idx - p.scroll_offset;
                if p.android_ready()
                    && p.active_app.as_deref() == Some(entry.package.as_str())
                    && self.library_stop_rect(slot).contains_point((x, y))
                {
                    return Some(Action::StopIndex(idx));
                }
                return Some(Action::LaunchIndex(idx));
            }
            return None;
        }
        if p.android_ready()
            && let Some(session) = &p.android
        {
            let (ax, ay) =
                self.map_android(x, y, session.spec.width, session.spec.height, false)?;
            return Some(Action::Touch(TouchAction::Down, ax, ay));
        }
        p.machine.as_ref()?;
        self.viewport
            .map(x.try_into().ok()?, y.try_into().ok()?, p.profile)
            .map(Action::Send)
    }
}
