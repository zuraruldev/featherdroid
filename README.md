# FeatherDroid

FeatherDroid is a Rust desktop player for Linux x86-64 built directly on KVM. This first milestone boots a bundled x86 **diagnostic**, not Android. It does not install APKs or run games yet. It uses neither Waydroid nor a separate emulator process.

## Try it

You need Linux with hardware virtualization enabled and read/write access to `/dev/kvm`, recent stable Rust with Cargo (edition 2024), GNU binutils, a system linker, SDL2 and DejaVu Sans or Noto Sans. On Arch Linux the SDL2 compatibility package `sdl2-compat` works. The window uses Wayland or X11. Run as your normal user.

```sh
cargo build --release --locked
./target/release/featherdroid --lite
```

Press **Space** to boot. The guest draws the landscape and crosshair. Click the image or use the arrow keys. Restart resets the marker to the center. Closing the window or stopping releases the VM. Use `--general` for the other profile (the default).

| Action | Control |
|---|---|
| Start or stop | Space |
| Restart while running | F5 |
| Change profile while stopped | P |
| Fullscreen | F11 |
| Leave fullscreen, otherwise quit | Esc |
| Move focus and activate | Tab, Shift+Tab, Enter |

## What the numbers mean

| Diagnostic profile | Guest address space | Framebuffer | Presentation limit |
|---|---:|---:|---:|
| General | 64 MiB | 640 × 360 | 60 Hz |
| Lite | 16 MiB | 480 × 270 | 30 Hz |

Guest RAM is an anonymous mapping. Linux backs pages as they are touched. The RSS reading is resident memory for this process, including resident guest pages. Do not add guest address space and RSS together. The player redraws on events and periodically refreshes the memory reading. The presentation cap is not a measured game frame rate. These settings are for the diagnostic only.

## Check the engine

```sh
./target/release/featherdroid --general --check
./target/release/featherdroid --lite --check
```

These commands run without a window, verify pixel changes after input, then exit. If KVM is unavailable, check firmware virtualization support and ask your system administrator about KVM device access. There is no software fallback. If only the desktop fails, check the display session and installed fonts.

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test --locked
# Include hardware tests and render into SDL's test display:
SDL_VIDEODRIVER=dummy cargo test --locked -- --include-ignored
```

The ordinary suite excludes live KVM tests. The full suite uses a real KVM vCPU even with the dummy video driver. To capture the window, set `FEATHERDROID_CAPTURE_DIR` to an existing empty directory for the full suite. The desktop test writes three PPM files without overwriting existing files.

## Scope

The [Rust host](src/machine.rs) boots a single vCPU in 32-bit protected mode and supplies a flat framebuffer. The [diagnostic](guest/diagnostic.S) receives input in registers and yields with `HLT` after each frame. Only the fixed, trusted program is supported. It runs synchronously until it yields; this design is not suitable for arbitrary images. There is no virtual disk, network, Android graphics stack or GPU acceleration. The desktop uses SDL software rendering.

The next target is a Linux kernel and initramfs. Android requires compatible virtual devices and an Android system image. General is intended for a broader app library; Lite targets one game at a time, Magic Chess: Go Go or Seven Knights Idle Adventure. Compatibility, logins, ARM translation needs, FPS and RAM savings are unverified.

[Design](docs/superpowers/specs/2026-12-28-featherdroid-design.md) · [Implementation plan](docs/superpowers/plans/2026-12-28-first-boot.md)
