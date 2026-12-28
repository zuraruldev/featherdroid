# Android 12 headless boot design and implementation plan

**Goal:** Boot the upstream ReDroid Android 12 amd64 userspace with FeatherDroid's KVM engine. Confirm that the Android framework responds, not just that the kernel or init started. Keep both existing Linux checks and the desktop diagnostic intact.

**Approaches:** The selected ReDroid root filesystem includes a headless software renderer. A stock SDK or Cuttlefish build expects different virtual hardware. Docker is used to fetch and export image data only; never start a privileged host container. No Waydroid, QEMU, host mounts of the image, guest internet, ADB listener on the host, APKs or GUI integration.

**Architecture:** A separate `--android-check KERNEL ROOTFS` command accepts a trusted packaged Arch kernel and local ext4 image. Use the existing VirtIO block transport with a private disposable writable layer or copy to keep the input unchanged. Start the image's own Android init inside KVM. Use a guest observer to check Android properties and a live package-manager query over Binder, reporting through serial. No root or host networking changes. Keep downloads and prepared images out of version control.

**Review focus:** Bad images and unsupported kernels must fail, never falling back to another mode. Bound guest resources and time. Treat serial output as untrusted. A kernel banner, Linux PID 1 marker or Android process name is insufficient. Test both profiles separately and report the memory needed, without inferring game performance.

- [x] Test argument handling, image protection, capacity limits, and serial success/failure detection before implementation.
- [x] Extend the block device and kernel-specific archive handling under `src/linux/`; add a separate Rust guest bootstrap and timeout. Keep memory bounded on an 8 GB laptop.
- [x] Boot both profiles. Require a real Android 12 release property, `sys.boot_completed=1` and a successful package-manager response from the guest. Verify the base image remains unchanged.
- [x] Run regressions, formatting, lint, coverage and independent review. Document prerequisites and limitations. Publish only when the live Android gate passes. Otherwise keep the work local and report the blocking stage.
