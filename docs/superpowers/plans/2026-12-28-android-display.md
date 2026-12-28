# Android 12 interactive display, input, and lifecycle plan (v0.5.0)

**Goal:** Display live Android 12 frames from FeatherDroid's KVM engine inside the native SDL2 desktop player, forward mouse touch/drag and keyboard/navigation input back into Android, and replace the one-shot CLI thread model with an interruptible, cleanly joinable VM session for interactive use. Keep all v0.1–v0.4 diagnostic, Linux, VirtIO, and headless Android checks intact.

**Design Read (antislop DURING):** Reading this as a native Linux Android 12 emulator player for desktop users on 8 GiB laptops, in a quiet slate-and-mint hardware-instrument visual language, dial `ENERGY 1 / RHYTHM 2 / MOTION 1`.

**Architecture:**
- **Guest-to-host transport:** Standard VirtIO-Console (`VIRTIO_ID_CONSOLE = 3`) over VirtIO-MMIO slot 1 (`0xd000_1000`, IRQ 10, built into Arch Linux kernels via `CONFIG_VIRTIO_CONSOLE=y`), paired with VirtIO-Block on slot 0 (`0xd000_0000`, IRQ 5). Carries a strictly bounded framed binary channel (`FDCH` magic, 8 MiB payload cap) for status, RGBA8888 frames, touch/key/nav events, and future command RPCs.
- **Android display & input:** Guest bootstrap enables ReDroid stream mode (`androidboot.use_redroid_stream=1`) and loads guest `uinput.ko.zst`. A forked guest stream agent reads composed memfd buffers directly from `/ipc/hwcomposer.sock` (`ACK` protocol) and injects Linux evdev touch/key events via the `uinput` descriptor supplied by `/ipc/uinputd.sock`.
- **Interruptible VM lifecycle:** `AndroidSession` tracks a stop flag and vCPU thread ID, interrupts `KVM_RUN` with `SIGUSR1` (installed without `SA_RESTART`) for instant input delivery and shutdown, uses a 512 MiB-capped disk-backed CoW overlay when a cache directory is available, and always joins the KVM worker thread on Stop, Restart, or window Close.
- **Desktop player & CLI:** Add `--android KERNEL ROOTFS` for interactive desktop Android and `--android-frame-check KERNEL ROOTFS [--screenshot NEW_PATH]` for headless verification of real rendered frames, touch/nav input, and clean teardown. Add Home, Back, and Recents controls in Android mode alongside Start/Stop, Restart, Profile switch, and Fullscreen.

**Tasks:**
- [x] Write unit tests and implement the framed binary channel (`src/linux/channel.rs`), VirtIO-Console queue handler (`src/linux/devices/console.rs`), and SDL2-to-evdev keymap (`src/keymap.rs`).
- [x] Extend `transport.rs`, `backing.rs`, `archive.rs`, `devices/mod.rs`, and `guest/android.rs` for VirtIO-Console, disk-backed overlay, `uinput`, and `/ipc/hwcomposer.sock` + `/ipc/uinputd.sock` streaming.
- [x] Build interruptible `AndroidSession` (`src/linux/session.rs`) and wire `--android` + `--android-frame-check` into `src/player.rs`, `src/display.rs`, `src/text.rs`, and `src/main.rs`.
- [x] Verify live Android 12 frames, touch/nav input, clean Stop/Restart/Close teardown, and real Wayland screenshots in both Lite and General profiles; pass fmt, clippy, >= 80% coverage, antislop Delivery Gate, and independent reviews before tagging and pushing v0.5.0.
