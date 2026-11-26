# CachyOS quick start (RTX 4090, Proton Experimental)

1. **Proton**: in Steam, Library → Tools → install *Proton Experimental*.
2. **Get and build** (asks for sudo for pacman, and once to accept the
   Microsoft CRT/SDK licence cargo-xwin downloads):
   ```sh
   git pull
   scripts/install-deps-arch.sh
   scripts/build-release.sh
   ```
   Or take the `victory-proton-release` artifact from the GitHub Actions run
   and use its `scripts/proton-run.sh`.
3. **Check the system** (no game needed, about a minute; a window fades
   green → red):
   ```sh
   scripts/proton-run.sh diagnose
   ```
   It prints FAIL/WARN lines and the report's path. Fix FAILs first.
4. **Play**:
   ```sh
   scripts/proton-run.sh run "/path/to/game/game_scarlett_master.exe"
   ```
   Series S, pareto-residency, as `Play-VIctory.cmd` on Windows. The first
   run makes the prefix and translates shaders; later runs reuse the caches in
   `~/.local/share/victory/cache`.

If the window stays white or black:

```sh
scripts/build-diag.sh
scripts/proton-run.sh diag "/path/to/game/game_scarlett_master.exe"
cat "$(scripts/proton-run.sh logs)/summary.txt"
```

and try one switch at a time: `--nv raw-access-chains`,
`--nv descriptor-buffer`, `--disable-layer implicit`, `--profile safe`.
Send the `diagnose-report.txt` and the `diag` log folder when reporting.

Notes for this machine:
- The Ryzen 7 7800X3D has an integrated GPU. If it is enabled in the
  firmware, the launcher sees two GPUs and uses the NVIDIA one by itself.
- `vm.max_map_count` should be 1048576 (CachyOS's default); `diagnose` warns
  if it is lower.
- KDE Plasma on Wayland works through XWayland by default; `--wayland` tries
  Proton's Wayland driver.

More: [linux-proton.md](linux-proton.md), [proton-fixes.md](proton-fixes.md).
