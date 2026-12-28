use super::*;
use graphics::DisplayPreset;
use player::{Action, Button, Player, ViewMode};
use resources::CpuProfile;
use sdl2::keyboard::Keycode;

#[test]
fn launch_contract() {
    let p = options(&[]).unwrap();
    assert_eq!((p.profile, p.mode), (Profile::General, Mode::Window));
    assert_eq!(options(&["--system-info"]).unwrap().mode, Mode::SystemInfo);

    let p = options(&["--lite", "--check"]).unwrap();
    assert_eq!((p.profile, p.mode), (Profile::Lite, Mode::Diagnostic));

    let p = options(&["--check", "--general"]).unwrap();
    assert_eq!((p.profile, p.mode), (Profile::General, Mode::Diagnostic));

    let p = options(&[
        "--lite",
        "--android",
        "k",
        "r",
        "--persist",
        "--graphics",
        "hd",
        "--cpu-profile",
        "perf",
        "--apk",
        "game.apk",
        "--launch",
        "com.mobilechess.gp",
    ])
    .unwrap();
    assert_eq!(p.profile, Profile::Lite);
    assert_eq!(p.mode, Mode::AndroidWindow("k", "r"));
    assert!(p.persist);
    assert_eq!(p.graphics, Some(DisplayPreset::Hd));
    assert_eq!(p.cpu, Some(CpuProfile::Performance));
    assert_eq!(p.apk, Some("game.apk"));
    assert_eq!(p.launch, Some("com.mobilechess.gp"));

    let p = options(&["--android-frame-check", "k", "r", "--screenshot", "s.ppm"]).unwrap();
    assert_eq!(
        (p.profile, p.mode),
        (
            Profile::General,
            Mode::AndroidFrameCheck("k", "r", Some("s.ppm"))
        )
    );

    let p = options(&[
        "--general",
        "--android-app-check",
        "k",
        "r",
        "--data-dir",
        "/tmp/fd",
        "--launch",
        "com.android.settings",
    ])
    .unwrap();
    assert_eq!(p.mode, Mode::AndroidAppCheck("k", "r"));
    assert_eq!(p.data_dir, Some("/tmp/fd"));
    assert_eq!(p.launch, Some("com.android.settings"));

    assert!(options(&["--screenshot", "s.ppm"]).is_err());
    assert!(options(&["--android", "k"]).is_err());
    assert!(options(&["--general", "--lite"]).is_err());
    assert!(options(&["--persist", "--data-dir", "d", "--android", "k", "r"]).is_err());
    assert!(options(&["--persist", "--check"]).is_err());
    assert!(options(&["--apk", "a.apk", "--android-frame-check", "k", "r"]).is_err());
    assert!(
        options(&[
            "--lite",
            "--android",
            "k",
            "r",
            "--launch",
            "com.android.settings"
        ])
        .is_err()
    );
    assert!(options(&["--android", "k", "r", "--launch", "bad;pkg"]).is_err());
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
    assert_eq!(android.view, ViewMode::Library);
    assert_eq!(android.apps.len(), 2);
    assert_eq!(android.geometry(), (960, 540));
    assert_eq!(android.preset, DisplayPreset::Balanced);
    assert_eq!(android.fps_cap(), 30);
    assert_eq!(android.cpu, CpuProfile::Eco);
    assert!(!android.enabled(Button::Home));
    assert!(!android.enabled(Button::Back));
    assert!(!android.enabled(Button::Recents));
    assert!(!android.enabled(Button::Shot));
    assert!(android.enabled(Button::View));
    assert!(android.enabled(Button::Graphics));
    assert!(android.enabled(Button::Cpu));

    android.press(Button::Graphics);
    assert_eq!(android.preset, DisplayPreset::Hd);
    assert_eq!(android.geometry(), (1280, 720));
    android.press(Button::Cpu);
    assert_eq!(android.cpu, CpuProfile::Balanced);
    android.press(Button::View);
    assert_eq!(android.view, ViewMode::Screen);
    android.press(Button::View);
    assert_eq!(android.view, ViewMode::Library);

    android.press(Button::Profile);
    assert_eq!(android.profile, Profile::General);
    assert_eq!(android.fps_cap(), 30);
    assert_eq!(android.geometry(), (1280, 720));
    assert!(android.apps.is_empty());

    // Switching from General to Lite clears a startup_launch package disallowed in Lite.
    android.startup_launch = Some("com.android.settings".into());
    android.press(Button::Profile);
    assert_eq!(android.profile, Profile::Lite);
    assert_eq!(android.startup_launch, None);

    // Library scrolling and keyboard selection work smoothly for >6 apps.
    android.apps = (0..10)
        .map(|i| games::AppEntry {
            label: format!("App {i}"),
            package: format!("com.example.app{i}"),
            installed: true,
            third_party: true,
        })
        .collect();
    android.select_library(7, 6);
    assert_eq!(android.selected_app, 7);
    assert_eq!(android.scroll_offset, 2);
    android.scroll_library(2, 6);
    assert_eq!(android.scroll_offset, 4);
    android.select_library(-7, 6);
    assert_eq!(android.selected_app, 0);
    assert_eq!(android.scroll_offset, 0);

    let layout = player::Layout::new((1126, 680));
    assert_eq!(layout.map_android(0, 0, 960, 540, false), None);
    assert_eq!(layout.map_android(0, 0, 960, 540, true), Some((0, 0)));
    assert!(layout.map_android(480, 326, 960, 540, false).is_some());
    // Ensure all 11 Android buttons sit above footer with 44px height at min_h=656.
    let min_layout = player::Layout::new((760, 656));
    let footer_top = (656 - player::FOOT) as i32;
    for &b in &player::ANDROID_BUTTONS {
        let r = min_layout.button_for(b, true);
        assert_eq!(r.height(), 44);
        assert!(r.y() >= player::TOP as i32);
        assert!(r.bottom() < footer_top, "button {b:?} overlapped footer");
    }
}
