#[cfg(test)]
mod checks;
mod display;
mod linux;
mod player;
mod text;
use anyhow::{Result, bail, ensure};
use featherdroid::{Input, Machine, Profile};

const USAGE: &str = "featherdroid [--general | --lite] [--check | --linux-check PATH | --devices-check PATH [--disk NEW_PATH] | --android-check KERNEL ROOTFS]\n  --check              Test the diagnostic framebuffer and input without a window.\n  --linux-check PATH   Boot a trusted local x86-64 bzImage to PID 1 and exit.\n  --android-check KERNEL ROOTFS   Check Android 12 on a trusted ReDroid ext4 image.\n  --devices-check PATH Verify disk, isolated Ethernet and keyboard using two Arch guest boots.\n  --disk NEW_PATH      Preserve the fresh 8 MiB test image; never overwrites files.";
#[derive(Debug, PartialEq, Eq)]
enum Mode<'a> {
    Window,
    Diagnostic,
    Linux(&'a str),
    Android(&'a str, &'a str),
    Devices(&'a str, Option<&'a str>),
}
fn options<'a>(args: &[&'a str]) -> Result<(Profile, Mode<'a>)> {
    let mut profile = None;
    let mut mode = Mode::Window;
    let mut disk = None;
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
            "--check" | "--linux-check" | "--devices-check" | "--android-check"
                if mode != Mode::Window =>
            {
                bail!("conflicting checks\n{USAGE}")
            }
            "--android-check" => {
                let mut next = || {
                    args.next()
                        .filter(|s| !s.is_empty() && !s.starts_with("--"))
                        .ok_or_else(|| {
                            anyhow::anyhow!("--android-check requires KERNEL and ROOTFS")
                        })
                };
                mode = Mode::Android(next()?, next()?);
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
            _ => bail!("Unknown or repeated option: {arg:?}\n{USAGE}"),
        }
    }
    if disk.is_some() {
        let Mode::Devices(path, _) = mode else {
            bail!("--disk requires --devices-check");
        };
        mode = Mode::Devices(path, disk);
    }
    Ok((profile.unwrap_or(Profile::General), mode))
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
    let (profile, probe) = options(&args.iter().map(String::as_str).collect::<Vec<_>>())?;
    match probe {
        Mode::Android(kernel, root) => {
            linux::check(profile, kernel, linux::Check::Android(root.into()))
        }
        Mode::Window => display::run(profile),
        Mode::Diagnostic => check(profile),
        Mode::Linux(path) => linux::check(profile, path, linux::Check::Kernel),
        Mode::Devices(path, disk) => {
            linux::check(profile, path, linux::Check::Devices(disk.map(Into::into)))
        }
    }
}
