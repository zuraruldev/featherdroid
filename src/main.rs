#[cfg(test)]
mod checks;
mod display;
mod player;
mod text;
use anyhow::{Result, bail, ensure};
use featherdroid::{Input, Machine, Profile};

const USAGE: &str = "featherdroid [--general | --lite] [--check]\n  --check   Boot the diagnostic and verify keyboard and pointer input without a window.";
fn options(args: &[&str]) -> Result<(Profile, bool)> {
    let mut selected = None;
    let mut check = false;
    for arg in args {
        match *arg {
            "--general" | "--lite" if selected.is_none() => {
                selected = Some(if *arg == "--lite" {
                    Profile::Lite
                } else {
                    Profile::General
                })
            }
            "--check" if !check => check = true,
            _ => bail!("Unknown or repeated option: {arg:?}\n{USAGE}"),
        }
    }
    Ok((selected.unwrap_or(Profile::General), check))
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
    if probe {
        check(profile)
    } else {
        display::run(profile)
    }
}
