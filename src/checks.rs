use super::*;
use player::{Action, Button, Player};
use sdl2::keyboard::Keycode;

#[test]
fn launch_contract() {
    assert_eq!(options(&[]).unwrap(), (Profile::General, Mode::Window));
    assert_eq!(
        options(&["--lite", "--check"]).unwrap(),
        (Profile::Lite, Mode::Diagnostic)
    );
    assert_eq!(
        options(&["--check", "--general"]).unwrap(),
        (Profile::General, Mode::Diagnostic)
    );
    assert_eq!(
        options(&["--lite", "--android", "k", "r"]).unwrap(),
        (Profile::Lite, Mode::AndroidWindow("k", "r"))
    );
    assert_eq!(
        options(&["--android-frame-check", "k", "r", "--screenshot", "s.ppm"]).unwrap(),
        (
            Profile::General,
            Mode::AndroidFrameCheck("k", "r", Some("s.ppm"))
        )
    );
    assert!(options(&["--screenshot", "s.ppm"]).is_err());
    assert!(options(&["--android", "k"]).is_err());
    assert!(options(&["--general", "--lite"]).is_err());
    assert!(options(&["--unknown"]).is_err());
}
#[test]
fn controls_work_when_stopped() {
    let mut p = Player::new(Profile::General);
    assert_eq!(p.key(Keycode::Space), Some(Action::Press(Button::Power)));
    assert_eq!(p.key(Keycode::F11), Some(Action::Press(Button::Fullscreen)));
    assert_eq!(p.key(Keycode::F5), None);
    assert_eq!(p.key(Keycode::Left), None);
    assert_eq!(p.key(Keycode::Q), None);
    assert_eq!(p.key(Keycode::Escape), Some(Action::Quit));
    p.press(Button::Profile);
    assert_eq!(p.profile, Profile::Lite);
    p.cycle(false);
    assert_eq!(p.key(Keycode::Return), Some(Action::Press(Button::Power)));
    p.cycle(true);
    assert_eq!(
        p.key(Keycode::Return),
        Some(Action::Press(Button::Fullscreen))
    );

    let mut android = Player::new_android(Profile::Lite, "k".into(), "r".into());
    assert!(android.is_android());
    assert_eq!(android.geometry(), (640, 360));
    assert_eq!(android.fps_cap(), 15);
    assert!(!android.enabled(Button::Home));
    assert!(!android.enabled(Button::Back));
    assert!(!android.enabled(Button::Recents));
    android.press(Button::Profile);
    assert_eq!(android.profile, Profile::General);
    assert_eq!(android.geometry(), (960, 540));
    let layout = player::Layout::new((1126, 640));
    assert_eq!(layout.map_android(0, 0, 960, 540, false), None);
    assert_eq!(layout.map_android(0, 0, 960, 540, true), Some((0, 0)));
    assert!(layout.map_android(480, 326, 960, 540, false).is_some());
}
