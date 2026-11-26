#!/usr/bin/env bash
# install-deps-arch.sh — what building and running VIctory on Arch Linux or
# CachyOS needs: the pinned Rust toolchain with the Windows target,
# cargo-xwin (pinned), clang/lld/llvm for the cross build, python3 for
# Proton's launcher, vulkan-tools and pciutils for the diagnostics.
#
#   scripts/install-deps-arch.sh          # asks sudo for pacman only
#   scripts/install-deps-arch.sh --check  # report, install nothing
#
# It installs no driver and changes no system setting. Proton itself comes
# from Steam (Library → Tools → Proton Experimental).
set -euo pipefail
ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
# shellcheck source-path=SCRIPTDIR source=lib/build-common.sh
source "$ROOT/scripts/lib/build-common.sh"

check_only=0
for arg in "$@"; do
    case "$arg" in
        --check) check_only=1 ;;
        -h | --help)
            sed -n '2,12p' "$0"
            exit 0
            ;;
        *) bdie "unknown argument $arg" ;;
    esac
done

# pacman package → a command it provides (to tell what is there).
PACKAGES=(
    "rustup:rustup"
    "clang:clang"
    "lld:lld-link"
    "llvm:llvm-lib"
    "python:python3"
    "git:git"
    "vulkan-tools:vulkaninfo"
    "pciutils:lspci"
    "base-devel:make"
)

if ! command -v pacman >/dev/null; then
    bwarn "no pacman: this is not Arch or CachyOS. Install the equivalents of: ${PACKAGES[*]%%:*}"
fi

missing=()
for entry in "${PACKAGES[@]}"; do
    pkg="${entry%%:*}" cmd="${entry#*:}"
    if command -v "$cmd" >/dev/null; then
        printf '  %-14s ok (%s)\n' "$pkg" "$(command -v "$cmd")"
    else
        printf '  %-14s missing\n' "$pkg"
        missing+=("$pkg")
    fi
done

if ((${#missing[@]})) && ((!check_only)) && command -v pacman >/dev/null; then
    binfo "installing: ${missing[*]}"
    sudo pacman -S --needed --noconfirm "${missing[@]}"
fi

# The toolchain rust-toolchain.toml pins, its components and the target.
if command -v rustup >/dev/null; then
    if ((check_only)); then
        rustup show active-toolchain 2>/dev/null || true
    else
        binfo "installing the pinned Rust toolchain (rust-toolchain.toml)"
        (cd -- "$ROOT" && rustup toolchain install && rustup target add "$TARGET")
    fi
fi

# cargo-xwin, pinned.
have="$(cargo xwin --version 2>/dev/null | grep -oE '[0-9]+\.[0-9]+\.[0-9]+' | head -n1 || true)"
if [[ "$have" == "$XWIN_PINNED" ]]; then
    printf '  %-14s ok (%s)\n' cargo-xwin "$have"
elif ((check_only)); then
    printf '  %-14s %s (want %s)\n' cargo-xwin "${have:-missing}" "$XWIN_PINNED"
else
    binfo "installing cargo-xwin $XWIN_PINNED"
    cargo install --locked cargo-xwin --version "$XWIN_PINNED"
fi

# What the run needs from the system, reported, not changed.
printf '\nSystem:\n'
if [[ -f /proc/driver/nvidia/version ]]; then
    printf '  NVIDIA driver: %s\n' "$(grep -oE 'Kernel Module[^.]*[0-9.]+' /proc/driver/nvidia/version | grep -oE '[0-9]+\.[0-9.]+' | head -n1)"
else
    printf '  NVIDIA driver: not loaded (fine for other GPUs)\n'
fi
if [[ -r /sys/module/nvidia_drm/parameters/modeset ]]; then
    printf '  nvidia_drm.modeset: %s\n' "$(cat /sys/module/nvidia_drm/parameters/modeset)"
fi
maps="$(cat /proc/sys/vm/max_map_count 2>/dev/null || echo 0)"
printf '  vm.max_map_count: %s' "$maps"
if ((maps < 1048576)); then
    printf '  (low: to raise it, as Arch and CachyOS do by default:\n'
    printf '     echo "vm.max_map_count = 1048576" | sudo tee /etc/sysctl.d/80-max-map-count.conf && sudo sysctl --system)\n'
else
    printf '\n'
fi
protons=0
for d in "$HOME"/.steam/root/steamapps/common/Proton* "$HOME"/.local/share/Steam/steamapps/common/Proton* \
    /usr/share/steam/compatibilitytools.d/*; do
    [[ -f "$d/proton" ]] && protons=$((protons + 1))
done
if ((protons)); then
    printf '  Proton: %s found (scripts/proton-run.sh list-proton)\n' "$protons"
else
    printf '  Proton: none found — install Proton Experimental in Steam (Library → Tools)\n'
fi
printf '\nNext:\n  scripts/build-release.sh\n  scripts/proton-run.sh diagnose\n  scripts/proton-run.sh run "/path/to/game/game_scarlett_master.exe"\n'
