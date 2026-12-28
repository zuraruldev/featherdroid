use super::{
    channel::{Frame, NavKey, TouchAction},
    session::{AndroidSession, SessionConfig, SessionState},
    storage,
};
use anyhow::{Context, Result, bail, ensure};
use featherdroid::Profile;
use std::{
    fs::OpenOptions,
    io::Write,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    thread,
    time::{Duration, Instant},
};

static SHOT_SEQ: AtomicU64 = AtomicU64::new(1);

pub fn cache_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|h| h.join(".cache"))
        })?;
    let dir = base.join("featherdroid");
    storage::ensure_private_dir(&dir).ok()?;
    Some(dir)
}

pub fn write_ppm(path: &Path, frame: &Frame) -> Result<()> {
    let expected = (frame.width as usize)
        .checked_mul(frame.height as usize)
        .and_then(|n| n.checked_mul(4))
        .context("screenshot dimensions overflow")?;
    ensure!(
        frame.pixels.len() == expected,
        "screenshot buffer length mismatch"
    );
    let rgb_len = (frame.width as usize)
        .checked_mul(frame.height as usize)
        .and_then(|n| n.checked_mul(3))
        .context("screenshot RGB size overflow")?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .context("cannot create screenshot; choose an unused path")?;
    let res = (|| -> Result<()> {
        write!(file, "P6\n{} {}\n255\n", frame.width, frame.height)?;
        let mut rgb = Vec::with_capacity(rgb_len);
        for px in frame.pixels.as_chunks::<4>().0 {
            rgb.extend_from_slice(&px[..3]);
        }
        file.write_all(&rgb)?;
        Ok(())
    })();
    if res.is_err() {
        let _ = std::fs::remove_file(path);
    }
    res
}

pub fn save_cache_screenshot(frame: &Frame) -> Result<PathBuf> {
    let base = cache_dir().context("cannot resolve private cache directory for screenshots")?;
    let shots = base.join("shots");
    storage::ensure_private_dir(&shots).context("screenshots directory is unsafe")?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let seq = SHOT_SEQ.fetch_add(1, Ordering::Relaxed);
    let path = shots.join(format!("shot-{stamp}-{seq}.ppm"));
    write_ppm(&path, frame)?;
    Ok(path)
}

#[must_use]
pub fn frame_is_non_blank(frame: &Frame) -> bool {
    let mut first = None;
    let mut bright = 0usize;
    let mut distinct = false;
    for px in frame.pixels.as_chunks::<4>().0 {
        let rgb = [px[0], px[1], px[2]];
        if rgb[0] >= 80 || rgb[1] >= 80 || rgb[2] >= 80 {
            bright += 1;
        }
        match first {
            None => first = Some(rgb),
            Some(prev) if prev != rgb => distinct = true,
            _ => {}
        }
        if bright > 64 && distinct {
            return true;
        }
    }
    false
}

#[must_use]
pub fn frames_differ_significantly(a: &Frame, b: &Frame) -> bool {
    if a.width != b.width || a.height != b.height || a.pixels.len() != b.pixels.len() {
        return true;
    }
    let total = (a.width as usize) * (a.height as usize);
    let changed = a
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .zip(b.pixels.as_chunks::<4>().0.iter())
        .filter(|(p, q)| p[0] != q[0] || p[1] != q[1] || p[2] != q[2])
        .count();
    changed * 50 > total
}

fn wait_for_ready(session: &AndroidSession, start: Instant, deadline: Duration) -> Result<Frame> {
    let mut boot_ready = false;
    while start.elapsed() < deadline {
        match session.state() {
            SessionState::Error(err) => bail!("Android stream session failed: {err}"),
            SessionState::Stopped => bail!("Android stream session stopped early"),
            SessionState::Running { status, frames } => {
                if status == "Android 12 ready" {
                    boot_ready = true;
                }
                if frames > 0
                    && boot_ready
                    && let Some(frame) = session.latest_frame()
                    && frame_is_non_blank(&frame)
                {
                    return Ok(frame);
                }
            }
            SessionState::Booting(_) => {}
        }
        thread::sleep(Duration::from_millis(100));
    }
    bail!(
        "timed out waiting for non-blank Android 12 frame: {:?}",
        session.state()
    )
}

fn wait_for_change(
    session: &AndroidSession,
    before: &Frame,
    seq_before: u64,
    timeout: Duration,
) -> Result<bool> {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        match session.state() {
            SessionState::Error(err) => bail!("Android stream session failed: {err}"),
            SessionState::Stopped => bail!("Android stream session stopped early"),
            SessionState::Running { .. } | SessionState::Booting(_) => {}
        }
        if session.frame_seq() > seq_before
            && let Some(cur) = session.latest_frame()
            && frames_differ_significantly(before, &cur)
        {
            return Ok(true);
        }
        thread::sleep(Duration::from_millis(100));
    }
    Ok(false)
}

pub fn network_check(cfg: SessionConfig, kernel: &Path, root: &Path) -> Result<()> {
    let start = Instant::now();
    let mut session = AndroidSession::start(kernel, root, cfg)?;
    ensure!(session.network_enabled, "network adapter missing");
    // A connectivity failure can stall the framework independently of SurfaceFlinger.
    while start.elapsed() < Duration::from_secs(45) {
        match session.state() {
            SessionState::Running { status, .. } if status == "Android 12 ready" => break,
            SessionState::Error(err) => bail!("{err}"),
            SessionState::Stopped => bail!("Android stopped before checking the network"),
            _ => thread::sleep(Duration::from_millis(100)),
        }
    }
    ensure!(
        session.network_connected(),
        "passt unavailable; check the host connection"
    );
    let reply = session
        .control()
        .exec(super::channel::OP_NETWORK, &[], Duration::from_secs(35))?;
    let ready = session.state();
    session.stop();
    ensure!(
        reply.ok,
        "Android connectivity check failed: {}",
        reply.body
    );
    ensure!(
        matches!(ready, SessionState::Running {ref status, ..} if status == "Android 12 ready"),
        "Network: {}; Android did not finish starting: {ready:?}",
        reply.body
    );
    println!("Android 12: {}", reply.body);
    Ok(())
}

pub fn frame_check(
    cfg: SessionConfig,
    kernel: &Path,
    root: &Path,
    screenshot: Option<&Path>,
) -> Result<()> {
    let start = Instant::now();
    let profile = cfg.profile;
    let mut session = AndroidSession::start(kernel, root, cfg)?;
    let first_frame = wait_for_ready(&session, start, Duration::from_secs(180))?;
    thread::sleep(Duration::from_millis(3500));
    let before_frame = session.latest_frame().unwrap_or(first_frame);
    let seq_before = session.frame_seq();
    let tx = session.spec.width * 34 / 100;
    let ty = session.spec.height * 71 / 100;
    session.send_touch(TouchAction::Down, tx, ty);
    thread::sleep(Duration::from_millis(80));
    session.send_touch(TouchAction::Up, tx, ty);

    let mut changed = wait_for_change(&session, &before_frame, seq_before, Duration::from_secs(5))?;
    if !changed {
        session.send_nav(NavKey::Recents);
        changed = wait_for_change(&session, &before_frame, seq_before, Duration::from_secs(4))?;
    }
    ensure!(
        changed,
        "Android display did not visibly respond to touch/nav input"
    );

    thread::sleep(Duration::from_millis(500));
    let final_frame = session.latest_frame().unwrap_or(before_frame);
    let total_frames = session.frame_seq();
    if let Some(path) = screenshot {
        write_ppm(path, &final_frame)?;
    }
    let stop_start = Instant::now();
    session.stop();
    let stop_ms = stop_start.elapsed().as_millis();
    println!(
        "{profile:?}: KVM, {} MiB guest, {}x{} Android 12 frames={} (post-input={}) in {} ms, clean stop in {} ms",
        session.spec.mib,
        final_frame.width,
        final_frame.height,
        seq_before,
        total_frames,
        start.elapsed().as_millis(),
        stop_ms,
    );
    Ok(())
}

pub fn app_check(
    cfg: SessionConfig,
    kernel: &Path,
    root: &Path,
    apk: Option<&Path>,
    uninstall: Option<&str>,
    launch: Option<&str>,
) -> Result<()> {
    let start = Instant::now();
    let profile = cfg.profile;
    let cpu = cfg.cpu;
    let preset = cfg.preset;
    let mut session = AndroidSession::start(kernel, root, cfg)?;
    let _ready = wait_for_ready(&session, start, Duration::from_secs(180))?;
    let boot_ms = start.elapsed().as_millis();

    let bridge = session.native_bridge_status()?.replace('\n', " ");
    let mut apps = session.list_apps()?;
    ensure!(
        apps.iter().any(|(p, _)| p == "com.android.settings"),
        "expected com.android.settings in installed app list"
    );

    let mut install_note = String::new();
    if let Some(apk_path) = apk {
        let out = session.install_apk(apk_path)?.replace('\n', " ");
        apps = session.list_apps()?;
        install_note = format!(" install={out}");
    }
    if let Some(pkg) = uninstall {
        let out = session.uninstall_app(profile, pkg)?.replace('\n', " ");
        apps = session.list_apps()?;
        install_note.push_str(&format!(" uninstall={pkg}({out})"));
    }

    let launch_target = launch.or(match profile {
        Profile::General => Some("com.android.settings"),
        Profile::Lite => None,
    });
    let mut launch_note = String::new();
    if let Some(pkg) = launch_target {
        let before = session.latest_frame();
        let seq = session.frame_seq();
        let out = session.launch_app(profile, pkg)?;
        let changed = match before {
            Some(ref frame) => wait_for_change(&session, frame, seq, Duration::from_secs(6))?,
            None => false,
        };
        launch_note = format!(
            " launch={pkg}({};frame_changed={changed})",
            out.lines().next().unwrap_or("ok")
        );
    }

    let rss = crate::player::rss();
    let storage_note = session.userdata_path.as_ref().map_or_else(
        || "ephemeral".to_owned(),
        |p| format!("persistent({})", p.display()),
    );
    let stop_start = Instant::now();
    session.stop();
    let stop_ms = stop_start.elapsed().as_millis();
    println!(
        "{profile:?}: KVM, {} MiB guest, {} ({}x{}@{}), cpu={}, storage={storage_note}, rss={rss}, boot={boot_ms} ms, apps={}, stop={stop_ms} ms{install_note}{launch_note}\nnative_bridge: {bridge}",
        session.spec.mib,
        preset.label(),
        session.spec.width,
        session.spec.height,
        session.spec.fps,
        cpu.label(),
        apps.len(),
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::linux::{
        channel::{CommandReply, ConsoleInbox, OP_LIST_APPS},
        session::{SessionControl, Shared, parse_app_list},
    };
    use std::sync::{Arc, mpsc};

    #[test]
    fn detects_non_blank_frames_and_protects_screenshot_files() -> Result<()> {
        let blank = Frame {
            width: 64,
            height: 64,
            pixels: vec![0; 64 * 64 * 4],
        };
        assert!(!frame_is_non_blank(&blank));
        let dim = Frame {
            width: 64,
            height: 64,
            pixels: [12, 20, 30, 255].repeat(64 * 64),
        };
        assert!(!frame_is_non_blank(&dim));
        let solid = Frame {
            width: 64,
            height: 64,
            pixels: [120, 140, 160, 255].repeat(64 * 64),
        };
        assert!(!frame_is_non_blank(&solid));
        let mut varied = solid.clone();
        varied.pixels[0..4].copy_from_slice(&[250, 250, 250, 255]);
        assert!(frame_is_non_blank(&varied));
        assert!(!frames_differ_significantly(&solid, &varied));
        assert!(frames_differ_significantly(&blank, &varied));

        let tmp = tempfile::tempdir()?;
        let out = tmp.path().join("shot.ppm");
        write_ppm(&out, &varied)?;
        assert!(std::fs::read(&out)?.starts_with(b"P6\n64 64\n255\n"));
        assert!(write_ppm(&out, &varied).is_err());
        let bad = Frame {
            width: 64,
            height: 64,
            pixels: vec![0; 10],
        };
        assert!(write_ppm(&tmp.path().join("bad.ppm"), &bad).is_err());

        // Shared inbox dispatches replies and publishes frames before sequence.
        let shared = Arc::new(Shared::new());
        let (tx, rx) = mpsc::sync_channel(1);
        shared.insert_pending_for_test(9, tx);
        shared.handle_inbox(ConsoleInbox {
            status: Some("Android 12 ready".into()),
            frame: Some(varied),
            replies: vec![CommandReply {
                req_id: 9,
                ok: true,
                body: "3|com.mobilechess.gp\ns|com.android.settings\nbad".into(),
            }],
        });
        assert_eq!(shared.frame_seq_for_test(), 1);
        assert!(matches!(
            shared.state_for_test(),
            SessionState::Running { frames: 1, .. }
        ));
        let reply = rx.try_recv().unwrap();
        assert_eq!(
            parse_app_list(&reply.body),
            vec![
                ("com.mobilechess.gp".into(), true),
                ("com.android.settings".into(), false),
            ]
        );
        Ok(())
    }

    #[test]
    fn rpc_control_enforces_closed_state_edition_policy_and_apk_guards() -> Result<()> {
        let shared = Arc::new(Shared::new());
        let ctl = SessionControl::from_shared(Arc::clone(&shared));

        // Lite edition policy rejects disallowed packages before talking to the VM.
        assert!(
            ctl.launch_app(Profile::Lite, "com.android.settings")
                .is_err()
        );
        assert!(
            ctl.uninstall_app(Profile::Lite, "com.android.settings")
                .is_err()
        );

        // APK input guards reject non-ZIP, too-small, and symlink files.
        let tmp = tempfile::tempdir()?;
        let tiny = tmp.path().join("tiny.apk");
        std::fs::write(&tiny, b"PK\x03")?;
        assert!(ctl.install_apk(&tiny).is_err());

        let bad_zip = tmp.path().join("notzip.apk");
        std::fs::write(&bad_zip, b"NOTAZIPARCHIVE")?;
        assert!(ctl.install_apk(&bad_zip).is_err());

        let link = tmp.path().join("link.apk");
        std::os::unix::fs::symlink(&bad_zip, &link)?;
        assert!(ctl.install_apk(&link).is_err());

        // Closed session surfaces exact error immediately without blocking.
        shared.close_for_test(SessionState::Error("simulated kvm fault".into()));
        let err = ctl
            .exec(OP_LIST_APPS, &[], Duration::from_secs(5))
            .unwrap_err();
        assert!(format!("{err:#}").contains("simulated kvm fault"));
        Ok(())
    }
}
