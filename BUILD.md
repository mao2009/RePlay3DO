# Building RePlay3DO

## Prerequisites

* Rust stable toolchain (tested with 1.100.1; `rust-version = 1.85`).
* Linux x86_64 for the primary build.
* No C/C++ emulation core and no system emulation libraries are required.
* GUI only: `minifb` (X11/Wayland at runtime). No X11 development packages are
  needed because `minifb` loads the display libraries dynamically.

## Build and test

```sh
cargo build --workspace            # debug
cargo build --release --workspace  # optimized
cargo test --workspace             # unit + integration tests
cargo fmt --all --check
cargo clippy --workspace --all-targets
```

Artifacts:

```
target/release/replay3do                     CLI
target/release/replay3do-gui                 GUI
target/release/libreplay3do_libretro.so      libretro core
```

## Feature flags

* `replay3do-media/chd` - experimental CHD backend stub (not functional yet).

## Cross-compilation

| Target | Toolchain in this environment | Result |
|---|---|---|
| `aarch64-linux-android` | Rust std installed, **no Android NDK** | Compiles, linking fails (host `ld` cannot link aarch64 objects) - `BLOCKED_ENVIRONMENT` |
| `x86_64-pc-windows-gnu` | Rust std installed, no mingw linker | Not attempted successfully - `BLOCKED_ENVIRONMENT` |
| `x86_64-apple-darwin` | Rust std installed, no osxcross | Not attempted - `BLOCKED_ENVIRONMENT` |

A build path is provided through the libretro crate (it is a plain `cdylib`);
with an NDK or mingw toolchain the same command works:

```sh
# Android (requires NDK)
export CC_aarch64_linux_android=$NDK/toolchains/llvm/prebuilt/linux-x86_64/bin/aarch64-linux-android21-clang
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER=$CC_aarch64_linux_android
cargo build -p replay3do-libretro --release --target aarch64-linux-android
```

"Builds" and "runs" are reported separately: nothing has been run on Android,
Windows or macOS hardware.

## RetroArch

A libretro core is produced at
`target/release/libreplay3do_libretro.so`. Copy it into RetroArch's cores
directory (or point `-L` at it) and place a 3DO BIOS (`panafz*.bin`) in the
system directory. Runtime verification with RetroArch was not possible in this
environment (RetroArch fails to start because `libjack.so.0` is missing) -
`BLOCKED_ENVIRONMENT`.

## GUI

```sh
cargo run -p replay3do-gui -- --disc game.cue --bios panafz10.bin
```

Running the GUI requires a display server. In this headless environment the
binary builds but cannot be started - `BLOCKED_ENVIRONMENT`.
