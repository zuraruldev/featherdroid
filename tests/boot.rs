use featherdroid::{Input, Machine, Profile, Viewport};

#[test]
fn profiles_and_letterbox() {
    assert_eq!(Profile::Lite.geometry(), (480, 270));
    assert_eq!(Profile::General.geometry(), (640, 360));
    assert_eq!(Profile::Lite.mib(), 16);
    assert_eq!(Profile::General.mib(), 64);
    assert_eq!(Profile::Lite.hz(), 30);
    assert_eq!(Profile::General.hz(), 60);
    let area = Viewport::fit(800, 600);
    assert_eq!(area.map(0, 74, Profile::General), None);
    assert_eq!(area.map(0, 75, Profile::Lite), Some(Input::Click(0, 0)));
    assert_eq!(
        area.map(799, 524, Profile::General),
        Some(Input::Click(639, 359))
    );
    assert_eq!(area.map(800, 524, Profile::Lite), None);
    assert_eq!(area.map(799, 525, Profile::Lite), None);
    assert_eq!(Viewport::fit(1000, 450).map(99, 0, Profile::Lite), None);
    assert_eq!(Viewport::fit(0, 0).map(0, 0, Profile::Lite), None);
}

#[test]
#[ignore = "requires Linux KVM access"]
fn guest_draws_and_consumes_input_in_both_modes() -> anyhow::Result<()> {
    for p in [Profile::General, Profile::Lite] {
        let (w, h) = p.geometry();
        let mut vm = Machine::boot(p)?;
        let initial = vm.pixels().to_vec();
        assert_eq!(initial.len(), (w * h * 4) as usize);
        assert_eq!(vm.pixel(w / 2, h / 2), Some(0xfff5bb));
        assert_ne!(vm.pixel(0, 0), Some(0));
        assert_eq!(vm.pixel(w, h), None);
        for (first, second) in [(Input::Right, Input::Left), (Input::Up, Input::Down)] {
            vm.send(first)?;
            assert_ne!(vm.pixels(), initial);
            vm.send(second)?;
            assert_eq!(vm.pixels(), initial);
        }
        vm.send(Input::Click(81, 68))?;
        assert_eq!(vm.pixel(81, 68), Some(0xfff5bb));
        assert_ne!(vm.pixel(w / 2, h / 2), Some(0xfff5bb));
        assert!(vm.send(Input::Click(w, h)).is_err());
        for (x, y, a, b) in [
            (0, 0, Input::Left, Input::Up),
            (w - 1, h - 1, Input::Right, Input::Down),
        ] {
            vm.send(Input::Click(x, y))?;
            assert_eq!(
                vm.pixel(x.clamp(9, w - 10), y.clamp(9, h - 10)),
                Some(0xfff5bb)
            );
            let edge = vm.pixels().to_vec();
            vm.send(a)?;
            vm.send(b)?;
            assert_eq!(edge, vm.pixels());
        }
        drop(vm);
        assert_eq!(Machine::boot(p)?.pixels(), initial);
    }
    Ok(())
}
