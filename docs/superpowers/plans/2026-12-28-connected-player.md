# Connected player implementation plan

**Goal:** Make Android legible at laptop scale, provide outbound guest internet and let the owner install their own game without bundling Google software.

**Architecture:** Keep the standalone Rust/KVM guest and SDL window. Attach VirtIO Ethernet to a private socket connected to a supervised, unprivileged passt helper. Keep the local device probe isolated. Send split packages through Android package sessions rather than merging or resigning them.

**Tech stack:** Rust, SDL2, VirtIO-MMIO, passt, Android 12 Package Manager. **Spec:** Follow the existing first-boot design and the request for medium graphics, FeatherDroid artwork and access to games.

## Tasks
- [x] Assert Lite 960x540 and General 1280x720 at 30 fps. Use linear resampling, a legible launcher with branded icon, and local install controls. Keep Eco and diagnostics.
- [x] Verify bounds on Ethernet framing; wire the adapter, package drivers and helper lifecycle. Report Android DNS and TCP readiness separately from mere device presence.
- [x] Accept matching base and split APKs from an authorized device; abandon partial installs and preserve package signatures. Never fetch Google binaries or credentials.
- [x] Check formatting, tests, screenshots, guest networking and release hygiene. Document permissions, dependencies and untested game compatibility.

## Risks
Protect existing data, keep shutdown interruptible, avoid exposing host listeners, avoid claiming Play certification or GPU acceleration, and do not promise performance based on a frame cap.
