use crate::player::{Action, BUTTONS, Button, FOOT, Layout, Player, SIDE, TOP, rss};
use crate::text::Text;
use anyhow::{Context, Result, anyhow};
use featherdroid::Profile;
use sdl2::{
    event::{Event, WindowEvent},
    keyboard::{Keycode, Mod},
    mouse::{Cursor, MouseButton, SystemCursor},
    pixels::Color,
    rect::Rect,
    render::WindowCanvas,
    video::FullscreenType,
};
use std::time::{Duration, Instant};

const INK: Color = Color::RGB(16, 19, 26);
const PANEL: Color = Color::RGB(29, 33, 43);
const FG: Color = Color::RGB(242, 245, 250);
const SUB: Color = Color::RGB(183, 194, 211);
const MINT: Color = Color::RGB(106, 232, 197);
fn sdl(e: String) -> anyhow::Error {
    anyhow!(e)
}
fn fill(c: &mut WindowCanvas, r: Rect, color: Color) -> Result<()> {
    c.set_draw_color(color);
    c.fill_rect(r).map_err(sdl)
}

fn controls(c: &mut WindowCanvas, t: &mut Text, p: &Player, l: &Layout) -> Result<()> {
    let right = l.w as i32 - SIDE as i32;
    fill(
        c,
        Rect::new(right, TOP as i32, SIDE, l.h.saturating_sub(TOP)),
        PANEL,
    )?;
    for b in BUTTONS {
        let active = p.enabled(b);
        let r = l.button(b);
        let (name, key) = match b {
            Button::Power => (if p.machine.is_some() { "Stop" } else { "Start" }, "Space"),
            Button::Restart => ("Restart", "F5"),
            Button::Profile => (
                if p.profile == Profile::Lite {
                    "Use General"
                } else {
                    "Use Lite"
                },
                "P",
            ),
            Button::Fullscreen => (
                if c.window().fullscreen_state() == FullscreenType::Off {
                    "Fullscreen"
                } else {
                    "Window"
                },
                "F11",
            ),
        };
        let primary = b == Button::Power;
        let over = p.hover == Some(b);
        let bg = match (primary, over, active) {
            (true, true, _) => Color::RGB(163, 251, 225),
            (true, false, _) => MINT,
            (_, _, false) => PANEL,
            (_, true, _) => Color::RGB(69, 78, 96),
            _ => Color::RGB(45, 51, 65),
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
            Color::RGB(157, 164, 181)
        };
        t.label(c, name, (r.x() + 9, r.y() + 12), 14, 98, fg)?;
        t.label(
            c,
            key,
            (r.right() - if primary { 49 } else { 34 }, r.y() + 14),
            12,
            46,
            if primary { INK } else { SUB },
        )?;
    }
    Ok(())
}
fn viewport(c: &mut WindowCanvas, t: &mut Text, p: &Player, l: &Layout) -> Result<()> {
    let v = l.viewport;
    if let Some(vm) = &p.machine {
        let (w, h) = p.profile.geometry();
        let screen = t.screen(w, h)?;
        screen.update(None, vm.pixels(), w as usize * 4)?;
        c.copy(
            screen,
            None,
            Rect::new(v.x as i32, v.y as i32, v.width, v.height),
        )
        .map_err(sdl)?;
    } else {
        t.clear_screen();
        let x = 36;
        let y = l.h as i32 / 2 - 58;
        let width = l.w.saturating_sub(SIDE + 56).max(1);
        let (title, body) = if let Some(error) = &p.error {
            ("Guest stopped", error.as_str())
        } else {
            (
                "KVM display test",
                "Press Space to boot the diagnostic guest.",
            )
        };
        t.label(c, title, (x, y), 29, width, FG)?;
        let color = if p.error.is_some() {
            Color::RGB(255, 169, 144)
        } else {
            SUB
        };
        for (i, line) in t.lines(body, 15, width).iter().take(5).enumerate() {
            t.label(c, line, (x, y + 48 + i as i32 * 21), 15, width, color)?;
        }
        if p.profile == Profile::Lite && p.error.is_none() {
            t.label(
                c,
                "Planned: Magic Chess: Go Go and Seven Knights Idle Adventure",
                (x, y + 88),
                13,
                width,
                SUB,
            )?;
        }
    }
    Ok(())
}
pub(crate) fn paint(c: &mut WindowCanvas, t: &mut Text, p: &Player) -> Result<()> {
    let l = Layout::new(c.window().size());
    c.set_draw_color(INK);
    c.clear();
    if l.w < SIDE + 16 || l.h < TOP + FOOT + 9 {
        return Ok(());
    }
    fill(c, Rect::new(0, 0, l.w, TOP), PANEL)?;
    t.label(c, "FeatherDroid", (18, 13), 21, 160, FG)?;
    let state = if p.machine.is_some() {
        "Running"
    } else {
        "Off"
    };
    t.label(
        c,
        &format!("{:?}    /    Diagnostic    /    {state}", p.profile),
        (186, 17),
        15,
        300,
        MINT,
    )?;
    let (w, h) = p.profile.geometry();
    t.label(
        c,
        &format!("{w} × {h}    {} Hz cap", p.profile.hz()),
        (l.w as i32 - 176, 18),
        14,
        172,
        SUB,
    )?;
    viewport(c, t, p, &l)?;
    controls(c, t, p, &l)?;
    let y = l.h.saturating_sub(FOOT) as i32 + 12;
    let hint = if p.machine.is_some() {
        "Click or use arrow keys to move"
    } else {
        "Press P to change profiles"
    };
    t.label(c, hint, (16, y), 13, 240, SUB)?;
    let mem = format!(
        "Guest {} MiB  /  RSS {}",
        if p.machine.is_some() {
            p.profile.mib()
        } else {
            0
        },
        rss()
    );
    t.label(c, &mem, (l.w as i32 - 440, y), 13, 270, FG)?;
    t.label(
        c,
        if c.window().fullscreen_state() == FullscreenType::Off {
            "Esc   Exit"
        } else {
            "Esc   Window"
        },
        (l.w as i32 - 138, y),
        13,
        110,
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

fn command(event: Event, l: &Layout, p: &mut Player) -> Option<Action> {
    match event {
        Event::KeyDown { keymod, .. }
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
            p.cycle(keymod.intersects(Mod::LSHIFTMOD | Mod::RSHIFTMOD));
            None
        }
        Event::KeyDown {
            keycode: Some(key),
            repeat,
            ..
        } => p
            .key(key)
            .filter(|a| !repeat || matches!(a, Action::Send(_))),
        Event::MouseButtonDown {
            mouse_btn: MouseButton::Left,
            x,
            y,
            ..
        } => {
            p.focus = None;
            l.click(x, y, p)
        }
        Event::MouseMotion { x, y, .. } => {
            p.hover = l.hit(x, y, p);
            None
        }
        Event::Window {
            win_event: WindowEvent::Leave,
            ..
        } => {
            p.hover = None;
            None
        }
        _ => None,
    }
}

pub fn run(profile: Profile) -> Result<()> {
    let s = sdl2::init().map_err(sdl)?;
    let video = s
        .video()
        .map_err(sdl)
        .context("Cannot open a display. Check your Wayland or X11 session, or use --check")?;
    let mut win = video
        .window("FeatherDroid | KVM diagnostic", 1126, 640)
        .position_centered()
        .resizable()
        .build()?;
    win.set_minimum_size(760, 440)?;
    let mut c = win.into_canvas().software().build()?;
    let mut pump = s.event_pump().map_err(sdl)?;
    let creator = c.texture_creator();
    let mut text = Text::load(&creator)?;
    let mut player = Player::new(profile);
    let cursors = [
        Cursor::from_system(SystemCursor::Arrow).ok(),
        Cursor::from_system(SystemCursor::Hand).ok(),
    ];
    let mut dirty = true;
    let mut next = Instant::now();
    loop {
        let now = Instant::now();
        if dirty && now >= next {
            paint(&mut c, &mut text, &player)?;
            c.present();
            next = Instant::now() + Duration::from_secs_f64(1. / f64::from(player.profile.hz()));
            dirty = false;
        }
        let wait = if dirty {
            next.saturating_duration_since(Instant::now()).as_millis() as u32 + 1
        } else {
            2000
        };
        let event = if !dirty && player.machine.is_none() {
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
        let hover = player.hover;
        let focus = player.focus;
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
        if hover != player.hover
            && let Some(cursor) = &cursors[player.hover.is_some() as usize]
        {
            cursor.set();
        }
        dirty |= action.is_some() || redraw || focus != player.focus || hover != player.hover;
    }
    Ok(())
}

#[cfg(test)]
#[path = "window_test.rs"]
mod window_test;
