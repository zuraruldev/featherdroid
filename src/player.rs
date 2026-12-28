use crate::linux::{
    channel::{Frame, NavKey, TouchAction},
    session::{AndroidSession, SessionState, spec},
};
use featherdroid::{Input, Machine, Profile, Viewport};
use sdl2::{keyboard::Keycode, rect::Rect};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Power,
    Restart,
    Profile,
    Fullscreen,
    Home,
    Back,
    Recents,
}
pub const DIAG_BUTTONS: [Button; 4] = [
    Button::Power,
    Button::Restart,
    Button::Profile,
    Button::Fullscreen,
];
pub const ANDROID_BUTTONS: [Button; 7] = [
    Button::Power,
    Button::Restart,
    Button::Profile,
    Button::Fullscreen,
    Button::Home,
    Button::Back,
    Button::Recents,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Press(Button),
    Send(Input),
    Touch(TouchAction, u32, u32),
    AndroidKey(u32, bool),
    AndroidNav(NavKey),
    Quit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Diagnostic,
    Android { kernel: PathBuf, root: PathBuf },
}

pub const SIDE: u32 = 166;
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
    pub fn button(&self, b: Button) -> Rect {
        let (index, extra_gap) = match b {
            Button::Power => (0, 0),
            Button::Restart => (1, 0),
            Button::Profile => (2, 0),
            Button::Fullscreen => (3, 0),
            Button::Home => (4, 18),
            Button::Back => (5, 18),
            Button::Recents => (6, 18),
        };
        Rect::new(
            self.w as i32 - SIDE as i32 + 12,
            TOP as i32 + 16 + index * 56 + extra_gap,
            SIDE - 24,
            44,
        )
    }
    pub fn hit(&self, x: i32, y: i32, p: &Player) -> Option<Button> {
        p.buttons()
            .iter()
            .copied()
            .find(|&b| p.enabled(b) && self.button(b).contains_point((x, y)))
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

pub struct Player {
    pub target: Target,
    pub profile: Profile,
    pub machine: Option<Machine>,
    pub android: Option<AndroidSession>,
    pub android_frame: Option<Frame>,
    pub android_frame_seq: u64,
    pub last_boot_draw: Option<(String, u64)>,
    pub touch_active: bool,
    pub pressed_keys: Vec<u32>,
    pub focus: Option<Button>,
    pub hover: Option<Button>,
    pub error: Option<String>,
}
impl Player {
    pub fn new(profile: Profile) -> Self {
        Self {
            target: Target::Diagnostic,
            profile,
            machine: None,
            android: None,
            android_frame: None,
            android_frame_seq: 0,
            last_boot_draw: None,
            touch_active: false,
            pressed_keys: Vec::new(),
            focus: None,
            hover: None,
            error: None,
        }
    }
    pub fn new_android(profile: Profile, kernel: PathBuf, root: PathBuf) -> Self {
        Self {
            target: Target::Android { kernel, root },
            ..Self::new(profile)
        }
    }
    pub fn is_android(&self) -> bool {
        matches!(self.target, Target::Android { .. })
    }
    pub fn running(&self) -> bool {
        self.machine.is_some() || self.android.is_some()
    }
    pub fn android_ready(&self) -> bool {
        self.android
            .as_ref()
            .is_some_and(|s| matches!(s.state(), SessionState::Running { .. }))
    }
    pub fn buttons(&self) -> &'static [Button] {
        if self.is_android() {
            &ANDROID_BUTTONS
        } else {
            &DIAG_BUTTONS
        }
    }
    pub fn geometry(&self) -> (u32, u32) {
        if self.is_android() {
            let cfg = spec(self.profile);
            (cfg.width, cfg.height)
        } else {
            self.profile.geometry()
        }
    }
    pub fn fps_cap(&self) -> u32 {
        if self.is_android() {
            spec(self.profile).fps
        } else {
            self.profile.hz()
        }
    }
    pub fn guest_mib(&self) -> usize {
        if !self.running() {
            return 0;
        }
        if self.is_android() {
            spec(self.profile).mib
        } else {
            self.profile.mib()
        }
    }
    pub fn enabled(&self, b: Button) -> bool {
        match b {
            Button::Restart => self.running(),
            Button::Profile => !self.running(),
            Button::Home | Button::Back | Button::Recents => self.android_ready(),
            _ => true,
        }
    }
    pub fn poll_android(&mut self) -> bool {
        let Some(session) = &self.android else {
            return false;
        };
        match session.state() {
            SessionState::Error(err) => {
                self.android = None;
                self.android_frame = None;
                self.android_frame_seq = 0;
                self.last_boot_draw = None;
                self.touch_active = false;
                self.pressed_keys.clear();
                self.error = Some(err);
                self.normalize_controls();
                true
            }
            SessionState::Stopped => {
                self.android = None;
                self.android_frame = None;
                self.android_frame_seq = 0;
                self.last_boot_draw = None;
                self.touch_active = false;
                self.pressed_keys.clear();
                self.normalize_controls();
                true
            }
            SessionState::Booting(msg) => {
                let key = (msg, session.elapsed_secs());
                if self.last_boot_draw.as_ref() != Some(&key) {
                    self.last_boot_draw = Some(key);
                    return true;
                }
                false
            }
            SessionState::Running { .. } => {
                let was_booting = self.last_boot_draw.take().is_some();
                if let Some((seq, frame)) = session.latest_frame_since(self.android_frame_seq) {
                    self.android_frame = Some(frame);
                    self.android_frame_seq = seq;
                    return true;
                }
                was_booting
            }
        }
    }
    pub fn press(&mut self, b: Button) {
        if !self.enabled(b) {
            return;
        }
        match b {
            Button::Home => {
                if let Some(s) = &self.android {
                    s.send_nav(NavKey::Home);
                }
                return;
            }
            Button::Back => {
                if let Some(s) = &self.android {
                    s.send_nav(NavKey::Back);
                }
                return;
            }
            Button::Recents => {
                if let Some(s) = &self.android {
                    s.send_nav(NavKey::Recents);
                }
                return;
            }
            _ => {}
        }
        self.error = None;
        match b {
            Button::Profile => {
                self.profile = match self.profile {
                    Profile::General => Profile::Lite,
                    Profile::Lite => Profile::General,
                }
            }
            Button::Power if self.running() => self.stop_vm(),
            Button::Power | Button::Restart => {
                self.stop_vm();
                match &self.target {
                    Target::Diagnostic => match Machine::boot(self.profile) {
                        Ok(vm) => self.machine = Some(vm),
                        Err(e) => self.error = Some(format!("{e:#}")),
                    },
                    Target::Android { kernel, root } => {
                        match AndroidSession::start(kernel, root, self.profile) {
                            Ok(session) => self.android = Some(session),
                            Err(e) => self.error = Some(format!("{e:#}")),
                        }
                    }
                }
            }
            Button::Fullscreen | Button::Home | Button::Back | Button::Recents => {
                unreachable!("handled above or by the window")
            }
        }
        self.normalize_controls();
    }
    pub fn release_inputs(&mut self) {
        if let Some(session) = &self.android {
            if self.touch_active {
                session.send_touch(TouchAction::Up, 0, 0);
            }
            for code in self.pressed_keys.drain(..) {
                session.send_key(code, false);
            }
        } else {
            self.pressed_keys.clear();
        }
        self.touch_active = false;
    }
    pub fn stop_vm(&mut self) {
        self.machine = None;
        if let Some(mut session) = self.android.take() {
            session.stop();
        }
        self.android_frame = None;
        self.android_frame_seq = 0;
        self.last_boot_draw = None;
        self.touch_active = false;
        self.pressed_keys.clear();
    }
    pub fn normalize_controls(&mut self) {
        self.hover = self.hover.filter(|&b| self.enabled(b));
        if self.focus.is_some_and(|f| !self.enabled(f)) {
            self.focus = Some(Button::Power);
        }
    }
    pub fn cycle(&mut self, reverse: bool) {
        let list = self.buttons();
        let len = list.len();
        let start = self
            .focus
            .and_then(|f| list.iter().position(|&b| b == f))
            .unwrap_or(if reverse { 0 } else { len - 1 });
        self.focus = (1..=len)
            .map(|i| list[(start + if reverse { len - i } else { i }) % len])
            .find(|&b| self.enabled(b));
    }
    pub fn key(&self, k: Keycode) -> Option<Action> {
        let button = match k {
            Keycode::Escape => return Some(Action::Quit),
            Keycode::Space => Button::Power,
            Keycode::F5 => Button::Restart,
            Keycode::F11 => Button::Fullscreen,
            Keycode::P => Button::Profile,
            Keycode::Return => self.focus.unwrap_or(Button::Power),
            _ => return self.arrow(k),
        };
        self.enabled(button).then_some(Action::Press(button))
    }
    fn arrow(&self, k: Keycode) -> Option<Action> {
        self.machine.as_ref()?;
        Some(Action::Send(match k {
            Keycode::Left => Input::Left,
            Keycode::Right => Input::Right,
            Keycode::Up => Input::Up,
            Keycode::Down => Input::Down,
            _ => return None,
        }))
    }
}

pub fn rss() -> String {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            let value = s.lines().find_map(|l| l.strip_prefix("VmRSS:"))?;
            value.split_whitespace().next()?.parse::<u64>().ok()
        })
        .map_or_else(
            || "unavailable".into(),
            |kib| format!("{:.1} MiB", kib as f64 / 1024.0),
        )
}
