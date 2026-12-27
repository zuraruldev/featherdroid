# FeatherDroid: first interactive guest

Build a Linux desktop player in Rust that controls KVM directly. Start on the owner's x86-64 Arch Linux laptop with 8 GB RAM and Wayland. No Waydroid, external emulator process, or bundled Android distribution. Use Rust bindings for Linux and window APIs rather than reimplementing those libraries.

## First boot

Start one VM with one virtual CPU and a small x86 diagnostic program assembled from source. It draws a test pattern and a movable marker into its own framebuffer. Arrow keys and clicks inside the viewport move the marker. The guest computes and draws the changes. The Rust host presents the pixels, preserves aspect ratio, and ignores clicks outside the picture. Support stopping, restarting, toggling fullscreen, and closing the player without leaving a running VM. Surface failures instead of silently substituting a simulated guest.

This guest proves the independent VM, screen and input path. It is not Android, and the simple test devices are not Android drivers. Do not run arbitrary guest images or require elevated privileges. The first VM has no network or disk. Bound memory accesses, synchronize reads with vCPU exits, reject unexpected exits, and make shutdown interruptible. Block while idle rather than repeatedly polling the CPU.

## General and Lite

Provide two launch profiles backed by the same Rust engine. Allow switching only when powered off. General is for a future app library. Lite is for Magic Chess: Go Go and Seven Knights Idle Adventure, one at a time. Neither game is installed or playable in this milestone. Use an original native window with a large guest viewport and compact side controls, without a browser runtime or copied branding.

My initial diagnostic budgets are 64 MiB guest address space and 640×360 at up to 60 presentations/s for General; 16 MiB and 480×270 at up to 30 presentations/s for Lite. These are test settings, not Android requirements, guaranteed memory savings, or in-game frame rates. Show allocated guest memory separately from measured process RSS. Avoid hidden background instances and release the VM's memory on stop.

## Verification

- Unit tests cover profiles, coordinate mapping, invalid input, bounds and lifecycle errors.
- On KVM, boot both profiles headlessly. Verify guest-written pixels, inject a key and a pointer event, verify corresponding pixel changes, then stop and restart. Missing KVM must return an explicit unavailable result, never a simulated pass.
- Check window behavior under a real or test display. Verify formatting, lint, tests and coverage and report any untested path. Compare RSS separately from configured maximum memory. No speed or savings claim without measurements.

## Alternatives and next milestones

Waydroid would share the host kernel and likely reach games sooner. A hybrid would maintain two engines. The owner chose independent KVM first for control of the runtime, accepting a longer path to Android and possible extra RAM cost.

Next: boot a Linux kernel and initramfs, implement compatible storage, graphics and input devices, then boot a legally sourced x86-64 Android image. Audio, networking, graphics acceleration and game compatibility are separate milestones. Add CPU scheduling profiles, hardware acceleration detection, resolution and game FPS controls where supported. Lite should ultimately start only the selected game and shut down its VM on exit. Verify each game's CPU architecture, login and rendering before making performance claims. Neither game is guaranteed to accept a virtual device.
