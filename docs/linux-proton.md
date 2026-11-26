# Linux (Proton)

VIctory is a Windows program. On Linux it runs through Proton: Proton's Wine
runs `victory.exe`, vkd3d-proton turns its Direct3D 12 into Vulkan, DXVK
provides DXGI. The same `victory.exe` runs on Windows; it can be built on
Windows or cross-compiled on Linux.

Short version for CachyOS/Arch: [cachyos-quickstart.md](cachyos-quickstart.md).
What was changed for Proton, the evidence and the open questions:
[proton-fixes.md](proton-fixes.md).

> **Status.** The Proton changes were built and tested without a GPU, without
> Proton and without the title (see proton-fixes.md for exactly what was
> verified where). The first real test is `scripts/proton-run.sh diagnose`
> on your machine.

## Requirements

- **Proton Experimental** from Steam (Library → Tools → Proton
  Experimental). Other Protons work with `--proton`; older vkd3d-proton
  releases (before 3.2) were reported to produce invalid SPIR-V for some
  translated shaders.
- A Vulkan driver with mesh shaders: NVIDIA's proprietary driver, or RADV on
  RDNA 2 and later. Shader model 6.6 and resource binding tier 3 through
  vkd3d-proton.
- An x86-64 CPU with AVX2; 32 GB of RAM or more (the world needs far more
  than the menus).
- For building: `rustup`, `clang`, `lld`, `llvm`, `cargo-xwin` (pinned 0.24.1).
  `scripts/install-deps-arch.sh` installs them on Arch and CachyOS.
- Your own complete dump of the title.

## Building

```sh
scripts/install-deps-arch.sh      # once
scripts/build-release.sh          # target/x86_64-pc-windows-msvc/release/victory.exe
scripts/build-diag.sh             # target/x86_64-pc-windows-msvc/diag/victory.exe
```

Both also package `dist/victory-proton-release/` and `dist/victory-proton-diag/`
with the launchers, `BUILDINFO.txt` and `SHA256SUMS`. On first use cargo-xwin
downloads Microsoft's C runtime and Windows SDK into `~/.cache/cargo-xwin`,
under Microsoft's licence: the scripts ask once (or take
`XWIN_ACCEPT_LICENSE=1`). By hand:

```sh
cargo xwin build --locked --release -p victory --target x86_64-pc-windows-msvc
cargo xwin build --locked --profile diag -p victory --features diagnostics --target x86_64-pc-windows-msvc
```

CI (`.github/workflows/build.yml`) builds the same three things on every
push to `main` and `claude/**` and uploads them as artifacts:
`victory-windows-release` (native MSVC), `victory-proton-release` and
`victory-proton-diag` (cargo-xwin).

## Running

```sh
scripts/proton-run.sh run "/path/to/game/game_scarlett_master.exe"
scripts/proton-run.sh run "/path/to/game"        # the folder works too
```

That is the whole command. It:

1. finds Proton (Steam libraries from `libraryfolders.vdf`,
   `compatibilitytools.d`, CachyOS's `/usr/share/steam/compatibilitytools.d`,
   Flatpak Steam), preferring Proton Experimental;
2. makes its own Wine prefix the first time
   (`~/.local/share/victory/prefix`; Proton installs vkd3d-proton and DXVK
   in it);
3. turns Linux paths into the `Z:` paths Wine sees;
4. sets the **pareto-residency** settings exactly as `Play-VIctory.cmd` does
   (19 `VICTORY_*` switches; a test checks they match), Series S, and
   `--execute`. A value you set yourself in the environment wins;
5. keeps caches across runs and prefix resets: vkd3d-proton's pipeline cache,
   NVIDIA's and Mesa's shader caches, VIctory's translations and pipeline
   library (`~/.local/share/victory/cache/`), and the title's saves
   (`~/.local/share/victory/data/`);
6. logs to `~/.local/share/victory/logs/<time>-run/` (`victory.log`,
   `env.txt`, `command.txt`, `summary.txt`) and prints a summary of the lines
   that matter when the window stays white or black.

Nothing global is changed: no Vulkan layer settings, no driver or Steam
configuration; every setting is an environment variable of this one process.

### Modes

| Command | What |
|---|---|
| `run GAME [-- args]` | Play. Arguments after `--` go to `victory run`. |
| `diag GAME` | The diagnostics build (if built), `VICTORY_LOG=info`, vkd3d-proton (`VKD3D_DEBUG=warn`, `VKD3D_SHADER_DEBUG=warn`, `vkd3d.log`), DXVK, Proton (`PROTON_LOG`) and Wine (`err+all,+loaddll`) logs in the run's folder, vkd3d-proton breadcrumbs for device loss. |
| `diagnose [--no-window]` | No game needed. One report: the Linux side (kernel, desktop session, CPU, RAM, `vm.max_map_count`, file limits, GPUs, NVIDIA driver and `nvidia_drm` parameters, Vulkan devices and the extensions vkd3d-proton uses, implicit layers, Proton, vkd3d-proton and DXVK versions) and `victory diagnose` run under Proton (see below), with the tail of the vkd3d-proton log. |
| `list-proton` | Protons found. |
| `info` | What would be used and the environment that would be set. |
| `wine PROGRAM` | A program in the prefix with the same environment (`wine winecfg`). |
| `reset-prefix` | Delete the prefix; caches and saves stay. |
| `logs` | The newest log folder. |

### Options

| Option | |
|---|---|
| `--proton DIR\|NAME` | A Proton folder, or part of a name or version from `list-proton`. |
| `--exe FILE`, `--build release\|diag` | Which `victory.exe`. |
| `--console series-s\|series-x` | Default `series-s` (pareto-residency). |
| `--profile pareto-residency\|safe\|none` | `safe` is `scripts/play.ps1 -Safe`. |
| `--gpu NAME\|auto\|none` | The adapter (`VICTORY_ADAPTER`, `VKD3D_FILTER_DEVICE_NAME`, `DXVK_FILTER_DEVICE_NAME`). `auto` (default) picks NVIDIA when `lspci` shows an NVIDIA card and another GPU — the Ryzen 7000 integrated GPU, if enabled. |
| `--nv LIST` | NVIDIA A/B switches, none by default: `raw-access-chains` (disable `VK_NV_raw_access_chains`), `descriptor-buffer` (disable `VK_EXT_descriptor_buffer`), `single-queue`, `no-upload-hvv`. Why none is on: proton-fixes.md. |
| `--disable-layer L` | Disable a Vulkan layer for this process: a layer name, `implicit`, `mangohud`, `steam-overlay`, `vkbasalt`, `obs`. |
| `--breadcrumbs`, `--no-breadcrumbs` | vkd3d-proton breadcrumbs (on in `diag`). |
| `--launcher proton\|umu\|wine` | `proton` runs Proton's own script (default); `umu` uses `umu-run` (the Steam runtime container); `wine` runs Proton's Wine binary directly with vkd3d-proton/DXVK overrides, as upstream did. |
| `--wayland` | Proton's Wayland driver (`PROTON_ENABLE_WAYLAND=1`). |
| `--d3dcompiler FILE` | Your own 64-bit Microsoft `d3dcompiler_47.dll`, used instead of Wine's for this run (copied into the prefix, `d3dcompiler_47=n`). For when `diagnose` reports a host shader that Wine's compiler refuses even rewritten. |
| `--set KEY=VALUE` | Any other variable. |
| `--prefix DIR`, `--log-dir DIR`, `VICTORY_HOME` | Where things go (all must be outside this checkout: the asset policy). |
| `--dry-run`, `-v` | Show, don't run; more output. |

## `victory diagnose`

```sh
scripts/proton-run.sh diagnose          # under Proton, merged into one report
victory.exe diagnose --out report.txt   # on Windows
```

Runs on a D3D12 device of its own, without the title, and reports
PASS/WARN/FAIL/INFO for: Wine/Proton and the DLLs loaded; RAM; the
environment that steers vkd3d-proton/DXVK; every adapter with its memory
budget and which one the runtime takes; D3D12 features against what the
translator needs; every runtime host shader of ours (compiled as written or
rewritten for Wine's compiler, root signature, pipeline); the Series S
two-plane composite drawn off screen and checked pixel by pixel; a window
presented to through a flip-model swap chain (it fades from green to red for
three seconds) with back buffers read back and frame times; GPU fence and
`WaitOnAddress` round trips; whether the device was removed. Exit code 1
if a check failed. `VICTORY_HLSL_PORTABLE=1` forces the Wine shader path
(useful on Windows to test it).

## A white (or black) window

A white window under Wine is a window nothing was ever presented to.

1. `scripts/proton-run.sh diagnose`. If the composite or presentation
   checks fail there, the problem is in the platform (driver, Proton,
   vkd3d-proton), not the title: the report says which part.
2. `scripts/proton-run.sh run GAME`, then read `summary.txt` in the log
   folder:
   - no `first frame presented`: nothing reached the screen. Look for
     `no swap chain`, `two-plane composer not made`, `device removed`,
     `host GPU failure`, `panicked`;
   - `Present failed`: the swap chain fails; the line has the error and the
     device's removal reason;
   - `presenting to the first visible window of the process`: the title made
     no window we know of; the swap chain went to another one.
3. `scripts/proton-run.sh diag GAME` with the diagnostics build
   (`scripts/build-diag.sh`) for vkd3d-proton's own log and breadcrumbs.
   `--set VICTORY_SHOW_TARGET=<w>x<h>-f<format>[-<n>]` shows an intermediate
   render target instead of the final frame.
4. A/B tests, one at a time: `--nv raw-access-chains`,
   `--nv descriptor-buffer`, `--nv single-queue`, `--disable-layer implicit`,
   `--profile safe`, `--console series-x`, `--launcher wine`.

## Tests

```sh
cargo test -p victory-compat -p victory-shader      # natively on Linux
tests/proton-run/selftest.sh                        # the launcher, stub Proton
cargo xtask policy                                  # the asset policy
```

The rest of the test suite is Windows code. Under Proton it can run with the
launcher as cargo's runner (upstream did so on AMD):
`CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUNNER="$PWD/scripts/proton-run.sh wine" cargo xwin test --target x86_64-pc-windows-msvc`.
Tests that start Linux programs (`cargo`, `git`) from inside Wine fail there
for that reason alone.

## Known differences from Windows

- **Wine's `D3DCompile`** is vkd3d-shader's HLSL compiler: no byte address
  buffer methods, no embedded root signatures. VIctory's own shaders are
  rewritten for it and their root signatures built from their strings
  (`victory-gpu/src/hlsl.rs`); Windows keeps its bytecode.
- **Write watching** is emulated by Wine page by page and is slower; this
  fork asks the kernel once per submission.
- **vkd3d-proton does not check DXIL container hashes** (a test skips that
  check under Wine).
- **Software rendering** (lavapipe) does not work: Wine cannot handle the
  guarded title memory's write faults on lavapipe's threads.
- **Controllers**: with an Xbox controller connected the keyboard is not a
  pad, as on Windows.
