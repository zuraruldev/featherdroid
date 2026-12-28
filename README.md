# FeatherDroid

FeatherDroid v1.0.0 is an independent, lightweight Android 12 emulator and game player for Linux x86-64 written in Rust directly on Linux KVM. No Waydroid, no QEMU, no Electron, no privileged container runtime, and no host ADB port are required.

It ships two editions from one native binary:

- **General (`--general`, default):** broader Android 12 app library, 2048 MiB guest address space, 960 x 540 @ 30 fps (`Balanced`), persistent `general-userdata.img`.
- **Lite (`--lite`):** focused 2-game launcher for *Magic Chess: Go Go* (`com.mobilechess.gp`) and *Seven Knights Idle Adventure* (`com.netmarble.skiagb`), one game at a time (auto force-stopping the other slot on launch), 1536 MiB guest address space, 640 x 360 @ 15 fps (`Eco`), `Eco` vCPU priority, persistent `lite-userdata.img`, and automatic VM shutdown on Stop or window close.

## Measured Laptop Benchmarks (v1.0.0)

Measured on an 8 GiB Arch Linux laptop (Intel Core i5-1135G7 4C/8T, 7625 MiB usable RAM, 3812 MiB zram swap, `/dev/kvm`) using the pinned ReDroid 12 image with persistent `/data`:

| Edition | Kernel | Guest RAM | Preset / CPU | Boot to Ready | Process RSS | Clean Stop |
|---|---|---:|---|---:|---:|---:|
| Lite (`--lite`) | `6.18.71-2-lts` | 1536 MiB | `Eco 360p` (640x360@15) / Eco | 28.3 s (cold `/data`) | 1542.5 MiB | 238 ms |
| Lite (`--lite`) | `7.3.11-arch1-2` | 1536 MiB | `Eco 360p` (640x360@15) / Eco | 19.7 s (warm `/data`) | 1544.5 MiB | 167 ms |
| General (`--general`) | `6.18.71-2-lts` | 2048 MiB | `Bal 540p` (960x540@30) / Balanced | 22.6 s (cold `/data`) | 2038.8 MiB | 198 ms |
| General (`--general`) | `6.18.71-2-lts` | 2048 MiB | `Bal 540p` (960x540@30) / Balanced | 19.1 s (warm `/data`) | 2013.6 MiB | 193 ms |
| General (`--general`) | `7.3.11-arch1-2` | 2048 MiB | `Bal 540p` (960x540@30) / Balanced | 20.7 s (warm `/data`) | 1785.7 MiB | 193 ms |

Process RSS includes resident guest RAM (do not add Guest RAM and RSS together). Lite saves roughly 240 to 495 MiB of resident RAM compared to General while running on the same 8 GiB host.

## Quick Start

### 1. Host Requirements

- Linux x86-64 with KVM enabled and user read/write access to `/dev/kvm`
- Recent stable Rust toolchain (edition 2024), GNU binutils, static glibc for the guest init
- SDL2 (`sdl2-compat` works on Arch), DejaVu Sans or Noto Sans font
- `e2fsprogs` (`mke2fs`) for creating the local Android image and per-edition persistent `/data` images
- A trusted packaged Arch Linux kernel at `/usr/lib/modules/<release>/vmlinuz` with matching `.ko.zst` modules

Build and inspect host readiness without starting a VM:

```sh
cargo build --release --locked
./target/release/featherdroid --system-info
```

### 2. Prepare the Local Android 12 Image (Once)

FeatherDroid ships no Android system images or third-party kernels. Export the pinned upstream [ReDroid](https://github.com/remote-android/redroid-doc) Android 12 (`12.0.0_64only-latest`) rootfs locally as an ext4 image (Docker is used strictly as a one-time image export tool, never at runtime):

```sh
./scripts/prepare-redroid12.sh target/android
```

The base `redroid12.img` is always opened read-only (`O_RDONLY | O_NOFOLLOW`). Temporary rootfs writes go to a disk-backed CoW overlay under `$XDG_CACHE_HOME/featherdroid` (capped at 512 MiB of dirty pages) and are discarded on exit.

### 3. Launch the Desktop Player & Game Launcher

```sh
kernel=/usr/lib/modules/6.18.71-2-lts/vmlinuz
image=target/android/redroid12.img

# Lite edition (1536 MiB, 2-game launcher, persistent lite-userdata.img)
./target/release/featherdroid --lite --persist --android "$kernel" "$image"

# General edition (2048 MiB, full app library, persistent general-userdata.img)
./target/release/featherdroid --general --persist --android "$kernel" "$image"
```

Install a local APK into your persistent edition storage and launch it once Android boots:

```sh
# Lite edition example (install Magic Chess: Go Go)
./target/release/featherdroid --lite --persist --android "$kernel" "$image" \
  --apk /path/to/magic-chess.apk --launch com.mobilechess.gp

# General edition example (higher resolution preset)
./target/release/featherdroid --general --persist --graphics hd --cpu-profile performance \
  --android "$kernel" "$image" --apk /path/to/app.apk
```

Optional desktop menu launchers are provided in [`packaging/featherdroid-general.desktop`](packaging/featherdroid-general.desktop) and [`packaging/featherdroid-lite.desktop`](packaging/featherdroid-lite.desktop) (edit `Exec=` paths before installing into `~/.local/share/applications`).

## Controls & Shortcuts

| Action | Control |
|---|---|
| Start / Stop Android VM | `Space` (stopped) / `Alt+S` (running) |
| Toggle App Library / Live Screen | `Alt+L` |
| Restart VM | `F5` |
| Switch General / Lite (when stopped) | `P` |
| Cycle Graphics preset (`Eco 360p`, `Bal 540p`, `HD 720p`, `720p 60`, when stopped) | `G` |
| Cycle CPU profile (`Eco`, `Balanced`, `Perf`, when stopped) | `U` |
| Fullscreen / Window | `F11` / `Esc` |
| Android Home / Back / Recents | `Alt+H`, `Alt+B`, `Alt+R` |
| Save live frame screenshot (`$XDG_CACHE_HOME/featherdroid/shots/`) | `Alt+C` |
| Keyboard navigation | `Tab`, `Shift+Tab`, `Up`/`Down` (Library), `Enter` |

## Architecture

- **Direct KVM VMM (`src/linux/`):** boots a trusted local x86-64 bzImage with a static Rust PID 1 guest bootstrap ([`guest/android.rs`](guest/android.rs)) and VirtIO-MMIO v2 devices (slot 0 rootfs CoW block, slot 1 framed `FDCH` VirtIO-Console for live display/touch/keyboard/app-RPC, optional slot 2 persistent ext4 `/data` block).
- **Persistent Per-Edition Storage (`src/linux/storage.rs`):** creates private `0o600` 2 GiB sparse ext4 images (`general-userdata.img` and `lite-userdata.img`) in `$XDG_DATA_HOME/featherdroid` (or `--data-dir DIR`), mounted directly on `/data` inside Android so installed APKs and app data persist across sessions without modifying `redroid12.img`.
- **In-Band APK & App RPC (`src/linux/channel.rs`, `src/linux/session.rs`):** lists installed apps, installs APKs up to 512 MiB via `/system/bin/cmd package install -r -S`, launches apps via `/system/bin/cmd activity start-activity` (with `/system/bin/sh /system/bin/monkey` fallback), force-stops or uninstalls packages, and queries live ARM64 native-bridge status, all over VirtIO-Console with zero host network listeners.
- **Resource & Graphics Managers (`src/resources.rs`, `src/graphics.rs`, `src/games.rs`):** enforces `/proc/meminfo` low-RAM guardrails before booting, applies unprivileged thread `nice` profiles (`Eco` +10, `Balanced` +4, `Perf` 0), detects host DRM GPUs (`/sys/class/drm/renderD*`), exposes resolution/FPS presets, and enforces Lite's 2-game policy.

## CLI Verification Modes

All headless diagnostics remain available for CI and local verification:

```sh
# Host readiness (no VM boot)
./target/release/featherdroid --system-info

# Full v1.0.0 persistence, app listing, native bridge, APK install, and launch check
./target/release/featherdroid --general --android-app-check "$kernel" "$image" --data-dir /tmp/fd-data --apk /path/to/app.apk

# Uninstall a package from persistent storage
./target/release/featherdroid --general --android-app-check "$kernel" "$image" --persist --uninstall com.example.app

# Headless live frame, touch input, and clean stop check
./target/release/featherdroid --lite --android-frame-check "$kernel" "$image" --screenshot frame.ppm

# Earlier milestone diagnostics
./target/release/featherdroid --lite --android-check "$kernel" "$image"
./target/release/featherdroid --lite --devices-check "$kernel"
./target/release/featherdroid --lite --linux-check "$kernel"
./target/release/featherdroid --lite --check
```

## Honest Scope & Known Limitations

- **ARM64 native bridge:** live inspection inside the pinned ReDroid 12 guest confirms `ro.dalvik.vm.native.bridge=libnb.so`, `ro.product.cpu.abilist=x86_64,arm64-v8a`, `/system/lib64/libndk_translation.so`, and `/system/lib64/arm64` are present and active. However, *Magic Chess: Go Go* and *Seven Knights Idle Adventure* APKs are proprietary and were not present on this host, so their real-world in-game FPS, Google/publisher logins, and anti-cheat compatibility are **not claimed** until you test your own APKs.
- **Graphics acceleration:** `--system-info` detects host DRM adapters (`i915`, `nvidia`, etc.), while Android guest rendering currently uses software EGL (`androidboot.redroid_gpu_mode=guest`) streamed over VirtIO-Console to the SDL2 window. Host virgl/Vulkan GPU passthrough is not implemented in v1.0.0.
- **Audio:** the pinned upstream ReDroid 12 image ships AOSP's stub `audio.primary.default.so` (no ALSA hardware audio output).
- **Trust boundary:** only boot trusted local kernels, ReDroid images, and APKs. Kernel/ext4/APK header checks validate format and prevent accidental overwrites, not cryptographic authentication against malicious inputs.

## Testing

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked

# Full hardware + Wayland + Android 12 suite (run sequentially on 8 GiB hosts)
FEATHERDROID_TEST_KERNEL="$kernel" FEATHERDROID_ANDROID_IMAGE="$image" \
  cargo test --release --locked -- --include-ignored --test-threads=1
```

## License

MIT License. See [LICENSE](LICENSE).

[Design](docs/superpowers/specs/2026-12-28-featherdroid-design.md) · [First boot](docs/superpowers/plans/2026-12-28-first-boot.md) · [Linux boot](docs/superpowers/plans/2026-12-28-linux-boot.md) · [Device checks](docs/superpowers/plans/2026-12-28-virtio.md) · [Android boot](docs/superpowers/plans/2026-12-28-android-boot.md) · [Android display](docs/superpowers/plans/2026-12-28-android-display.md) · [v1.0.0 release](docs/superpowers/plans/2026-12-28-v1-release.md)
