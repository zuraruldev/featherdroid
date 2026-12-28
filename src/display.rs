use crate::{
    keymap::to_linux_key,
    library_view::paint_library,
    linux::{
        channel::{NavKey, TouchAction},
        session::SessionState,
    },
    player::{Action, AndroidLaunchOptions, Button, FOOT, Layout, Player, SIDE, TOP, ViewMode},
    resources,
    text::Text,
};
use anyhow::{Context, Result, anyhow};
use featherdroid::Profile;
use sdl2::{
    event::{Event, WindowEvent},
    keyboard::{Keycode, Mod},
    mouse::{Cursor, MouseButton, SystemCursor},
    pixels::{Color, PixelFormatEnum},
    rect::Rect,
    render::WindowCanvas,
    video::FullscreenType,
};
use std::time::{Duration, Instant};

const INK: Color = Color::RGB(16, 19, 26);
const PANEL: Color = Color::RGB(29, 33, 43);
const BTN_BG: Color = Color::RGB(45, 51, 65);
const BTN_HOVER: Color = Color::RGB(69, 78, 96);
const DIVIDER: Color = Color::RGB(56, 63, 79);
const FG: Color = Color::RGB(242, 245, 250);
const SUB: Color = Color::RGB(183, 194, 211);
const DISABLED_FG: Color = Color::RGB(157, 164, 181);
const WARN: Color = Color::RGB(255, 169, 144);
const MINT: Color = Color::RGB(106, 232, 197);
const MINT_HOVER: Color = Color::RGB(163, 251, 225);

fn sdl(e: String) -> anyhow::Error {
    anyhow!(e)
}
fn fill(c: &mut WindowCanvas, r: Rect, color: Color) -> Result<()> {
    c.set_draw_color(color);
    c.fill_rect(r).map_err(sdl)
}

fn button_text(b: Button, c: &WindowCanvas, p: &Player) -> (&'static str, &'static str) {
    match b {
        Button::Power => {
            if p.running() {
                ("Stop", if p.is_android() { "Alt+S" } else { "Space" })
            } else {
                ("Start", "Space")
            }
        }
        Button::View => match p.view {
            ViewMode::Screen => ("Library", "Alt+L"),
            ViewMode::Library => ("Screen", "Alt+L"),
        },
        Button::Restart => ("Restart", "F5"),
        Button::Profile => (
            if p.profile == Profile::Lite {
                "Use General"
            } else {
                "Use Lite"
            },
            "P",
        ),
        Button::Graphics => (p.preset.label(), "G"),
        Button::Cpu => (
            match p.cpu {
                resources::CpuProfile::Eco => "CPU Eco",
                resources::CpuProfile::Balanced => "CPU Bal",
                resources::CpuProfile::Performance => "CPU Perf",
            },
            "U",
        ),
        Button::Fullscreen => (
            if c.window().fullscreen_state() == FullscreenType::Off {
                "Fullscreen"
            } else {
                "Window"
            },
            "F11",
        ),
        Button::Home => ("Home", "Alt+H"),
        Button::Back => ("Back", "Alt+B"),
        Button::Recents => ("Recents", "Alt+R"),
        Button::Shot => ("Shot", "Alt+C"),
    }
}

fn controls(c: &mut WindowCanvas, t: &mut Text, p: &Player, l: &Layout) -> Result<()> {
    let right = l.w as i32 - SIDE as i32;
    fill(
        c,
        Rect::new(right, TOP as i32, SIDE, l.h.saturating_sub(TOP + FOOT)),
        PANEL,
    )?;
    if p.is_android() {
        fill(
            c,
            Rect::new(right + 12, TOP as i32 + 347, SIDE - 24, 1),
            DIVIDER,
        )?;
    }
    let android = p.is_android();
    for &b in p.buttons() {
        let active = p.enabled(b);
        let r = l.button_for(b, android);
        let (name, key) = button_text(b, c, p);
        let primary = b == Button::Power;
        let over = p.hover == Some(b);
        let bg = match (primary, over, active) {
            (true, true, _) => MINT_HOVER,
            (true, false, _) => MINT,
            (_, _, false) => PANEL,
            (_, true, _) => BTN_HOVER,
            _ => BTN_BG,
        };
        fill(c, r, bg)?;
        if p.focus == Some(b) {
            c.set_draw_color(FG);
            c.draw_rect(Rect::new(
                r.x() - 3,
                r.y() - 3,
                r.width() + 6,
                r.height() + 6,
            ))
            .map_err(sdl)?;
        }
        let fg = if primary {
            INK
        } else if active {
            FG
        } else {
            DISABLED_FG
        };
        t.label(c, name, (r.x() + 9, r.y() + 12), 14, 96, fg)?;
        let key_w = if key.len() >= 5 { 49 } else { 32 };
        t.label(
            c,
            key,
            (r.right() - key_w, r.y() + 14),
            12,
            48,
            if primary { INK } else { SUB },
        )?;
    }
    Ok(())
}

fn viewport(c: &mut WindowCanvas, t: &mut Text, p: &Player, l: &Layout) -> Result<()> {
    if p.is_android() && p.view == ViewMode::Library {
        return paint_library(c, t, p, l);
    }
    let v = l.viewport;
    if let Some(frame) = &p.android_frame {
        let screen = t.screen(frame.width, frame.height, PixelFormatEnum::ABGR8888)?;
        screen.update(None, &frame.pixels, frame.width as usize * 4)?;
        c.copy(
            screen,
            None,
            Rect::new(v.x as i32, v.y as i32, v.width, v.height),
        )
        .map_err(sdl)?;
        return Ok(());
    }
    if let Some(vm) = &p.machine {
        let (w, h) = p.profile.geometry();
        let screen = t.screen(w, h, PixelFormatEnum::RGB888)?;
        screen.update(None, vm.pixels(), w as usize * 4)?;
        c.copy(
            screen,
            None,
            Rect::new(v.x as i32, v.y as i32, v.width, v.height),
        )
        .map_err(sdl)?;
        return Ok(());
    }

    t.clear_screen();
    let x = 36;
    let y = l.h as i32 / 2 - 58;
    let width = l.w.saturating_sub(SIDE + 56).max(1);
    if let Some(session) = &p.android {
        let detail = match session.state() {
            SessionState::Booting(msg) | SessionState::Running { status: msg, .. } => msg,
            SessionState::Error(msg) => msg,
            SessionState::Stopped => "Stopping Android 12...".into(),
        };
        t.label(c, "Starting Android 12", (x, y), 29, width, FG)?;
        t.label(
            c,
            &format!("{detail} ({}s)", session.elapsed_secs()),
            (x, y + 48),
            15,
            width,
            MINT,
        )?;
        t.label(
            c,
            &format!(
                "{:?}: {} MiB guest, {}x{}, {} fps cap, CPU {}",
                p.profile,
                session.spec.mib,
                session.spec.width,
                session.spec.height,
                session.spec.fps,
                p.cpu.label(),
            ),
            (x, y + 84),
            13,
            width,
            SUB,
        )?;
        return Ok(());
    }

    let (title, body) = if let Some(error) = &p.error {
        (
            if p.is_android() {
                "Android stopped"
            } else {
                "Guest stopped"
            },
            error.as_str(),
        )
    } else if p.is_android() {
        (
            "Android 12 player",
            "Press Space or click Start to boot Android 12 on KVM.",
        )
    } else {
        (
            "KVM display test",
            "Press Space to boot the diagnostic guest.",
        )
    };
    t.label(c, title, (x, y), 29, width, FG)?;
    let color = if p.error.is_some() { WARN } else { SUB };
    for (i, line) in t.lines(body, 15, width).iter().take(5).enumerate() {
        t.label(c, line, (x, y + 48 + i as i32 * 21), 15, width, color)?;
    }
    if p.error.is_none() && p.profile == Profile::Lite && !p.is_android() {
        t.label(
            c,
            "Lite targets: Magic Chess: Go Go and Seven Knights Idle Adventure",
            (x, y + 88),
            13,
            width,
            SUB,
        )?;
    }
    Ok(())
}

pub(crate) fn paint(c: &mut WindowCanvas, t: &mut Text, p: &mut Player) -> Result<()> {
    let l = Layout::new(c.window().size());
    c.set_draw_color(INK);
    c.clear();
    if l.w < SIDE + 16 || l.h < TOP + FOOT + 9 {
        return Ok(());
    }
    fill(c, Rect::new(0, 0, l.w, TOP), PANEL)?;
    t.label(c, "FeatherDroid", (18, 13), 21, 160, FG)?;
    let kind = if p.is_android() {
        if p.data_dir.is_some() {
            "Android 12 / Persist"
        } else {
            "Android 12"
        }
    } else {
        "Diagnostic"
    };
    let state = if let Some(s) = &p.android {
        match s.state() {
            SessionState::Running { .. } => "Running",
            SessionState::Booting(_) => "Booting",
            SessionState::Error(_) => "Error",
            SessionState::Stopped => "Off",
        }
    } else if p.machine.is_some() {
        "Running"
    } else {
        "Off"
    };
    t.label(
        c,
        &format!("{:?}   /   {kind}   /   {state}", p.profile),
        (182, 17),
        15,
        360,
        MINT,
    )?;
    let (w, h) = p.geometry();
    let cap_text = if p.is_android() {
        format!("{w} x {h}   {} fps   {}", p.fps_cap(), p.cpu.label())
    } else {
        format!("{w} x {h}   {} Hz cap", p.fps_cap())
    };
    t.label(c, &cap_text, (l.w as i32 - 224, 18), 14, 214, SUB)?;
    viewport(c, t, p, &l)?;
    controls(c, t, p, &l)?;

    let y = l.h.saturating_sub(FOOT) as i32 + 12;
    let hint_w = l.w.saturating_sub(480).max(120);
    if let Some(notice) = &p.notice {
        t.label(c, notice, (16, y), 13, hint_w, MINT)?;
    } else {
        let hint = if p.is_android() && p.view == ViewMode::Library {
            "Click an app to launch, Alt+L Screen, P/G/U tune"
        } else if p.android_ready() {
            "Click or drag to touch, Alt+L Library, Alt+H/B/R nav"
        } else if p.android.is_some() {
            "Booting Android 12 inside KVM..."
        } else if p.machine.is_some() {
            "Click or use arrow keys to move"
        } else {
            "Press P to change profiles"
        };
        t.label(c, hint, (16, y), 13, hint_w, SUB)?;
    }
    let mem = p.mem_summary().to_owned();
    t.label(c, &mem, (l.w as i32 - 456, y), 13, 316, FG)?;
    t.label(
        c,
        if c.window().fullscreen_state() == FullscreenType::Off {
            "Esc   Exit"
        } else {
            "Esc   Window"
        },
        (l.w as i32 - 130, y),
        13,
        114,
        SUB,
    )?;
    Ok(())
}

fn dispatch(action: Action, c: &mut WindowCanvas, p: &mut Player) -> Result<bool> {
    match action {
        Action::Quit if c.window().fullscreen_state() == FullscreenType::Off => return Ok(false),
        Action::Quit | Action::Press(Button::Fullscreen) => {
            let mode = if c.window().fullscreen_state() == FullscreenType::Off {
                FullscreenType::Desktop
            } else {
                FullscreenType::Off
            };
            c.window_mut().set_fullscreen(mode).map_err(sdl)?;
        }
        Action::Press(b) => p.press(b),
        Action::LaunchIndex(idx) => p.launch_row(idx),
        Action::StopIndex(idx) => p.stop_row(idx),
        Action::RefreshApps => p.refresh_apps(),
        Action::Touch(act, x, y) => {
            p.touch_active = act != TouchAction::Up;
            if let Some(s) = &p.android {
                s.send_touch(act, x, y);
            }
        }
        Action::AndroidKey(code, pressed) => {
            if pressed {
                if !p.pressed_keys.contains(&code) {
                    p.pressed_keys.push(code);
                }
            } else {
                p.pressed_keys.retain(|&k| k != code);
            }
            if let Some(s) = &p.android {
                s.send_key(code, pressed);
            }
        }
        Action::AndroidNav(nav) => {
            if let Some(s) = &p.android {
                s.send_nav(nav);
            }
        }
        Action::Send(event) => {
            if let Some(vm) = p.machine.as_mut()
                && let Err(e) = vm.send(event)
            {
                p.error = Some(format!("{e:#}"));
                p.machine = None;
                p.normalize_controls();
            }
        }
    }
    Ok(true)
}

fn android_alt_shortcut(key: Keycode, p: &Player) -> Option<Action> {
    match key {
        Keycode::H if p.android_ready() => Some(Action::AndroidNav(NavKey::Home)),
        Keycode::B if p.android_ready() => Some(Action::AndroidNav(NavKey::Back)),
        Keycode::R if p.android_ready() => Some(Action::AndroidNav(NavKey::Recents)),
        Keycode::L => Some(Action::Press(Button::View)),
        Keycode::C if p.enabled(Button::Shot) => Some(Action::Press(Button::Shot)),
        Keycode::S if p.android.is_some() => Some(Action::Press(Button::Power)),
        _ => None,
    }
}

fn command(event: Event, l: &Layout, p: &mut Player) -> Option<Action> {
    match event {
        Event::KeyUp {
            keycode: Some(key), ..
        } if p.is_android() => to_linux_key(key)
            .filter(|code| p.pressed_keys.contains(code))
            .map(|code| Action::AndroidKey(code, false)),
        Event::KeyDown {
            keycode: Some(key),
            keymod,
            repeat: false,
            ..
        } if p.is_android()
            && keymod.intersects(Mod::LALTMOD | Mod::RALTMOD)
            && !keymod.intersects(Mod::LCTRLMOD | Mod::RCTRLMOD | Mod::LGUIMOD | Mod::RGUIMOD) =>
        {
            android_alt_shortcut(key, p)
        }
        Event::KeyDown { keymod, .. } | Event::KeyUp { keymod, .. }
            if keymod.intersects(
                Mod::LCTRLMOD
                    | Mod::RCTRLMOD
                    | Mod::LALTMOD
                    | Mod::RALTMOD
                    | Mod::LGUIMOD
                    | Mod::RGUIMOD,
            ) =>
        {
            None
        }
        Event::KeyDown {
            keycode: Some(Keycode::Tab),
            keymod,
            repeat: false,
            ..
        } => {
            p.release_inputs();
            p.cycle(keymod.intersects(Mod::LSHIFTMOD | Mod::RSHIFTMOD));
            None
        }
        Event::KeyDown {
            keycode: Some(key),
            repeat,
            ..
        } => {
            if p.is_android()
                && p.view == ViewMode::Library
                && p.focus.is_none()
                && !p.apps.is_empty()
            {
                let max_rows = l.library_max_rows();
                if key == Keycode::Down {
                    p.select_library(1, max_rows);
                    return None;
                }
                if key == Keycode::Up {
                    p.select_library(-1, max_rows);
                    return None;
                }
            }
            if p.android_ready() && p.view == ViewMode::Screen && p.focus.is_none() {
                match key {
                    Keycode::Escape => return Some(Action::Quit),
                    Keycode::F5 => return Some(Action::Press(Button::Restart)),
                    Keycode::F11 => return Some(Action::Press(Button::Fullscreen)),
                    _ => return to_linux_key(key).map(|c| Action::AndroidKey(c, true)),
                }
            }
            p.key(key)
                .filter(|a| !repeat || matches!(a, Action::Send(_)))
        }
        Event::MouseWheel { y, .. } if p.is_android() && p.view == ViewMode::Library => {
            p.scroll_library(-y, l.library_max_rows());
            None
        }
        Event::MouseButtonDown {
            mouse_btn: MouseButton::Left,
            x,
            y,
            ..
        } => {
            p.focus = None;
            l.click(x, y, p)
        }
        Event::MouseButtonUp {
            mouse_btn: MouseButton::Left,
            x,
            y,
            ..
        } if p.touch_active => {
            let (w, h) = p.geometry();
            let (ax, ay) = l.map_android(x, y, w, h, true).unwrap_or((0, 0));
            Some(Action::Touch(TouchAction::Up, ax, ay))
        }
        Event::MouseMotion { x, y, .. } => {
            if p.touch_active {
                let (w, h) = p.geometry();
                return l
                    .map_android(x, y, w, h, true)
                    .map(|(ax, ay)| Action::Touch(TouchAction::Move, ax, ay));
            }
            p.hover = l.hit(x, y, p);
            p.hover_row = l.hit_library_row(x, y, p);
            p.hover_refresh = p.is_android()
                && p.view == ViewMode::Library
                && p.android_ready()
                && !p.loading_apps
                && l.library_refresh_rect().contains_point((x, y));
            None
        }
        Event::Window {
            win_event: WindowEvent::FocusLost,
            ..
        } => {
            p.hover = None;
            p.hover_row = None;
            p.hover_refresh = false;
            p.release_inputs();
            None
        }
        Event::Window {
            win_event: WindowEvent::Leave,
            ..
        } => {
            p.hover = None;
            p.hover_row = None;
            p.hover_refresh = false;
            None
        }
        _ => None,
    }
}

fn run_player(mut player: Player, title: &str) -> Result<()> {
    let s = sdl2::init().map_err(sdl)?;
    let video = s
        .video()
        .map_err(sdl)
        .context("Cannot open a display. Check your Wayland or X11 session, or use --check")?;
    let init_h = if player.is_android() { 680 } else { 640 };
    let mut win = video
        .window(title, 1126, init_h)
        .position_centered()
        .resizable()
        .build()?;
    let min_h = if player.is_android() { 656 } else { 440 };
    win.set_minimum_size(760, min_h)?;
    let mut c = win.into_canvas().software().build()?;
    let mut pump = s.event_pump().map_err(sdl)?;
    let creator = c.texture_creator();
    let mut text = Text::load(&creator)?;
    let cursors = [
        Cursor::from_system(SystemCursor::Arrow).ok(),
        Cursor::from_system(SystemCursor::Hand).ok(),
    ];
    let mut dirty = true;
    let mut next = Instant::now();
    loop {
        if player.poll_android() {
            dirty = true;
        }
        let now = Instant::now();
        if dirty && now >= next {
            paint(&mut c, &mut text, &mut player)?;
            c.present();
            next = Instant::now() + Duration::from_secs_f64(1. / f64::from(player.fps_cap()));
            dirty = false;
        }
        let wait = if dirty {
            next.saturating_duration_since(Instant::now()).as_millis() as u32 + 1
        } else if player.android.is_some() {
            33
        } else {
            2000
        };
        let event = if !dirty && !player.running() {
            Some(pump.wait_event())
        } else {
            pump.wait_event_timeout(wait)
        };
        let Some(event) = event else {
            dirty = true;
            continue;
        };
        if matches!(
            event,
            Event::Quit { .. }
                | Event::Window {
                    win_event: WindowEvent::Close,
                    ..
                }
        ) {
            break;
        }
        let hover_any =
            player.hover.is_some() || player.hover_row.is_some() || player.hover_refresh;
        let hover = (player.hover, player.hover_row, player.hover_refresh);
        let focus = (player.focus, player.selected_app, player.scroll_offset);
        let redraw = matches!(
            event,
            Event::Window {
                win_event: WindowEvent::Exposed
                    | WindowEvent::SizeChanged(_, _)
                    | WindowEvent::Restored,
                ..
            }
        );
        let action = command(event, &Layout::new(c.window().size()), &mut player);
        if let Some(a) = action
            && !dispatch(a, &mut c, &mut player)?
        {
            break;
        }
        let now_hover_any =
            player.hover.is_some() || player.hover_row.is_some() || player.hover_refresh;
        if hover_any != now_hover_any
            && let Some(cursor) = &cursors[now_hover_any as usize]
        {
            cursor.set();
        }
        dirty |= action.is_some()
            || redraw
            || focus != (player.focus, player.selected_app, player.scroll_offset)
            || hover != (player.hover, player.hover_row, player.hover_refresh);
    }
    player.stop_vm();
    Ok(())
}

pub fn run(profile: Profile) -> Result<()> {
    run_player(Player::new(profile), "FeatherDroid | KVM diagnostic")
}

pub fn run_android(opts: AndroidLaunchOptions) -> Result<()> {
    let title = match opts.profile {
        Profile::Lite => "FeatherDroid Lite | Android 12",
        Profile::General => "FeatherDroid General | Android 12",
    };
    run_player(Player::new_android_with(opts), title)
}

#[cfg(test)]
#[path = "window_test.rs"]
mod window_test;
