# Shared by build-release.sh and build-diag.sh: cross-compiles victory.exe
# for x86_64-pc-windows-msvc on Linux with cargo-xwin, and packages it with
# the launchers into dist/. Sourced, not run.
# shellcheck shell=bash

readonly TARGET="x86_64-pc-windows-msvc"
# The cargo-xwin release these scripts were written and tested against;
# install-deps-arch.sh installs this one (`cargo install --locked`).
readonly XWIN_PINNED="0.24.1"

if [[ -t 2 ]]; then
    B_RED=$'\e[31m' B_YEL=$'\e[33m' B_GRN=$'\e[32m' B_OFF=$'\e[0m'
else
    B_RED="" B_YEL="" B_GRN="" B_OFF=""
fi
binfo() { printf '%s\n' "${B_GRN}::${B_OFF} $*" >&2; }
bwarn() { printf '%s\n' "${B_YEL}warning:${B_OFF} $*" >&2; }
bdie() {
    printf '%s\n' "${B_RED}error:${B_OFF} $*" >&2
    exit 1
}

# Every tool the cross build needs, with what installs it.
check_build_deps() {
    local missing=()
    command -v rustup >/dev/null || missing+=("rustup (pacman -S rustup)")
    command -v cargo >/dev/null || missing+=("cargo (rustup)")
    command -v cargo-xwin >/dev/null || missing+=("cargo-xwin (cargo install --locked cargo-xwin --version $XWIN_PINNED)")
    command -v clang >/dev/null || missing+=("clang (pacman -S clang)")
    command -v lld-link >/dev/null || missing+=("lld-link (pacman -S lld)")
    command -v llvm-lib >/dev/null || command -v llvm-ar >/dev/null || missing+=("llvm-lib (pacman -S llvm)")
    if ((${#missing[@]})); then
        printf '%s\n' "${B_RED}error:${B_OFF} missing build tools:" >&2
        printf '  - %s\n' "${missing[@]}" >&2
        printf 'Run scripts/install-deps-arch.sh, or install them yourself.\n' >&2
        exit 1
    fi
    local have
    have="$(cargo xwin --version 2>/dev/null | grep -oE '[0-9]+\.[0-9]+\.[0-9]+' | head -n1 || true)"
    if [[ -n "$have" && "$have" != "$XWIN_PINNED" ]]; then
        bwarn "cargo-xwin $have, these scripts were tested with $XWIN_PINNED (cargo install --locked cargo-xwin --version $XWIN_PINNED)"
    fi
    # The toolchain rust-toolchain.toml pins, with the Windows target.
    if ! rustup target list --installed 2>/dev/null | grep -qx "$TARGET"; then
        binfo "adding the Rust target $TARGET"
        rustup target add "$TARGET" || bdie "rustup target add $TARGET failed"
    fi
}

# cargo-xwin downloads Microsoft's CRT and Windows SDK headers and libraries
# (to ~/.cache/cargo-xwin), which needs their licence accepted
# (https://go.microsoft.com/fwlink/?LinkId=2086102). Asked once, remembered.
accept_xwin_license() {
    if [[ "${XWIN_ACCEPT_LICENSE:-}" == 1 || "${XWIN_ACCEPT_LICENSE:-}" == true ]]; then
        export XWIN_ACCEPT_LICENSE=1
        return
    fi
    local mark="${XDG_CACHE_HOME:-$HOME/.cache}/victory/xwin-license-accepted"
    if [[ -f "$mark" ]]; then
        export XWIN_ACCEPT_LICENSE=1
        return
    fi
    if [[ -t 0 ]]; then
        printf 'cargo-xwin downloads the Microsoft C runtime and Windows SDK, under the\n'
        printf 'Microsoft Visual Studio licence (https://go.microsoft.com/fwlink/?LinkId=2086102).\n'
        local answer
        read -r -p 'Accept it? [y/N] ' answer
        case "$answer" in
            y | Y | yes | YES)
                mkdir -p "$(dirname -- "$mark")"
                date -Is >"$mark"
                export XWIN_ACCEPT_LICENSE=1
                ;;
            *) bdie "not accepted: nothing built" ;;
        esac
    else
        bdie "set XWIN_ACCEPT_LICENSE=1 to accept the Microsoft CRT/SDK licence cargo-xwin downloads (non-interactive build)"
    fi
}

# xwin_build ROOT PROFILE [cargo args...]: the exe's path on stdout.
xwin_build() {
    local root="$1" profile="$2"
    shift 2
    local dir="$profile"
    [[ "$profile" == dev ]] && dir=debug
    binfo "cargo xwin build --profile $profile --target $TARGET $*"
    (
        cd -- "$root"
        cargo xwin build --locked --profile "$profile" -p victory --target "$TARGET" "$@"
    ) >&2 || bdie "the build failed (output above)"
    local exe="$root/target/$TARGET/$dir/victory.exe"
    [[ -f "$exe" ]] || bdie "the build reported success but $exe is missing"
    printf '%s' "$exe"
}

# package ROOT EXE NAME: dist/<NAME>/ with the exe, its pdb, the launchers
# and their libraries, the docs, checksums and BUILDINFO.txt.
package() {
    local root="$1" exe="$2" name="$3"
    local out="$root/dist/$name"
    rm -rf -- "$out"
    mkdir -p "$out/scripts" "$out/docs"
    cp -- "$exe" "$out/victory.exe"
    # The name Play-VIctory.cmd looks for first, for the Windows release.
    cp -- "$exe" "$out/victory-3d-rtx-pareto-residency.exe"
    local pdb="${exe%.exe}.pdb"
    [[ -f "$pdb" ]] && cp -- "$pdb" "$out/victory.pdb"
    cp -- "$root/Play-VIctory.cmd" "$root/victory.example.toml" "$root/README.md" "$root/LICENSE" "$out/"
    cp -- "$root/scripts/proton-run.sh" "$out/scripts/"
    cp -- "$root/scripts/play.ps1" "$out/scripts/" 2>/dev/null || true
    for doc in linux-proton.md cachyos-quickstart.md proton-fixes.md; do
        [[ -f "$root/docs/$doc" ]] && cp -- "$root/docs/$doc" "$out/docs/"
    done
    {
        printf 'name: %s\n' "$name"
        printf 'commit: %s\n' "$(git -C "$root" describe --always --dirty 2>/dev/null || echo unknown)"
        printf 'built: %s\n' "$(date -Is)"
        printf 'host: %s\n' "$(uname -srm)"
        printf 'rustc: %s\n' "$(rustc --version 2>/dev/null)"
        printf 'cargo-xwin: %s\n' "$(cargo xwin --version 2>/dev/null | head -n1)"
        printf 'target: %s\n' "$TARGET"
    } >"$out/BUILDINFO.txt"
    local sums
    sums="$(cd -- "$out" && find . -type f -print0 | sort -z | xargs -0 sha256sum)"
    printf '%s\n' "$sums" >"$out/SHA256SUMS"
    binfo "packaged: $out"
    printf '%s' "$out"
}
