#!/usr/bin/env bash
# build-release.sh — cross-compile the release victory.exe on Linux for
# Proton (x86_64-pc-windows-msvc, with cargo-xwin) and package it in
# dist/victory-proton-release/ with the launchers.
#
#   scripts/build-release.sh            # build and package
#   scripts/build-release.sh --no-package
#
# The same exe runs on Windows. Needs: scripts/install-deps-arch.sh.
set -euo pipefail
ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
# shellcheck source-path=SCRIPTDIR source=lib/build-common.sh
source "$ROOT/scripts/lib/build-common.sh"

pack=1
for arg in "$@"; do
    case "$arg" in
        --no-package) pack=0 ;;
        -h | --help)
            sed -n '2,9p' "$0"
            exit 0
            ;;
        *) bdie "unknown argument $arg" ;;
    esac
done

check_build_deps
accept_xwin_license
exe="$(xwin_build "$ROOT" release)"
binfo "built $exe ($(du -h -- "$exe" | cut -f1))"
if ((pack)); then
    out="$(package "$ROOT" "$exe" victory-proton-release)"
    printf '\nRun it:\n  %s/scripts/proton-run.sh run "/path/to/game/game_scarlett_master.exe"\n' "$out"
fi
printf '\nOr from this checkout:\n  scripts/proton-run.sh run "/path/to/game/game_scarlett_master.exe"\n'
