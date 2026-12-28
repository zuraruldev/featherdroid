#[cfg(test)]
mod checks;
mod display;
mod games;
mod graphics;
mod keymap;
mod layout;
mod library_view;
mod linux;
mod player;
mod resources;
mod text;

use anyhow::{Result, bail, ensure};
use featherdroid::{Input, Machine, Profile};
use graphics::DisplayPreset;
use linux::{
    session::{SessionConfig, spec_for},
    storage,
};
use player::AndroidLaunchOptions;
use resources::CpuProfile;
use std::path::{Path, PathBuf};

const USAGE: &str = "\
featherdroid [--general | --lite] [MODE] [OPTIONS]
  --system-info                  Print host KVM, RAM, GPU, and edition readiness without booting a VM.
  --check                        Test the diagnostic framebuffer and input without a window.
  --linux-check PATH             Boot a trusted local x86-64 bzImage to PID 1 and exit.
  --devices-check PATH           Verify disk, isolated Ethernet and keyboard using two Arch guest boots.
  --disk NEW_PATH                Preserve the fresh 8 MiB test image; never overwrites files.
  --android-check KERNEL ROOTFS  Check Android 12 headlessly on a trusted ReDroid ext4 image.
  --player                       Open installed Android with persistent data and the running Arch kernel.
  --android KERNEL ROOTFS        Launch the interactive Android 12 desktop player & game launcher.
  --offline                      Disable Android internet (desktop uses passt when installed).
  --android-net-check K R        Test Android DNS and outbound TCP over passt.
  --android-frame-check K R      Verify live Android 12 frames, input and clean stop headlessly.
  --android-app-check K R        Verify persistent storage, app listing, native bridge, APK install/launch.
  --screenshot NEW_PATH          Save the verified Android frame as a P6 PPM; never overwrites files.
  --persist                      Persist /data in $XDG_DATA_HOME/featherdroid/{general,lite}-userdata.img.
  --data-dir DIR                 Persist /data in DIR/{general,lite}-userdata.img.
  --graphics PRESET              Resolution/FPS preset: eco, balanced, hd, smooth.
  --cpu-profile PROFILE          Guest vCPU scheduling profile: eco, balanced, performance.
  --apk FILE_OR_DIR              Install a single APK or directory of splits once Android 12 is ready (--android / --android-app-check).
  --uninstall PACKAGE            Uninstall an Android package once ready (--android-app-check).
  --launch PACKAGE               Launch an Android package once ready (--android / --android-app-check).";

#[derive(Debug, PartialEq, Eq)]
enum Mode<'a> {
    Window,
    SystemInfo,
    Diagnostic,
    Linux(&'a str),
    AndroidCheck(&'a str, &'a str),
    Player,
    AndroidWindow(&'a str, &'a str),
    AndroidFrameCheck(&'a str, &'a str, Option<&'a str>),
    AndroidNetCheck(&'a str, &'a str),
    AndroidAppCheck(&'a str, &'a str),
    Devices(&'a str, Option<&'a str>),
}

#[derive(Debug, PartialEq, Eq)]
struct Parsed<'a> {
    profile: Profile,
    mode: Mode<'a>,
    offline: bool,
    persist: bool,
    data_dir: Option<&'a str>,
    graphics: Option<DisplayPreset>,
    cpu: Option<CpuProfile>,
    apk: Option<&'a str>,
    uninstall: Option<&'a str>,
    launch: Option<&'a str>,
}

fn options<'a>(args: &[&'a str]) -> Result<Parsed<'a>> {
    let mut profile = None;
    let mut mode = Mode::Window;
    let mut disk = None;
    let mut screenshot = None;
    let mut offline = false;
    let mut persist = false;
    let mut data_dir = None;
    let mut graphics = None;
    let mut cpu = None;
    let mut apk = None;
    let mut uninstall = None;
    let mut launch = None;
    let mut args = args.iter().copied();

    while let Some(arg) = args.next() {
        match arg {
            "--general" | "--lite" if profile.is_none() => {
                profile = Some(if arg == "--lite" {
                    Profile::Lite
                } else {
                    Profile::General
                })
            }
            "--system-info"
            | "--check"
            | "--linux-check"
            | "--devices-check"
            | "--android-check"
            | "--player"
            | "--android"
            | "--android-frame-check"
            | "--android-net-check"
            | "--android-app-check"
                if mode != Mode::Window =>
            {
                bail!("conflicting modes\n{USAGE}")
            }
            "--player" => mode = Mode::Player,
            "--system-info" => mode = Mode::SystemInfo,
            "--offline" if !offline => offline = true,
            "--android-net-check"
            | "--android-check"
            | "--android"
            | "--android-frame-check"
            | "--android-app-check" => {
                let mut next = || {
                    args.next()
                        .filter(|s| !s.is_empty() && !s.starts_with("--"))
                        .ok_or_else(|| anyhow::anyhow!("{arg} requires KERNEL and ROOTFS\n{USAGE}"))
                };
                let (k, r) = (next()?, next()?);
                mode = match arg {
                    "--android-net-check" => Mode::AndroidNetCheck(k, r),
                    "--android-check" => Mode::AndroidCheck(k, r),
                    "--android" => Mode::AndroidWindow(k, r),
                    "--android-frame-check" => Mode::AndroidFrameCheck(k, r, None),
                    _ => Mode::AndroidAppCheck(k, r),
                };
            }
            "--check" => mode = Mode::Diagnostic,
            "--linux-check" | "--devices-check" => {
                let path = args
                    .next()
                    .filter(|s| !s.is_empty() && !s.starts_with("--"))
                    .ok_or_else(|| anyhow::anyhow!("{arg} requires a kernel path\n{USAGE}"))?;
                mode = if arg == "--linux-check" {
                    Mode::Linux(path)
                } else {
                    Mode::Devices(path, None)
                };
            }
            "--disk" if disk.is_none() => {
                disk = Some(
                    args.next()
                        .filter(|s| !s.is_empty() && !s.starts_with("--"))
                        .ok_or_else(|| anyhow::anyhow!("--disk requires an unused path"))?,
                );
            }
            "--screenshot" if screenshot.is_none() => {
                screenshot = Some(
                    args.next()
                        .filter(|s| !s.is_empty() && !s.starts_with("--"))
                        .ok_or_else(|| anyhow::anyhow!("--screenshot requires an unused path"))?,
                );
            }
            "--persist" if !persist && data_dir.is_none() => persist = true,
            "--data-dir" if data_dir.is_none() && !persist => {
                data_dir = Some(
                    args.next()
                        .filter(|s| !s.is_empty() && !s.starts_with("--"))
                        .ok_or_else(|| anyhow::anyhow!("--data-dir requires a directory path"))?,
                );
            }
            "--graphics" if graphics.is_none() => {
                let val = args
                    .next()
                    .filter(|s| !s.is_empty() && !s.starts_with("--"))
                    .ok_or_else(|| {
                        anyhow::anyhow!("--graphics requires eco, balanced, hd, or smooth")
                    })?;
                graphics = Some(DisplayPreset::parse(val)?);
            }
            "--cpu-profile" if cpu.is_none() => {
                let val = args
                    .next()
                    .filter(|s| !s.is_empty() && !s.starts_with("--"))
                    .ok_or_else(|| {
                        anyhow::anyhow!("--cpu-profile requires eco, balanced, or performance")
                    })?;
                cpu = Some(CpuProfile::parse(val)?);
            }
            "--apk" if apk.is_none() => {
                apk = Some(
                    args.next()
                        .filter(|s| !s.is_empty() && !s.starts_with("--"))
                        .ok_or_else(|| anyhow::anyhow!("--apk requires an APK file path"))?,
                );
            }
            "--uninstall" if uninstall.is_none() => {
                let pkg = args
                    .next()
                    .filter(|s| !s.is_empty() && !s.starts_with("--"))
                    .ok_or_else(|| {
                        anyhow::anyhow!("--uninstall requires an Android package name")
                    })?;
                ensure!(
                    games::is_valid_package(pkg),
                    "invalid Android package name {pkg:?}"
                );
                uninstall = Some(pkg);
            }
            "--launch" if launch.is_none() => {
                let pkg = args
                    .next()
                    .filter(|s| !s.is_empty() && !s.starts_with("--"))
                    .ok_or_else(|| anyhow::anyhow!("--launch requires an Android package name"))?;
                ensure!(
                    games::is_valid_package(pkg),
                    "invalid Android package name {pkg:?}"
                );
                launch = Some(pkg);
            }
            _ => bail!("Unknown or repeated option: {arg:?}\n{USAGE}"),
        }
    }

    if disk.is_some() {
        let Mode::Devices(path, _) = mode else {
            bail!("--disk requires --devices-check");
        };
        mode = Mode::Devices(path, disk);
    }
    if screenshot.is_some() {
        let Mode::AndroidFrameCheck(k, r, _) = mode else {
            bail!("--screenshot requires --android-frame-check");
        };
        mode = Mode::AndroidFrameCheck(k, r, screenshot);
    }
    ensure!(
        !offline || matches!(mode, Mode::AndroidWindow(_, _) | Mode::Player),
        "--offline requires --android or --player"
    );
    let is_android_stream = matches!(
        mode,
        Mode::Player
            | Mode::AndroidNetCheck(_, _)
            | Mode::AndroidWindow(_, _)
            | Mode::AndroidFrameCheck(_, _, _)
            | Mode::AndroidAppCheck(_, _)
    );
    if (persist || data_dir.is_some() || graphics.is_some() || cpu.is_some()) && !is_android_stream
    {
        bail!(
            "--persist, --data-dir, --graphics, and --cpu-profile require an Android player or streaming check"
        );
    }
    let supports_apps = matches!(
        mode,
        Mode::Player | Mode::AndroidWindow(_, _) | Mode::AndroidAppCheck(_, _)
    );
    if (apk.is_some() || launch.is_some()) && !supports_apps {
        bail!("--apk and --launch require --player, --android or --android-app-check");
    }
    if uninstall.is_some() && !matches!(mode, Mode::AndroidAppCheck(_, _)) {
        bail!("--uninstall requires --android-app-check");
    }

    let profile = profile.unwrap_or(Profile::General);
    if let Some(pkg) = launch {
        ensure!(
            games::is_allowed_in_edition(profile, pkg),
            "package {pkg:?} is not allowed in {profile:?} edition (Lite only allows Magic Chess: Go Go and Seven Knights Idle Adventure)"
        );
    }
    if let Some(pkg) = uninstall {
        ensure!(
            games::is_allowed_in_edition(profile, pkg),
            "package {pkg:?} cannot be uninstalled in {profile:?} edition (Lite only manages Magic Chess: Go Go and Seven Knights Idle Adventure)"
        );
    }

    Ok(Parsed {
        profile,
        mode,
        offline,
        persist,
        data_dir,
        graphics,
        cpu,
        apk,
        uninstall,
        launch,
    })
}

fn resolve_data_dir(persist: bool, data_dir: Option<&str>) -> Result<Option<PathBuf>> {
    if let Some(dir) = data_dir {
        return Ok(Some(PathBuf::from(dir)));
    }
    if persist {
        return Ok(Some(storage::default_data_dir()?));
    }
    Ok(None)
}

fn print_system_info() {
    let kvm_ok = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/kvm")
        .is_ok();
    let threads = std::thread::available_parallelism()
        .map(std::num::NonZeroUsize::get)
        .unwrap_or(1);
    let mke2fs_ok = std::process::Command::new("mke2fs")
        .arg("-V")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    println!("FeatherDroid v{}", env!("CARGO_PKG_VERSION"));
    println!(
        "KVM (/dev/kvm): {}",
        if kvm_ok { "ready" } else { "unavailable" }
    );
    println!("Host CPU threads: {threads}");
    println!(
        "Android network: {}",
        if linux::network_helper().is_some() {
            "passt installed (IPv4)"
        } else {
            "offline; install passt"
        }
    );
    match resources::host_memory() {
        Some(m) => {
            println!(
                "Host Memory: {} MiB total, {} MiB available, {} MiB swap free ({} MiB swap total)",
                m.total_mib, m.available_mib, m.swap_free_mib, m.swap_total_mib
            );
            for (name, p) in [("General", Profile::General), ("Lite", Profile::Lite)] {
                let s = spec_for(p, DisplayPreset::default_for(p));
                let adv = resources::check_headroom(s.mib, m);
                let note = adv.warning.as_deref().unwrap_or("ok");
                println!(
                    "Edition {name}: {} MiB guest, {}x{} @ {} fps, CPU {} ({note})",
                    s.mib,
                    s.width,
                    s.height,
                    s.fps,
                    CpuProfile::default_for(p).label()
                );
            }
        }
        None => println!("Host Memory: unavailable"),
    }
    let gpus = graphics::detect_gpus();
    println!("Graphics: {}", graphics::format_gpu_summary(&gpus));
    for g in &gpus {
        println!(
            "  DRM {}: driver={} pci={} mesa_render_capable={}",
            g.node, g.driver, g.pci_id, g.mesa_render_capable
        );
    }
    println!(
        "Persistent storage tool (mke2fs): {}",
        if mke2fs_ok {
            "ready"
        } else {
            "missing (install e2fsprogs)"
        }
    );
    println!("Lite game slots:");
    for slot in games::LITE_GAMES {
        println!(
            "  - {} ({}) [{} MiB, recommended: {}, CPU {}]",
            slot.name,
            slot.package,
            slot.guest_mib,
            slot.preset.label(),
            slot.cpu.label()
        );
    }
}

fn check(p: Profile) -> Result<()> {
    let (w, h) = p.geometry();
    let mut machine = Machine::boot(p)?;
    let marker = Some(0xfff5bb);
    ensure!(machine.pixel(w / 2, h / 2) == marker, "boot marker missing");
    machine.send(Input::Right)?;
    ensure!(
        machine.pixel(w / 2 + 12, h / 2) == marker && machine.pixel(w / 2, h / 2) != marker,
        "key input failed"
    );
    machine.send(Input::Click(32, 44))?;
    ensure!(
        machine.pixel(32, 44) == marker && machine.pixel(w / 2 + 12, h / 2) != marker,
        "pointer input failed"
    );
    println!(
        "{p:?}: KVM guest passed boot, keyboard and pointer checks. {w}x{h}, {} MiB guest, {} process RSS.",
        p.mib(),
        player::rss()
    );
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args_os()
        .skip(1)
        .map(|arg| {
            arg.into_string()
                .map_err(|_| anyhow::anyhow!("Options must be valid UTF-8"))
        })
        .collect::<Result<_>>()?;
    if args == ["--help"] || args == ["-h"] {
        println!("{USAGE}");
        return Ok(());
    }
    let parsed = options(&args.iter().map(String::as_str).collect::<Vec<_>>())?;
    let preset = parsed
        .graphics
        .unwrap_or_else(|| DisplayPreset::default_for(parsed.profile));
    let cpu = parsed
        .cpu
        .unwrap_or_else(|| CpuProfile::default_for(parsed.profile));
    let data_dir = resolve_data_dir(
        parsed.persist || parsed.mode == Mode::Player,
        parsed.data_dir,
    )?;

    match parsed.mode {
        Mode::SystemInfo => {
            print_system_info();
            Ok(())
        }
        Mode::AndroidCheck(kernel, root) => {
            linux::check(parsed.profile, kernel, linux::Check::Android(root.into()))
        }
        Mode::AndroidWindow(_, _) | Mode::Player => {
            let (kernel, root) = if let Mode::AndroidWindow(k, r) = parsed.mode {
                (PathBuf::from(k), PathBuf::from(r))
            } else {
                let root = storage::default_data_dir()?.join("redroid12.img");
                ensure!(
                    root.is_file(),
                    "Missing {}. Run scripts/install-desktop.sh first.",
                    root.display()
                );
                let release = std::fs::read_to_string("/proc/sys/kernel/osrelease")?;
                let kernel = Path::new("/usr/lib/modules")
                    .join(release.trim())
                    .join("vmlinuz");
                ensure!(
                    kernel.is_file(),
                    "Missing {}. Reboot after a kernel update or specify --android KERNEL ROOTFS.",
                    kernel.display()
                );
                (kernel, root)
            };
            display::run_android(AndroidLaunchOptions {
                profile: parsed.profile,
                kernel,
                root,
                preset,
                cpu,
                data_dir,
                network: !parsed.offline && linux::network_helper().is_some(),
                startup_apk: parsed.apk.map(PathBuf::from),
                startup_launch: parsed.launch.map(ToOwned::to_owned),
            })
        }
        Mode::AndroidNetCheck(kernel, root) => linux::session::network_check(
            SessionConfig {
                profile: parsed.profile,
                preset,
                cpu,
                data_dir,
                network: true,
            },
            Path::new(kernel),
            Path::new(root),
        ),
        Mode::AndroidFrameCheck(kernel, root, shot) => linux::session::frame_check(
            SessionConfig {
                profile: parsed.profile,
                preset,
                cpu,
                data_dir,
                network: false,
            },
            Path::new(kernel),
            Path::new(root),
            shot.map(Path::new),
        ),
        Mode::AndroidAppCheck(kernel, root) => linux::session::app_check(
            SessionConfig {
                profile: parsed.profile,
                preset,
                cpu,
                data_dir,
                network: false,
            },
            Path::new(kernel),
            Path::new(root),
            parsed.apk.map(Path::new),
            parsed.uninstall,
            parsed.launch,
        ),
        Mode::Window => display::run(parsed.profile),
        Mode::Diagnostic => check(parsed.profile),
        Mode::Linux(path) => linux::check(parsed.profile, path, linux::Check::Kernel),
        Mode::Devices(path, disk) => linux::check(
            parsed.profile,
            path,
            linux::Check::Devices(disk.map(Into::into)),
        ),
    }
}
