# FeatherDroid

FeatherDroid is a Rust desktop player for Linux x86-64 built directly on KVM. Version 0.2.0 boots a **real Linux kernel to PID 1** in the terminal. The desktop window still runs the interactive x86 diagnostic. Neither mode boots Android. It does not install APKs or run games yet. It uses neither Waydroid nor a separate emulator process.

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

## Boot Linux to userspace

Use a **trusted local x86-64 Linux bzImage**. No kernel is included or downloaded. Use a relocatable kernel with x86 boot protocol 2.12 or newer that supports loading at 16 MiB, a built-in initramfs loader, ELF64 binaries, and a built-in 8250 serial console. The file size limit is 128 MiB. The host must allow KVM interrupt-controller, PIT and IRQ eventfd support. No root privileges are needed.

On Arch, list the installed kernel images, then set `kernel` to one of the paths printed. The version below is an example.

```sh
ls /usr/lib/modules/*/vmlinuz
kernel=/usr/lib/modules/6.18.71-2-lts/vmlinuz
./target/release/featherdroid --lite --linux-check "$kernel"
./target/release/featherdroid --general --linux-check "$kernel"
```

Linux gets one vCPU and **256 MiB in Lite** or **512 MiB in General**. Those are guest address-space limits, not measured RAM usage. This check needs no display. It does not use the host's initramfs or mount any host storage.

The [boot code](src/linux/mod.rs) starts the kernel with a small, build-generated initramfs. Its [init program](guest/init.S) checks `getpid() == 1` and reports the guest's own kernel release via `uname`. The virtual COM1 console must receive that report followed by the exact line `FEATHERDROID_READY pid=1`. The host then tears down the VM and prints the result. Elapsed time includes image loading and teardown. This is a one-shot check, not an interactive shell or a graceful guest shutdown.

A missing or incompatible image, guest panic, excess serial output (1 MiB) or 20-second timeout fails the command. If a boot times out, check for built-in serial console and initramfs support. Header validation is not image authentication. Only boot kernels you trust.

## Desktop diagnostic settings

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
FEATHERDROID_TEST_KERNEL="$kernel" SDL_VIDEODRIVER=dummy cargo test --locked -- --include-ignored
```

The ordinary suite excludes live KVM tests. Set `kernel` as above for the full suite. It uses a real KVM vCPU even with the dummy video driver. To capture the window, set `FEATHERDROID_CAPTURE_DIR` to an existing empty directory for the full suite. The desktop test writes three PPM files without overwriting existing files.

## Scope

The [Rust host](src/machine.rs) boots a single vCPU in 32-bit protected mode and supplies a flat framebuffer. The [diagnostic](guest/diagnostic.S) receives input in registers and yields with `HLT` after each frame. The desktop supports only that fixed, trusted program. It runs synchronously until it yields; this design is not suitable for arbitrary images. There is no virtual disk, network, Android graphics stack or GPU acceleration. The desktop uses SDL software rendering.

Next: virtual devices for storage and input. Android requires compatible virtual devices and an Android system image. General is intended for a broader app library; Lite targets one game at a time, Magic Chess: Go Go or Seven Knights Idle Adventure. Compatibility, logins, ARM translation needs, FPS and RAM savings are unverified.

[Design](docs/superpowers/specs/2026-12-28-featherdroid-design.md) · [First boot](docs/superpowers/plans/2026-12-28-first-boot.md) · [Linux boot](docs/superpowers/plans/2026-12-28-linux-boot.md)
