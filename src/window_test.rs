use super::*;
use sdl2::pixels::PixelFormatEnum;
fn click(x: i32, y: i32) -> Event {
    Event::MouseButtonDown {
        timestamp: 0,
        window_id: 1,
        which: 0,
        mouse_btn: MouseButton::Left,
        clicks: 1,
        x,
        y,
    }
}
fn key(code: Keycode) -> Event {
    Event::KeyDown {
        timestamp: 0,
        window_id: 1,
        keycode: Some(code),
        scancode: None,
        keymod: Mod::NOMOD,
        repeat: false,
    }
}
fn capture(c: &WindowCanvas, name: &str) -> Result<()> {
    if let Some(dir) = std::env::var_os("FEATHERDROID_CAPTURE_DIR") {
        let (w, h) = c.output_size().map_err(sdl)?;
        let path = std::path::PathBuf::from(dir).join(format!("{name}.ppm"));
        let mut file = std::fs::File::create_new(path)?;
        use std::io::Write;
        write!(file, "P6\n{w} {h}\n255\n")?;
        file.write_all(&c.read_pixels(None, PixelFormatEnum::RGB24).map_err(sdl)?)?;
    }
    Ok(())
}
fn activate(c: &mut WindowCanvas, p: &mut Player, event: Event) -> Result<()> {
    let action = command(event, &Layout::new(c.window().size()), p).expect("action");
    assert!(dispatch(action, c, p)?);
    Ok(())
}
#[test]
#[ignore = "requires KVM and SDL video (can use SDL_VIDEODRIVER=dummy)"]
fn desktop_round_trip() -> Result<()> {
    let s = sdl2::init().map_err(sdl)?;
    let video = s.video().map_err(sdl)?;
    let win = video
        .window("FeatherDroid integration test", 1126, 640)
        .hidden()
        .build()?;
    let mut c = win.into_canvas().software().build()?;
    let creator = c.texture_creator();
    let mut t = Text::load(&creator)?;
    let mut p = Player::new(Profile::General);
    let l = Layout::new(c.window().size());
    assert_eq!(l.click(1110, 130, &p), None);
    activate(&mut c, &mut p, click(1020, 195))?;
    assert_eq!(p.profile, Profile::Lite);
    paint(&mut c, &mut t, &p)?;
    capture(&c, "off")?;
    for profile in [Profile::Lite, Profile::General] {
        assert_eq!(p.profile, profile);
        activate(&mut c, &mut p, click(1020, 90))?;
        assert!(p.machine.is_some(), "{:?}", p.error);
        assert_eq!(l.click(1020, 195, &p), None);
        paint(&mut c, &mut t, &p)?;
        capture(&c, &format!("{profile:?}"))?;
        let sample = Rect::new(480, 326, 1, 1);
        assert_eq!(
            c.read_pixels(sample, PixelFormatEnum::RGB24).map_err(sdl)?,
            [255, 245, 187]
        );
        activate(&mut c, &mut p, key(Keycode::Right))?;
        paint(&mut c, &mut t, &p)?;
        assert_ne!(
            c.read_pixels(sample, PixelFormatEnum::RGB24).map_err(sdl)?,
            [255, 245, 187]
        );
        activate(&mut c, &mut p, click(90, 146))?;
        paint(&mut c, &mut t, &p)?;
        assert_eq!(
            c.read_pixels(Rect::new(90, 146, 1, 1), PixelFormatEnum::RGB24)
                .map_err(sdl)?,
            [255, 245, 187]
        );
        activate(&mut c, &mut p, click(1020, 145))?;
        paint(&mut c, &mut t, &p)?;
        assert_eq!(
            c.read_pixels(sample, PixelFormatEnum::RGB24).map_err(sdl)?,
            [255, 245, 187]
        );
        activate(&mut c, &mut p, click(1020, 90))?;
        assert!(p.machine.is_none());
        activate(&mut c, &mut p, key(Keycode::P))?;
    }
    activate(&mut c, &mut p, click(1020, 250))?;
    assert_ne!(c.window().fullscreen_state(), FullscreenType::Off);
    activate(&mut c, &mut p, key(Keycode::Escape))?;
    assert_eq!(c.window().fullscreen_state(), FullscreenType::Off);
    let events = s.event().map_err(sdl)?;
    for e in [
        key(Keycode::Tab),
        key(Keycode::Return),
        key(Keycode::Down),
        click(200, 256),
        key(Keycode::F5),
        key(Keycode::Space),
        key(Keycode::Escape),
    ] {
        events.push_event(e).map_err(sdl)?;
    }
    run(Profile::Lite)?;
    error_after_restart_focus_resets_controls()
}

fn error_after_restart_focus_resets_controls() -> Result<()> {
    let s = sdl2::init().map_err(sdl)?;
    let win = s
        .video()
        .map_err(sdl)?
        .window("test", 300, 32)
        .hidden()
        .build()?;
    let mut c = win.into_canvas().software().build()?;
    let mut p = Player::new(Profile::Lite);
    p.press(Button::Power);
    assert!(p.machine.is_some());
    p.focus = Some(Button::Restart);
    p.hover = Some(Button::Restart);
    dispatch(
        Action::Send(featherdroid::Input::Click(500, 0)),
        &mut c,
        &mut p,
    )?;
    assert!(p.machine.is_none() && p.error.is_some());
    assert_eq!(p.focus, Some(Button::Power));
    assert_eq!(p.hover, None);
    let creator = c.texture_creator();
    paint(&mut c, &mut Text::load(&creator)?, &p)
}
#[test]
fn system_shortcuts_never_trigger_power_or_profile_changes() {
    let mut p = Player::new(Profile::General);
    let l = Layout::new((800, 500));
    for code in [Keycode::Space, Keycode::Return, Keycode::P, Keycode::Tab] {
        let mut event = key(code);
        if let Event::KeyDown { ref mut keymod, .. } = event {
            *keymod = Mod::LALTMOD;
        }
        assert!(command(event, &l, &mut p).is_none());
        assert_eq!(p.focus, None);
    }
    p.hover = Some(Button::Profile);
    p.press(Button::Profile);
    assert_eq!(p.hover, Some(Button::Profile));
}
