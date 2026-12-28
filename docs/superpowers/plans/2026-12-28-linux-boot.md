# Linux boot Implementation Plan

**Goal:** Boot a local x86-64 Linux bzImage using KVM and demonstrate that a bundled initramfs reaches userspace. Remain independent of Waydroid and QEMU.

**Architecture:** A headless `--linux-check PATH` boot probe runs alongside the existing desktop diagnostic. The kernel boots on one KVM vCPU with a virtual interrupt controller, timer, and serial console. The initramfs contains a small static executable that verifies its own PID and writes a line to the guest console. The host reports success only on that line and then drops the VM. No guest disk, host initramfs, network or Android image.

**Tech stack:** Rust, rust-vmm Linux loader, guest memory and UART, GNU assembler/linker, newc archive.

**Spec:** [Next milestones in the player design](../specs/2026-12-28-featherdroid-design.md#alternatives-and-next-milestones)

## Global constraints

Use only explicitly supplied, trusted local kernel images. Do not include kernels in Git. Keep the desktop diagnostic available. Use separate Linux guest address-space budgets: 256 MiB Lite and 512 MiB General. Bound output and wall time, including a stalled vCPU. Do not interpret address space as resident memory.

## Review focus

Reject invalid or truncated images before running. Keep kernel, command line and initramfs disjoint. Do not accept a banner or echoed command as proof. Do not pass terminal controls through from guest output. Preserve the no-display diagnostic checks.

## Tasks

- [x] Write `tests/linux_boot.rs` to check missing/invalid input and live PID 1 confirmation in both profiles. See failures before adding the new command.
- [x] Build `guest/init.S` from `build.rs` with an executable `/init` in a newc archive. Test the archive and loader in `src/linux/`.
- [x] Add `--linux-check PATH` to `src/main.rs`, then implement one-shot Linux loading, KVM execution, COM1 capture and timeout handling in `src/linux/`. Test serial errors, output limits and marker matching.
- [x] Run formatting, lint, debug and release tests, instrumented coverage and native boots with two local kernel versions. Document behavior and limitations in the README.
- [x] Independently review the diff, tag the verified version and push main and the version tag together. Confirm both remote commit IDs.
