use super::*;
use sdl2::pixels::PixelFormatEnum;
use std::path::PathBuf;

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
        let path = PathBuf::from(dir).join(format!("{name}.ppm"));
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
    paint(&mut c, &mut t, &mut p)?;
    capture(&c, "off")?;
    for profile in [Profile::Lite, Profile::General] {
        assert_eq!(p.profile, profile);
        activate(&mut c, &mut p, click(1020, 90))?;
        assert!(p.machine.is_some(), "{:?}", p.error);
        assert_eq!(l.click(1020, 195, &p), None);
        paint(&mut c, &mut t, &mut p)?;
        capture(&c, &format!("{profile:?}"))?;
        let sample = Rect::new(480, 326, 1, 1);
        assert_eq!(
            c.read_pixels(sample, PixelFormatEnum::RGB24).map_err(sdl)?,
            [255, 245, 187]
        );
        activate(&mut c, &mut p, key(Keycode::Right))?;
        paint(&mut c, &mut t, &mut p)?;
        assert_ne!(
            c.read_pixels(sample, PixelFormatEnum::RGB24).map_err(sdl)?,
            [255, 245, 187]
        );
        activate(&mut c, &mut p, click(90, 146))?;
        paint(&mut c, &mut t, &mut p)?;
        assert_eq!(
            c.read_pixels(Rect::new(90, 146, 1, 1), PixelFormatEnum::RGB24)
                .map_err(sdl)?,
            [255, 245, 187]
        );
        activate(&mut c, &mut p, click(1020, 145))?;
        paint(&mut c, &mut t, &mut p)?;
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
    paint(&mut c, &mut Text::load(&creator)?, &mut p)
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

#[test]
#[ignore = "requires KVM, SDL video, trusted Arch kernel, and local ReDroid 12 image"]
fn android_desktop_round_trip() -> Result<()> {
    let kernel = PathBuf::from(std::env::var_os("FEATHERDROID_TEST_KERNEL").unwrap());
    let image = PathBuf::from(std::env::var_os("FEATHERDROID_ANDROID_IMAGE").unwrap());
    let s = sdl2::init().map_err(sdl)?;
    let win = s
        .video()
        .map_err(sdl)?
        .window("FeatherDroid Lite | Android 12", 1126, 680)
        .hidden()
        .build()?;
    let mut c = win.into_canvas().software().build()?;
    let creator = c.texture_creator();
    let mut t = Text::load(&creator)?;
    let mut p = Player::new_android(Profile::Lite, kernel, image);
    paint(&mut c, &mut t, &mut p)?;
    capture(&c, "v1-lite-library")?;

    // Toggle to General while stopped and capture its library state, then return to Lite.
    activate(&mut c, &mut p, key(Keycode::P))?;
    assert_eq!(p.profile, Profile::General);
    paint(&mut c, &mut t, &mut p)?;
    capture(&c, "v1-general-library")?;
    activate(&mut c, &mut p, key(Keycode::P))?;
    assert_eq!(p.profile, Profile::Lite);

    // Start Android via Power button click (automatically switches to live Screen view).
    activate(&mut c, &mut p, click(1020, 90))?;
    assert!(p.android.is_some(), "{:?}", p.error);
    assert_eq!(p.view, ViewMode::Screen);
    paint(&mut c, &mut t, &mut p)?;
    capture(&c, "v1-android-booting")?;

    let deadline = Instant::now() + Duration::from_secs(180);
    while Instant::now() < deadline {
        p.poll_android();
        assert!(p.error.is_none(), "{:?}", p.error);
        if p.android_boot_complete()
            && p.apps_loaded
            && let Some(frame) = &p.android_frame
            && crate::linux::session::frame_is_non_blank(frame)
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(p.android_ready() && p.android_frame.is_some() && p.apps_loaded);
    std::thread::sleep(Duration::from_millis(3000));
    p.poll_android();
    paint(&mut c, &mut t, &mut p)?;
    capture(&c, "v1-android-home")?;

    // Verify Shot button writes a real PPM screenshot to disk.
    let l = Layout::new(c.window().size());
    let shot_btn = l.button_for(Button::Shot, true);
    activate(&mut c, &mut p, click(shot_btn.x() + 20, shot_btn.y() + 20))?;
    let saved = p
        .notice
        .as_deref()
        .and_then(|n| n.strip_prefix("Saved "))
        .expect("Shot button should save PPM");
    assert!(std::fs::read(saved)?.starts_with(b"P6\n640 360\n255\n"));
    let _ = std::fs::remove_file(saved);

    // Toggle Library view while running, wait for live refresh to settle, then return to Screen.
    let view_btn = l.button_for(Button::View, true);
    activate(&mut c, &mut p, click(view_btn.x() + 20, view_btn.y() + 20))?;
    assert_eq!(p.view, ViewMode::Library);
    let refresh_deadline = Instant::now() + Duration::from_secs(5);
    while p.loading_apps && Instant::now() < refresh_deadline {
        p.poll_android();
        std::thread::sleep(Duration::from_millis(50));
    }
    paint(&mut c, &mut t, &mut p)?;
    capture(&c, "v1-lite-library-live")?;
    activate(&mut c, &mut p, click(view_btn.x() + 20, view_btn.y() + 20))?;
    assert_eq!(p.view, ViewMode::Screen);

    // Tap the Gallery icon (34% x, 71% y) inside the Android viewport and verify app opens.
    let before = p.android_frame.as_ref().unwrap().clone();
    let vx = (l.viewport.x + l.viewport.width * 34 / 100) as i32;
    let vy = (l.viewport.y + l.viewport.height * 71 / 100) as i32;
    activate(&mut c, &mut p, click(vx, vy))?;
    std::thread::sleep(Duration::from_millis(80));
    let up = Event::MouseButtonUp {
        timestamp: 0,
        window_id: 1,
        which: 0,
        mouse_btn: MouseButton::Left,
        clicks: 1,
        x: vx,
        y: vy,
    };
    activate(&mut c, &mut p, up)?;

    let change_deadline = Instant::now() + Duration::from_secs(5);
    let mut changed = false;
    while Instant::now() < change_deadline {
        p.poll_android();
        if p.android_frame
            .as_ref()
            .is_some_and(|f| crate::linux::session::frames_differ_significantly(&before, f))
        {
            changed = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(changed, "Android desktop display did not open app on tap");
    let settle_deadline = Instant::now() + Duration::from_millis(2500);
    while Instant::now() < settle_deadline {
        p.poll_android();
        std::thread::sleep(Duration::from_millis(100));
    }
    paint(&mut c, &mut t, &mut p)?;
    capture(&c, "v1-android-gallery")?;

    // Click Home button on the right control rail, verify screen transitions back, then stop cleanly.
    let gallery_frame = p.android_frame.as_ref().unwrap().clone();
    let home = l.button_for(Button::Home, true);
    activate(&mut c, &mut p, click(home.x() + 20, home.y() + 20))?;
    let home_deadline = Instant::now() + Duration::from_secs(4);
    let mut returned = false;
    while Instant::now() < home_deadline {
        p.poll_android();
        if p.android_frame
            .as_ref()
            .is_some_and(|f| crate::linux::session::frames_differ_significantly(&gallery_frame, f))
        {
            returned = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(returned, "Home button did not return from Gallery");
    activate(&mut c, &mut p, click(1020, 90))?;
    assert!(p.android.is_none());
    Ok(())
}
