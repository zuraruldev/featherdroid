# FeatherDroid

FeatherDroid is a Rust Android emulator and player for Linux x86-64 built directly on KVM. Version 0.5.0 runs **interactive Android 12 inside the native SDL2 desktop window** with live display frames, mouse touch/drag, keyboard input, Android navigation controls (Home, Back, Recents), and clean VM shutdown. The standalone KVM diagnostic, Linux boot check, VirtIO check, and headless Android check remain available.

## Try it

You need Linux with hardware virtualization enabled and read/write access to `/dev/kvm`, recent stable Rust with Cargo (edition 2024), GNU binutils, a system linker, the x86_64-unknown-linux-gnu Rust target and static glibc for the guest, SDL2 and DejaVu Sans or Noto Sans. On Arch Linux the SDL2 compatibility package `sdl2-compat` works. The window uses Wayland or X11. Run as your normal user.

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

## Run Android 12 in the desktop player

Launch the interactive desktop player with a trusted packaged Arch kernel and the prepared ReDroid 12 image:

```sh
kernel=/usr/lib/modules/6.18.71-2-lts/vmlinuz
image=target/android/redroid12.img
./target/release/featherdroid --lite --android "$kernel" "$image"
./target/release/featherdroid --general --android "$kernel" "$image"
```

| Android profile | Guest address space | Display | Frame cap |
|---|---:|---:|---:|
| General | 2048 MiB | 960 × 540 (200 dpi) | 30 fps |
| Lite | 1536 MiB | 640 × 360 (160 dpi) | 15 fps |

Click or drag inside the Android screen to send touch input, type directly while Android is focused, and use the side toolbar or `Alt+H` (Home), `Alt+B` (Back), `Alt+R` (Recents), `Alt+S` (Stop), `F5` (Restart), and `F11` (Fullscreen). Stopping or closing the window interrupts the KVM vCPU, joins the worker thread, and releases guest RAM and the temporary CoW overlay (stored on disk under `$XDG_CACHE_HOME/featherdroid` or `$HOME/.cache/featherdroid`, capped at 512 MiB of dirty pages).

To verify live rendered frames, touch/navigation input response, and clean shutdown headlessly (optionally writing a P6 PPM screenshot without overwriting existing files):

```sh
./target/release/featherdroid --lite --android-frame-check "$kernel" "$image" --screenshot frame.ppm
```

Audio note: the pinned upstream ReDroid 12 image ships AOSP's stub `audio.primary.default.so` (no ALSA hardware audio output), so audio output is not claimed in v0.5.0.

## Boot Android 12 without a window

The [guest bootstrap](guest/android.rs) starts the upstream [ReDroid](https://github.com/remote-android/redroid-doc) Android 12 64-bit userspace inside FeatherDroid's VM. Docker is only an image download/export tool. No privileged container, QEMU, Waydroid, host ADB port, host filesystem mount or guest internet connection is required. The `qemu=1` init argument is part of the upstream image's entry point, not a QEMU invocation.

Use only trusted inputs. The guest must use a packaged Arch x86-64 kernel at `/usr/lib/modules/<release>/vmlinuz` with binderfs, ext4, VirtIO block, compressed module support and the [matching modules](src/linux/devices/archive.rs). The guest loads its own modules, including those required by Android's network service even on an isolated system. The command does not load host modules. Kernel and filesystem header checks are not authentication. This is a development image, not a security boundary for hostile inputs.

### Prepare the image once

The following Bash commands use Docker with Linux/amd64 export support, GNU tar, SHA-256 tools and `mke2fs` with tarball support. Allow several GiB for Docker's cache, the archives and a sparse 4 GiB filesystem. Run from the project root, in a fresh directory for each preparation. These files stay under the ignored build directory and will be removed by `cargo clean`. To keep the image longer, store it privately outside the repository.

```bash
(
  set -eu
  umask 077
  mkdir -p target
  mkdir target/android
  cd target/android
  ref=redroid/redroid@sha256:a6c464bbedcf1dcb67dbf91f329fbb19bee5b50631f0ca6bda6ed7c41b0e64e2
  layer=5c010910096953e774cdbb3687e00a315c8d59101fa240b3789d4274db03fe9b
  docker pull --platform linux/amd64 "$ref"
  docker image save --platform linux/amd64 "$ref" -o upstream.tar
  tar -xOf upstream.tar "blobs/sha256/$layer" > root.tar.gz
  printf '%s  root.tar.gz\n' "$layer" | sha256sum --check
  mke2fs -q -t ext4 -b 4096 -m 0 -L redroid12 -d root.tar.gz redroid12.img 4G
)
```

This recipe is for the pinned single-layer `12.0.0_64only-latest` build only. It preserves file ownership and capabilities without extracting Android files into the host root. The repository contains no Android system image or third-party kernel. Consult the upstream project and component licenses before redistributing an image.

### Run the check

```sh
ls /usr/lib/modules/*/vmlinuz
kernel=/usr/lib/modules/6.18.71-2-lts/vmlinuz  # select an installed package
image=target/android/redroid12.img
./target/release/featherdroid --lite --android-check "$kernel" "$image"
./target/release/featherdroid --general --android-check "$kernel" "$image"
```

One CPU is exposed to Android. Lite allocates 1536 MiB of guest address space and General allocates 2048 MiB. On an 8 GiB Arch laptop (Linux `6.18.71-2-lts` and `7.3.11-arch1-2`), observed peak process RSS during headless boot was ~1536 MiB for Lite and ~1809–1871 MiB for General. The guest uses software rendering. Android sees a writable disk, but the original regular ext4 file is opened read-only. Writes go to a temporary 4 KiB-page overlay capped at 512 MiB of dirty pages and are discarded on exit. Allow space for the overlay in the temporary directory. No login or data persists. Symlinks, non-regular files, non-page-aligned sizes and images larger than 16 GiB are rejected.

Success requires `ro.build.version.release=12`, `sys.boot_completed=1` and an exact `package:android` result from a successful `cmd package list packages android` request inside the guest. The host requires ordered console markers from the bootstrap observer. Only a trusted guest can make those markers meaningful. The check ends the VM after this evidence or fails after at most 180 seconds. The output is not a claim of interactive performance or game compatibility.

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

## Test VirtIO devices

`--devices-check` boots two independent Linux VMs in sequence. This is a headless driver test. No guest window, elevated host permissions, network configuration or physical input capture is required.

```sh
# Use the installed Arch kernel selected above.
./target/release/featherdroid --lite --devices-check "$kernel"
./target/release/featherdroid --general --devices-check "$kernel"
# Optional: save the new raw test disk. Choose a filename that does not exist.
./target/release/featherdroid --lite --devices-check "$kernel" --disk probe.img
```

Use a **trusted Arch Linux kernel package** at `/usr/lib/modules/<release>/vmlinuz` with its matching drivers. This mode depends on built-in VirtIO block, evdev, packet sockets and devtmpfs support, and on guest support for loading compressed modules. The [archive builder](src/linux/devices/archive.rs) reads the package's Zstandard-compressed `failover`, `net_failover`, `virtio_net`, `virtio_input` and `virtio_mmio` modules. They load inside the guest only. No kernels or modules ship in this repository. Other distributions and custom kernel layouts are not supported by this check.

The [Rust guest](guest/devices.rs) and [VirtIO bus](src/linux/devices/mod.rs) exercise these paths:

- **Disk:** Linux writes and syncs a 4 KiB record on a new 8 MiB disk. The host destroys the first VM, checks the marker and starts a fresh VM with the same disk exposed read-only. Linux checks all 4 KiB. By default the disk is temporary. `--disk` creates a private new file and refuses existing files and symlinks. If a later step fails, the new file may remain. No existing disk is opened for reuse.
- **Ethernet:** the guest exchanges an experimental Ethernet frame with a local responder in the VM process. It verifies the returned payload. There is no TAP interface, bridge, IP routing or internet access.
- **Input:** after the guest opens the virtual keyboard, the host injects an A key press and release with synchronization events. The guest reads and validates them through evdev. It never reads your actual keyboard.

Both guests must report the expected device results and PID 1 over the virtual console. Successful output ends with `disk=write+reboot+read ethernet=round-trip keyboard=down+up`. The entire check has a 20-second deadline. These diagnostic devices implement only the features used by the probe, not a full Android hardware platform.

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
FEATHERDROID_TEST_KERNEL="$kernel" FEATHERDROID_ANDROID_IMAGE="$image" \
  SDL_VIDEODRIVER=dummy cargo test --locked -- --include-ignored
# Hardware checks without Android assets:
FEATHERDROID_TEST_KERNEL="$kernel" SDL_VIDEODRIVER=dummy \
  cargo test --locked -- --include-ignored --skip android_framework_responds
```

The ordinary suite excludes live KVM tests. Set `kernel` and `image` as above for the full suite. It uses a real KVM vCPU even with the dummy video driver. To capture the window, set `FEATHERDROID_CAPTURE_DIR` to an existing empty directory for the full suite. The desktop test writes three PPM files without overwriting existing files.

## Scope

The [diagnostic host](src/machine.rs) boots a single vCPU in 32-bit protected mode and supplies a flat framebuffer. The [diagnostic guest](guest/diagnostic.S) receives input in registers and yields with `HLT` after each frame. Interactive Android mode (`--android`) runs full x86-64 Linux + Android 12 inside KVM with VirtIO-Block and VirtIO-Console frame/input streaming; both modes use SDL software rendering without host GPU passthrough yet.

Next: persistent per-edition storage, APK installation, and an app/game launcher in v0.6.0. General is intended for a broader app library; Lite targets one game at a time, Magic Chess: Go Go or Seven Knights Idle Adventure. Compatibility, logins, ARM translation needs, FPS and RAM savings are unverified.

[Design](docs/superpowers/specs/2026-12-28-featherdroid-design.md) · [First boot](docs/superpowers/plans/2026-12-28-first-boot.md) · [Linux boot](docs/superpowers/plans/2026-12-28-linux-boot.md) · [Device checks](docs/superpowers/plans/2026-12-28-virtio.md) · [Android boot](docs/superpowers/plans/2026-12-28-android-boot.md) · [Android display](docs/superpowers/plans/2026-12-28-android-display.md)
