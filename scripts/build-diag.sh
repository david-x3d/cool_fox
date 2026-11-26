#!/usr/bin/env bash
# build-diag.sh — cross-compile the diagnostics victory.exe (profile diag,
# feature diagnostics: debug logs, frame capture, VICTORY_SHOW_TARGET,
# DRED and debug-layer switches) for Proton, and package it in
# dist/victory-proton-diag/.
#
#   scripts/build-diag.sh
#   scripts/proton-run.sh diag "/path/to/game"   # picks this build
set -euo pipefail
ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
# shellcheck source-path=SCRIPTDIR source=lib/build-common.sh
source "$ROOT/scripts/lib/build-common.sh"

pack=1
for arg in "$@"; do
    case "$arg" in
        --no-package) pack=0 ;;
        -h | --help)
            sed -n '2,8p' "$0"
            exit 0
            ;;
        *) bdie "unknown argument $arg" ;;
    esac
done

check_build_deps
accept_xwin_license
exe="$(xwin_build "$ROOT" diag --features diagnostics)"
binfo "built $exe ($(du -h -- "$exe" | cut -f1))"
if ((pack)); then
    package "$ROOT" "$exe" victory-proton-diag >/dev/null
fi
printf '\nRun it:\n  scripts/proton-run.sh diag "/path/to/game/game_scarlett_master.exe"\n'
printf '  scripts/proton-run.sh diagnose\n'
