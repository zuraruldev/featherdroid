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
}
