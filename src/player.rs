use featherdroid::{Input, Machine, Profile, Viewport};
use sdl2::{keyboard::Keycode, rect::Rect};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Power,
    Restart,
    Profile,
    Fullscreen,
}
pub const BUTTONS: [Button; 4] = [
    Button::Power,
    Button::Restart,
    Button::Profile,
    Button::Fullscreen,
];
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Press(Button),
    Send(Input),
    Quit,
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
        Rect::new(
            self.w as i32 - SIDE as i32 + 12,
            TOP as i32 + 16 + b as i32 * 56,
            SIDE - 24,
            44,
        )
    }
    pub fn hit(&self, x: i32, y: i32, p: &Player) -> Option<Button> {
        BUTTONS
            .into_iter()
            .find(|&b| p.enabled(b) && self.button(b).contains_point((x, y)))
    }
    pub fn click(&self, x: i32, y: i32, p: &Player) -> Option<Action> {
        if let Some(b) = self.hit(x, y, p) {
            return Some(Action::Press(b));
        }
        p.machine.as_ref()?;
        self.viewport
            .map(x.try_into().ok()?, y.try_into().ok()?, p.profile)
            .map(Action::Send)
    }
}

pub struct Player {
    pub profile: Profile,
    pub machine: Option<Machine>,
    pub focus: Option<Button>,
    pub hover: Option<Button>,
    pub error: Option<String>,
}
impl Player {
    pub fn new(profile: Profile) -> Self {
        Self {
            profile,
            machine: None,
            focus: None,
            hover: None,
            error: None,
        }
    }
    pub fn enabled(&self, b: Button) -> bool {
        match b {
            Button::Restart => self.machine.is_some(),
            Button::Profile => self.machine.is_none(),
            _ => true,
        }
    }
    pub fn press(&mut self, b: Button) {
        if !self.enabled(b) {
            return;
        }
        self.error = None;
        match b {
            Button::Profile => {
                self.profile = match self.profile {
                    Profile::General => Profile::Lite,
                    Profile::Lite => Profile::General,
                }
            }
            Button::Power if self.machine.is_some() => self.machine = None,
            Button::Power | Button::Restart => {
                self.machine = None;
                match Machine::boot(self.profile) {
                    Ok(vm) => self.machine = Some(vm),
                    Err(e) => self.error = Some(format!("{e:#}")),
                }
            }
            Button::Fullscreen => unreachable!("handled by the window"),
        }
        self.normalize_controls();
    }
    pub fn normalize_controls(&mut self) {
        self.hover = self.hover.filter(|&b| self.enabled(b));
        if self.focus.is_some_and(|f| !self.enabled(f)) {
            self.focus = Some(Button::Power);
        }
    }
    pub fn cycle(&mut self, reverse: bool) {
        let start = self
            .focus
            .map(|b| b as usize)
            .unwrap_or(if reverse { 0 } else { 3 });
        self.focus = (1..=4)
            .map(|i| BUTTONS[(start + if reverse { 4 - i } else { i }) % 4])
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
