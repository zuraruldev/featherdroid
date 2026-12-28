# FeatherDroid

<img src="packaging/featherdroid.png" width="96" height="96" alt="FeatherDroid app icon">

FeatherDroid 1.1 runs an Android 12 guest on Linux x86-64 with a Rust KVM monitor and a native SDL2 window. It does not require Waydroid, QEMU or a privileged container. Both editions share a binary but use separate data disks when persistence is enabled.

| Edition | Default display | Guest RAM | Launcher |
|---|---|---:|---|
| Lite | 960 × 540, 30 fps cap | 1536 MiB | Magic Chess: Go Go and Seven Knights Idle Adventure |
| General | 1280 × 720, 30 fps cap | 2048 MiB | User apps and selected system apps |

Android frames use linear filtering when resized. Use `--graphics eco` for 640 × 360 at 15 fps, or `--graphics hd` for 720p in Lite. These are presentation caps, not measured game speeds. Android still uses software EGL. The memory reading includes resident guest pages, so do not add RSS to the guest RAM figure.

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

For Android internet access, install `passt` from your distribution (on Arch: `sudo pacman -S passt`). The desktop automatically uses `/usr/bin/passt` or a private installation at `~/.local/lib/featherdroid/passt`. With neither installed, the player remains offline. Add `--offline` to disable networking. No root permissions are needed at runtime.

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

# Lite edition (persistent lite-userdata.img)
./target/release/featherdroid --lite --persist --android "$kernel" "$image"

# General edition (persistent general-userdata.img)
./target/release/featherdroid --general --persist --android "$kernel" "$image"
```

Press **Start** to boot Android. For menu shortcuts, run `./scripts/install-desktop.sh` from the project root after the release build. This needs `desktop-file-utils` and copies the root image to your XDG data directory only if absent. It leaves existing user data alone. Then run `featherdroid --lite --player` or `featherdroid --general --player` with `~/.local/bin` on your PATH. `--player` uses the running Arch kernel and persistent data. After updating the kernel, reboot first.

### Install games without a Play Store inside the VM

This ReDroid build does **not** include licensed Google Mobile Services. Installing a Play Store APK alone will not supply those services or certify a virtual device. Use publisher-provided APKs or, where permitted, copy your own installation from an authorized Android phone. Do not install random repacks or enter credentials into unofficial Play Store installers.

1. On the phone, install [Magic Chess: Go Go](https://play.google.com/store/apps/details?id=com.mobilechess.gp) or [Seven Knights Idle Adventure](https://play.google.com/store/apps/details?id=com.netmarble.skiagb) from Google Play.
2. Install `android-tools` on the Linux laptop, enable USB debugging on the phone, connect it by USB, and accept the authorization prompt on the phone. The script uses one authorized USB device and copies only the app APKs, not account data, saves, OBB files or downloaded assets. Turn off USB debugging afterwards.
3. Pick one package below. The destination must be new. Use **Start** in FeatherDroid to finish installing.

```sh
package=com.mobilechess.gp  # or com.netmarble.skiagb
folder="$HOME/Downloads/$package"
./scripts/import-game.sh "$package" "$folder"
featherdroid --lite --player --apk "$folder" --launch "$package"
```

Alternatively, drop an APK or a directory with `base.apk` and matching splits on the window. **Install APK** (`Alt+I`) opens a single-file picker via KDialog or Zenity. When Android is off, the install is queued for the next Start. With explicit `--android`, include `--persist` to keep the installation. APKs must be from one release, signed by the same publisher, and compatible with the guest's ABI. The size limits are 512 MiB per APK, 64 parts, 1536 MiB combined and available space on the 2 GiB data disk. Store-dependent games may still require Google services, Play Integrity or other features this guest does not have. Neither game has been verified in play.

### Check the network

```sh
./target/release/featherdroid --lite --android-net-check "$kernel" "$image"
```

Only the desktop and `--android-net-check` attach a network adapter. Other diagnostic modes remain isolated. The check asks Android to resolve `connectivitycheck.gstatic.com` and fetch `/generate_204` over HTTP. A successful 204 confirms DNS and outbound TCP, not Google sign-in or game compatibility. Ethernet uses a private socket to a supervised `passt` process, IPv4 and the host resolver. Inbound forwarding and gateway-to-host-loopback mapping are disabled. Like any other networked app, a guest can access destinations reachable from your laptop, including the local network. Only use trusted inputs.

## Controls & Shortcuts

| Action | Control |
|---|---|
| Start / Stop Android VM | `Space` (stopped) / `Alt+S` (running) |
| Toggle App Library / Live Screen | `Alt+L` |
| Install single APK (file picker) | `Alt+I` (or drag-and-drop APK / split folder) |
| Refresh App Library / Stop running app | `F6` / `Alt+X` |
| Restart VM | `F5` |
| Switch General / Lite (when stopped) | `P` |
| Cycle Graphics preset (`Eco 360p`, `Balanced 540p`, `HD 720p`, `720p 60`, when stopped) | `G` |
| Cycle CPU profile (`Eco`, `Balanced`, `Perf`, when stopped) | `U` |
| Fullscreen / Window | `F11` / `Esc` |
| Android Home / Back / Recents | `Alt+H`, `Alt+B`, `Alt+R` |
| Save live frame screenshot (`$XDG_CACHE_HOME/featherdroid/shots/`) | `Alt+C` |
| Keyboard navigation | `Tab`, `Shift+Tab`, `Up`/`Down` (Library), `Enter` |

## Architecture

- **Direct KVM VMM (`src/linux/`):** boots a trusted local x86-64 bzImage with a static Rust PID 1 guest bootstrap ([`guest/android.rs`](guest/android.rs)) and VirtIO-MMIO v2 devices (slot 0 rootfs CoW block, slot 1 framed `FDCH` VirtIO-Console for live display/touch/keyboard/app-RPC, optional persistent ext4 `/data` block, and optional VirtIO-Net paired with a supervised rootless `passt` process via an anonymous socket pair).
- **Persistent Per-Edition Storage (`src/linux/storage.rs`):** creates private `0o600` 2 GiB sparse ext4 images (`general-userdata.img` and `lite-userdata.img`) in `$XDG_DATA_HOME/featherdroid` (or `--data-dir DIR`), mounted directly on `/data` inside Android so installed APKs and app data persist across sessions without modifying `redroid12.img`.
- **In-Band APK & App RPC (`src/linux/channel.rs`, `src/linux/session.rs`):** lists installed apps, installs APKs up to 512 MiB per file using Android package install sessions, launches apps via `/system/bin/cmd activity start-activity` (with `/system/bin/sh /system/bin/monkey` fallback), force-stops or uninstalls packages, and queries live ARM64 native-bridge status, all over VirtIO-Console with zero host network listeners.
- **Resource & Graphics Managers (`src/resources.rs`, `src/graphics.rs`, `src/games.rs`):** enforces `/proc/meminfo` low-RAM guardrails before booting, applies unprivileged thread `nice` profiles (`Eco` +10, `Balanced` +4, `Perf` 0), detects host DRM GPUs (`/sys/class/drm/renderD*`), exposes resolution/FPS presets, and enforces Lite's 2-game policy.

## CLI Verification Modes

All headless diagnostics remain available for CI and local verification:

```sh
# Host readiness (no VM boot)
./target/release/featherdroid --system-info

# Offline persistence, app listing, native bridge, APK install, and launch check
./target/release/featherdroid --general --android-app-check "$kernel" "$image" --persist --apk /path/to/app.apk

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

## Measured Laptop Baseline (v1.1.0)

Measured on Arch Linux x86-64 (Intel Core i5-1135G7, 7625 MiB usable RAM, kernel `6.18.71-2-lts`, read-only `redroid12.img` + persistent `/data`, software EGL):

| Edition | Display | Cold Boot | Warm Boot | Clean Stop | Peak Host RSS |
|---|---|---:|---:|---:|---:|
| Lite (`1536 MiB`, `CPU Eco`) | `960 × 540 @ 30 cap` | `21.8 s` | `17.0 s` | `360–381 ms` | `1548 MiB` |
| General (`2048 MiB`, `CPU Balanced`) | `1280 × 720 @ 30 cap` | `21.4 s` | `19.0 s` | `321–635 ms` | `2048 MiB` |

`--android-net-check` passed (`HTTP 204`, `VALIDATED`) on both `6.18.71-2-lts` and `7.3.11-arch1-2`. These figures measure AOSP boot, idle, and APK installation overhead, not gameplay FPS in third-party titles.

## Honest Scope & Known Limitations

- **ARM64 native bridge:** live inspection inside the pinned ReDroid 12 guest confirms `ro.dalvik.vm.native.bridge=libnb.so`, `ro.product.cpu.abilist=x86_64,arm64-v8a`, `/system/lib64/libndk_translation.so`, and `/system/lib64/arm64` are configured or present (not proof of ARM execution). However, *Magic Chess: Go Go* and *Seven Knights Idle Adventure* APKs are proprietary and were not present on this host, so their real-world in-game FPS, Google/publisher logins, and anti-cheat compatibility are **not claimed** until you test your own APKs.
- **Graphics acceleration:** `--system-info` detects host DRM adapters (`i915`, `nvidia`, etc.), while Android guest rendering currently uses software EGL (`androidboot.redroid_gpu_mode=guest`) streamed over VirtIO-Console to the SDL2 window. Host virgl/Vulkan GPU passthrough is not implemented in v1.1.0.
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

Use a fresh private directory for `--data-dir`. `--android-net-check` is a separate opt-in live test, not a network request made by the ordinary unit suite.

## License

MIT License. See [LICENSE](LICENSE).

[Design](docs/superpowers/specs/2026-12-28-featherdroid-design.md) · [First boot](docs/superpowers/plans/2026-12-28-first-boot.md) · [Linux boot](docs/superpowers/plans/2026-12-28-linux-boot.md) · [Device checks](docs/superpowers/plans/2026-12-28-virtio.md) · [Android boot](docs/superpowers/plans/2026-12-28-android-boot.md) · [Android display](docs/superpowers/plans/2026-12-28-android-display.md) · [v1.0.0 release](docs/superpowers/plans/2026-12-28-v1-release.md) · [Connected player (v1.1.0)](docs/superpowers/plans/2026-12-28-connected-player.md)
