<div align="center">

<img src="packaging/featherdroid.png" width="128" height="128" alt="FeatherDroid app icon">

# FeatherDroid

Lightweight Android 12 player for Linux x86-64 built from scratch in Rust with a direct KVM monitor and native SDL2 window.

[![Version v1.1.0](https://img.shields.io/badge/VERSION-V1.1.0-0F7A65?style=for-the-badge&labelColor=2E3440)](https://github.com/zuraruldev/featherdroid/tree/v1.1.0)
[![License MIT](https://img.shields.io/badge/LICENSE-MIT-163843?style=for-the-badge&labelColor=2E3440)](LICENSE)
[![Built with Rust 2024](https://img.shields.io/badge/RUST-2024-2B415C?style=for-the-badge&labelColor=2E3440)](Cargo.toml)
[![Status Paused](https://img.shields.io/badge/STATUS-PAUSED-8A3B1E?style=for-the-badge&labelColor=2E3440)](#project-status)

<br>

<img src="packaging/preview.png" width="1000" height="318" alt="FeatherDroid running Android 12 on the left and the Lite Game Library on the right">

</div>

---

Most Linux Android setups rely on Waydroid, QEMU, or privileged system containers. FeatherDroid boots an unprivileged Android 12 guest directly on `/dev/kvm` from a single Rust binary, with a static Rust PID 1 guest agent, linear-filtered SDL2 display, rootless outbound networking via `passt`, and per-edition persistent `/data` storage.

> [!NOTE]
> **Project status:** Development is currently paused at `v1.1.0` until a hardware upgrade allows GPU passthrough and heavier game testing. The codebase, release tag, and verification suite are preserved here as a working baseline.

## Two Editions, One Binary

Both editions share the same executable while keeping separate 2 GiB sparse ext4 `/data` disks (`lite-userdata.img` and `general-userdata.img`) when persistence is enabled.

| Edition | Default Display | Guest RAM | CPU Profile | Launcher Scope |
|---|---|---:|---|---|
| **Lite** (`--lite`) | `960 × 540` @ `30 fps` cap | `1536 MiB` | `Eco` (`nice +10`) | *Magic Chess: Go Go* and *Seven Knights Idle Adventure* (one active at a time) |
| **General** (`--general`) | `1280 × 720` @ `30 fps` cap | `2048 MiB` | `Balanced` (`nice +4`) | Installed user apps and selected system apps |

Android frames use linear filtering when scaled. Press `G` while stopped (or pass `--graphics eco` / `--graphics hd`) to switch presets, including `Eco` (`640 × 360` @ `15 fps` cap). Frame rates are presentation caps, not measured game speeds.

## Architecture

```mermaid
flowchart LR
    UI["SDL2 Desktop Player\nLinear Display · Touch · Library"]
    VMM["Rust KVM VMM\nsrc/linux/"]
    PASST["Rootless passt\nAnonymous Unix Socket"]
    DISK["Read-only redroid12.img\n+ 512 MiB CoW Overlay"]
    DATA["Per-Edition /data\n2 GiB Sparse ext4"]
    GUEST["Android 12 Guest\nStatic Rust PID 1"]

    UI <-->|"FDCH Frames · Input · App RPC"| VMM
    VMM <-->|"VirtIO-Block (slot 0)"| DISK
    VMM <-->|"VirtIO-Block (optional /data)"| DATA
    VMM <-->|"VirtIO-Net (outbound IPv4)"| PASST
    VMM <-->|"VirtIO-MMIO v2"| GUEST
```

- **Direct KVM VMM (`src/linux/`):** boots a trusted local x86-64 Arch bzImage with a static Rust PID 1 bootstrap ([`guest/android.rs`](guest/android.rs)) and VirtIO-MMIO v2 devices (rootfs CoW block, framed `FDCH` VirtIO-Console, optional persistent `/data` block, and optional VirtIO-Net).
- **Rootless Networking (`src/linux/devices/network.rs`, `guest/ethernet.rs`):** pairs VirtIO-Net with a supervised unprivileged `passt` process over an anonymous socket pair (`--no-map-gw`, `-t none`, `-u none`, `--no-dhcp`, `--dns-forward 10.0.2.3`). Zero host listening ports and no root privileges at runtime.
- **In-Band Split-APK & App RPC (`src/linux/apk.rs`, `guest/apk.rs`):** installs single APKs or split-APK directories (`base.apk` + splits, up to 64 parts / 512 MiB per file / 1536 MiB total) through Android `cmd package install-create/write/commit` sessions over VirtIO-Console, with unlinked staging files and automatic `install-abandon` on failure.
- **Resource & Graphics Guardrails (`src/resources.rs`, `src/graphics.rs`, `src/games.rs`):** checks `/proc/meminfo` headroom before booting, applies unprivileged thread `nice` profiles, detects host DRM GPUs (`/sys/class/drm/renderD*`), and enforces Lite's single-active-game policy.

## Quick Start

### 1. Host Requirements

- Linux x86-64 with KVM enabled and user read/write access to `/dev/kvm`
- Recent stable Rust toolchain (edition 2024), GNU binutils, and static glibc for the guest init
- SDL2 (`sdl2-compat` works on Arch), DejaVu Sans or Noto Sans font, and `e2fsprogs` (`mke2fs`)
- A trusted packaged Arch Linux kernel at `/usr/lib/modules/<release>/vmlinuz` with matching `.ko.zst` modules
- Optional: `passt` (`sudo pacman -S passt` or a private copy at `~/.local/lib/featherdroid/passt`) for guest internet; without it, Android stays offline (add `--offline` to force offline mode)

```sh
cargo build --release --locked
./target/release/featherdroid --system-info
```

### 2. Prepare the Local Android 12 Image (Once)

FeatherDroid ships no Android system images or third-party kernels. Export the pinned upstream [ReDroid](https://github.com/remote-android/redroid-doc) Android 12 (`12.0.0_64only-latest`) rootfs locally as a read-only ext4 image (Docker is used strictly for this one-time export, never at runtime):

```sh
./scripts/prepare-redroid12.sh target/android
```

### 3. Install Menu Shortcuts & Launch

```sh
./scripts/install-desktop.sh
featherdroid --lite --player      # or --general --player
```

`install-desktop.sh` requires `desktop-file-utils`, copies the binary to `~/.local/bin/featherdroid`, installs the icon and `.desktop` entries, and copies `redroid12.img` into `$XDG_DATA_HOME/featherdroid` only if absent (preserving existing user data). To run directly from the build tree instead:

```sh
kernel=/usr/lib/modules/$(uname -r)/vmlinuz
./target/release/featherdroid --lite --persist --android "$kernel" target/android/redroid12.img
```

## Installing Games Without Play Store

This ReDroid 12 build does **not** include licensed Google Mobile Services (GMS). Installing a Play Store APK alone will not supply Google services or Play Integrity. Use publisher-provided APKs or, where permitted, import your own installation from an authorized Android phone you own. Avoid unofficial Play Store installers and untrusted repacks.

1. Install [Magic Chess: Go Go](https://play.google.com/store/apps/details?id=com.mobilechess.gp) or [Seven Knights Idle Adventure](https://play.google.com/store/apps/details?id=com.netmarble.skiagb) from Google Play on your phone.
2. Install `android-tools` (`adb`), enable USB debugging on the phone, connect via USB, and approve the authorization prompt. The import script copies only the app APKs (no account data, saves, or OBB files). Turn off USB debugging afterwards.
3. Import and launch:

```sh
package=com.mobilechess.gp  # or com.netmarble.skiagb
folder="$HOME/Downloads/$package"
./scripts/import-game.sh "$package" "$folder"
featherdroid --lite --player --apk "$folder" --launch "$package"
```

You can also drag-and-drop an `.apk` or a folder containing `base.apk` and its splits onto the FeatherDroid window, or click **Install APK** (`Alt+I`) to open a single-file picker via KDialog or Zenity.

## Controls & Shortcuts

| Action | Shortcut |
|---|---|
| Start / Stop Android VM | `Space` (stopped) / `Alt+S` (running) |
| Toggle App Library / Live Screen | `Alt+L` |
| Install single APK (file picker) | `Alt+I` (or drag-and-drop APK / split folder) |
| Refresh App Library / Stop running app | `F6` / `Alt+X` |
| Restart VM | `F5` |
| Switch General / Lite (when stopped) | `P` |
| Cycle Graphics preset (`Eco 360p`, `Balanced 540p`, `HD 720p`, `720p 60`) | `G` |
| Cycle CPU profile (`Eco`, `Balanced`, `Perf`) | `U` |
| Fullscreen / Window | `F11` / `Esc` |
| Android Home / Back / Recents | `Alt+H` / `Alt+B` / `Alt+R` |
| Save live frame screenshot (`$XDG_CACHE_HOME/featherdroid/shots/`) | `Alt+C` |
| Keyboard navigation | `Tab`, `Shift+Tab`, `Up` / `Down`, `Enter` |

## Measured Laptop Baseline (v1.1.0)

Measured on Arch Linux x86-64 (Intel Core i5-1135G7, `7625 MiB` usable RAM, kernel `6.18.71-2-lts`, read-only `redroid12.img` + persistent `/data`, software EGL). Host RSS includes resident guest RAM pages (do not add them together).

| Edition | Display Preset | Cold Boot | Warm Boot | Clean Stop | Peak Host RSS |
|---|---|---:|---:|---:|---:|
| **Lite** (`1536 MiB`, `CPU Eco`) | `960 × 540` @ `30` cap | `21.8 s` | `17.0 s` | `360–381 ms` | `1548 MiB` |
| **General** (`2048 MiB`, `CPU Balanced`) | `1280 × 720` @ `30` cap | `21.4 s` | `19.0 s` | `321–635 ms` | `2048 MiB` |

- `--android-net-check` passed (`HTTP 204`, `VALIDATED`) on both `6.18.71-2-lts` and `7.3.11-arch1-2`.
- Instrumented test line coverage at `v1.1.0`: `86.29%` (`5,084 / 5,892` lines).
- These numbers measure AOSP boot, idle, and APK installation overhead, not in-game FPS for third-party titles.

<details>
<summary><strong>CLI Verification &amp; Headless Diagnostics</strong></summary>

```sh
kernel=/usr/lib/modules/$(uname -r)/vmlinuz
image=target/android/redroid12.img

# Host readiness (no VM boot)
./target/release/featherdroid --system-info

# Explicit opt-in outbound DNS + HTTP 204 check
./target/release/featherdroid --lite --android-net-check "$kernel" "$image"

# Offline persistence, app listing, native bridge, APK install, and launch check
./target/release/featherdroid --general --android-app-check "$kernel" "$image" --persist --apk /path/to/app.apk

# Uninstall a package from persistent storage
./target/release/featherdroid --general --android-app-check "$kernel" "$image" --persist --uninstall com.example.app

# Headless live frame, touch input, and clean stop check
./target/release/featherdroid --lite --android-frame-check "$kernel" "$image" --screenshot frame.ppm

# Earlier milestone probes (all offline)
./target/release/featherdroid --lite --android-check "$kernel" "$image"
./target/release/featherdroid --lite --devices-check "$kernel"
./target/release/featherdroid --lite --linux-check "$kernel"
./target/release/featherdroid --lite --check
```

```sh
# Unit + clippy + format checks
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked

# Full hardware + Wayland + Android 12 suite (run sequentially on 8 GiB hosts)
FEATHERDROID_TEST_KERNEL="$kernel" FEATHERDROID_ANDROID_IMAGE="$image" \
  cargo test --release --locked -- --include-ignored --test-threads=1
```

</details>

## Honest Scope & Known Limitations

- **Graphics acceleration:** `--system-info` detects host DRM adapters (`i915`, `nvidia`, etc.), while Android guest rendering uses software EGL (`androidboot.redroid_gpu_mode=guest`) streamed over VirtIO-Console. Host virgl/Vulkan GPU passthrough is not implemented in `v1.1.0`.
- **ARM64 games & Google services:** live guest inspection confirms `ro.dalvik.vm.native.bridge=libnb.so`, `ro.product.cpu.abilist=x86_64,arm64-v8a`, `/system/lib64/libndk_translation.so`, and `/system/lib64/arm64` are present, but neither *Magic Chess: Go Go* nor *Seven Knights Idle Adventure* has been tested in gameplay. Titles requiring GMS, Play Integrity, or kernel anti-cheat may not work.
- **Audio:** the pinned upstream ReDroid 12 image ships AOSP's stub `audio.primary.default.so` (no ALSA hardware audio output).
- **Network & trust boundary:** only desktop modes and `--android-net-check` attach `passt`; all other checks stay offline. Like any networked app, a connected guest can reach destinations accessible from your user session (including LAN) unless `--offline` is passed. Only boot trusted local kernels, images, and APKs.

## Project Status

Paused at `v1.1.0` until a hardware upgrade. Planned future work when resumed: host GPU passthrough (virgl/Vulkan), audio output, and live testing of target games once hardware headroom allows.

## License

MIT License. See [LICENSE](LICENSE).

---

<div align="center">

[Design](docs/superpowers/specs/2026-12-28-featherdroid-design.md) · [First boot](docs/superpowers/plans/2026-12-28-first-boot.md) · [Linux boot](docs/superpowers/plans/2026-12-28-linux-boot.md) · [VirtIO devices](docs/superpowers/plans/2026-12-28-virtio.md) · [Android boot](docs/superpowers/plans/2026-12-28-android-boot.md) · [Android display](docs/superpowers/plans/2026-12-28-android-display.md) · [v1.0.0 release](docs/superpowers/plans/2026-12-28-v1-release.md) · [Connected player (v1.1.0)](docs/superpowers/plans/2026-12-28-connected-player.md)

</div>
