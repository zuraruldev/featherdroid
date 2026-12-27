# First interactive KVM boot Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Verify that FeatherDroid can start, interact with and stop its own guest in either profile.

**Architecture:** One Rust process owns a single KVM vCPU and guest RAM. A built-in x86 diagnostic runs until a frame is ready, then yields. The desktop and headless tests drive the same engine.

**Tech Stack:** Linux x86-64, rust-vmm KVM bindings, GNU binutils, SDL2, system font.

**Spec:** [Approved design](../specs/2026-12-28-featherdroid-design.md)

## Global Constraints

No Waydroid, external emulator, network, disk, untrusted guest binaries or privilege changes. Guest address space, viewport and presentation caps: General 64 MiB, 640×360, 60 Hz; Lite 16 MiB, 480×270, 30 Hz. Test budgets only.

## Review Focus

- No KVM: return an actionable error, not a successful mock.
- Malformed geometry: reject overflow and out-of-RAM frames.
- Letterbox clicks: no guest input.
- Holding a key at an edge: no wrapping or out-of-bounds writes.
- Restart after a click: clean VM, centered marker and no stale memory.

## Task 1: Controller and guest

- [x] In `tests/boot.rs` and `src/lib.rs`, test profile geometry, viewport edges, memory checks, and both live guest runs. `cargo test` should fail before the engine exists.
- [x] Implement `Profile`, `Input` and `Viewport` in `src/lib.rs`. Build `guest/diagnostic.S` with `build.rs`. Implement `Machine::boot(Profile)` and `Machine::send(Input)` in `src/machine.rs` with checked bounds, explicit exit validation and scoped guest RAM.
- [x] Run `cargo test` and `cargo test --test boot -- --ignored`. Check marker pixel changes and reversibility, clamping, clicks, cold restart, and KVM errors.

## Task 2: Native player and verification

- [x] In `src/main.rs` and `src/player.rs`, test launch arguments, toolbar and keyboard actions before wiring them up. Run `cargo test` to see the missing behavior.
- [x] Build the SDL2 player with labels, allocated memory, process RSS, powered-off profile switch, guest texture, event-driven presentation, stop, restart and fullscreen. Provide `--lite` and `--general` and a noninteractive `--check` probe.
- [x] Verify both profiles in the desktop event loop and headless probe. Check missing-display diagnostics. Run `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, debug and release tests and LLVM coverage. Document prerequisites, controls, evidence and limitations in `README.md`. Review before any publication.
