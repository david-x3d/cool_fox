#!/usr/bin/env bash
# proton-run.sh — run VIctory (victory.exe, a Windows program) on Linux
# through Proton, in a Wine prefix of its own, with the pareto-residency
# settings the Windows launcher (Play-VIctory.cmd) uses.
#
#   scripts/proton-run.sh run "/path/to/game/game_scarlett_master.exe"
#   scripts/proton-run.sh diag "/path/to/game"          # verbose logs
#   scripts/proton-run.sh diagnose                      # one report, no game
#   scripts/proton-run.sh help
#
# Everything it sets is set for this process only: no global Vulkan, Wine,
# Steam or driver setting is changed. See docs/linux-proton.md.
set -euo pipefail
shopt -s nullglob

readonly VERSION="1.0.0"
SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd -- "$SCRIPT_DIR/.." && pwd)"
readonly SCRIPT_DIR ROOT

# ---------------------------------------------------------------- output --

if [[ -t 2 ]]; then
    C_RED=$'\e[31m' C_YEL=$'\e[33m' C_GRN=$'\e[32m' C_DIM=$'\e[2m' C_OFF=$'\e[0m'
else
    C_RED="" C_YEL="" C_GRN="" C_DIM="" C_OFF=""
fi
info() { printf '%s\n' "${C_GRN}::${C_OFF} $*" >&2; }
note() { printf '%s\n' "${C_DIM}   $*${C_OFF}" >&2; }
warn() { printf '%s\n' "${C_YEL}warning:${C_OFF} $*" >&2; }
die() {
    printf '%s\n' "${C_RED}error:${C_OFF} $*" >&2
    exit 1
}
verbose() { if [[ "$OPT_VERBOSE" == 1 ]]; then note "$*"; fi; }

usage() {
    cat <<EOF
proton-run.sh $VERSION — run VIctory through Proton

Usage:
  proton-run.sh [options] run      <game.exe | game dir> [-- victory args...]
  proton-run.sh [options] diag     <game.exe | game dir> [-- victory args...]
  proton-run.sh [options] diagnose [--no-window]
  proton-run.sh [options] list-proton | info | reset-prefix | logs
  proton-run.sh [options] wine <program> [args...]     (e.g. wine winecfg)

Commands:
  run          Play with the pareto-residency settings (Series S console).
  diag         As run, with the diagnostics build if built, verbose vkd3d-proton,
               DXVK, Proton and VIctory logs and vkd3d-proton breadcrumbs.
  diagnose     No game needed: checks this system (driver, Vulkan, Proton,
               limits) and runs 'victory diagnose' (D3D12 features, every host
               shader, the Series S composite, a presented window, fences).
               Writes one report file.
  list-proton  Proton installations found.
  info         What would be used, and the environment that would be set.
  reset-prefix Delete the Wine prefix (caches and saves are kept).
  logs         Print the newest log folder.
  wine         Run a program in the prefix with the same environment.

Options:
  --proton DIR|NAME   Proton to use: a folder, or (part of) a name from
                      list-proton. Default: Proton - Experimental, else newest.
  --prefix DIR        Wine prefix folder (default: \$VICTORY_HOME/prefix).
  --exe FILE          victory.exe to run (default: this checkout's build).
  --build release|diag  Which build of this checkout to run.
  --console series-s|series-x   Console profile (default: series-s).
  --profile pareto-residency|safe|none   Settings profile (default:
                      pareto-residency, as Play-VIctory.cmd).
  --gpu NAME|auto|none  Adapter to use (part of its name). 'auto' (default)
                      picks NVIDIA when an NVIDIA card and an AMD/Intel GPU
                      (e.g. the Ryzen 7000 iGPU) are both present.
  --nv LIST           NVIDIA workarounds, comma separated (default: none):
                        raw-access-chains   disable VK_NV_raw_access_chains
                        descriptor-buffer   disable VK_EXT_descriptor_buffer
                        single-queue        vkd3d-proton on one queue
                        no-upload-hvv       no host-visible VRAM for uploads
  --disable-layer L   Disable a Vulkan layer for this process (repeatable):
                      a layer name, 'implicit' (all implicit layers),
                      'mangohud', 'steam-overlay', 'vkbasalt', 'obs'.
  --breadcrumbs / --no-breadcrumbs   vkd3d-proton GPU breadcrumbs
                      (default: on in diag, off in run).
  --launcher proton|umu|wine  How Wine is started (default: proton).
  --wayland           Proton's Wayland driver (PROTON_ENABLE_WAYLAND=1).
  --d3dcompiler FILE  Use this Microsoft d3dcompiler_47.dll (64-bit, your own
                      copy) instead of Wine's: copied into the prefix, and
                      d3dcompiler_47=n for this process only.
  --set KEY=VALUE     Extra environment variable (repeatable).
  --log-dir DIR       Where logs go (default: \$VICTORY_HOME/logs).
  --dry-run           Print the environment and command; run nothing.
  -v, --verbose       More output from this script.
  -h, --help          This text.

Environment: VICTORY_HOME (default \${XDG_DATA_HOME:-~/.local/share}/victory),
PROTON, VICTORY_EXE, VICTORY_GAME_DIR, and any VICTORY_*/VKD3D_*/DXVK_*
variable already set (they win over the profile's values).
EOF
}

# --------------------------------------------------------------- options --

OPT_PROTON="${PROTON:-}"
OPT_PREFIX=""
OPT_EXE="${VICTORY_EXE:-}"
OPT_BUILD=""
OPT_CONSOLE="series-s"
OPT_PROFILE="pareto-residency"
OPT_GPU="auto"
OPT_NV=""
OPT_LAYERS=()
OPT_BREADCRUMBS=""
OPT_LAUNCHER="proton"
OPT_WAYLAND=0
OPT_D3DCOMPILER=""
OPT_SET=()
OPT_LOG_DIR=""
OPT_DRY=0
OPT_VERBOSE=0
OPT_NO_WINDOW=0
COMMAND=""
POSITIONAL=()
PASSTHROUGH=()

parse_args() {
    while (($#)); do
        case "$1" in
            -h | --help) usage; exit 0 ;;
            -v | --verbose) OPT_VERBOSE=1 ;;
            --dry-run) OPT_DRY=1 ;;
            --wayland) OPT_WAYLAND=1 ;;
            --breadcrumbs) OPT_BREADCRUMBS=1 ;;
            --no-breadcrumbs) OPT_BREADCRUMBS=0 ;;
            --no-window) OPT_NO_WINDOW=1 ;;
            --proton | --prefix | --exe | --build | --console | --profile | --gpu | --nv | --disable-layer | \
                --launcher | --set | --log-dir | --d3dcompiler)
                (($# >= 2)) || die "$1 needs a value"
                local key="$1" value="$2"
                shift
                case "$key" in
                    --proton) OPT_PROTON="$value" ;;
                    --prefix) OPT_PREFIX="$value" ;;
                    --exe) OPT_EXE="$value" ;;
                    --build) OPT_BUILD="$value" ;;
                    --console) OPT_CONSOLE="$value" ;;
                    --profile) OPT_PROFILE="$value" ;;
                    --gpu) OPT_GPU="$value" ;;
                    --nv) OPT_NV="${OPT_NV:+$OPT_NV,}$value" ;;
                    --disable-layer) OPT_LAYERS+=("$value") ;;
                    --launcher) OPT_LAUNCHER="$value" ;;
                    --set) OPT_SET+=("$value") ;;
                    --log-dir) OPT_LOG_DIR="$value" ;;
                    --d3dcompiler) OPT_D3DCOMPILER="$value" ;;
                esac
                ;;
            --proton=* | --prefix=* | --exe=* | --build=* | --console=* | --profile=* | --gpu=* | --nv=* | \
                --disable-layer=* | --launcher=* | --set=* | --log-dir=* | --d3dcompiler=*)
                local k="${1%%=*}" v="${1#*=}"
                set -- "$k" "$v" "${@:2}"
                continue
                ;;
            --)
                shift
                PASSTHROUGH=("$@")
                break
                ;;
            -*)
                if [[ -z "$COMMAND" || "$COMMAND" != wine ]]; then
                    die "unknown option $1 (see --help)"
                fi
                POSITIONAL+=("$1")
                ;;
            *)
                if [[ -z "$COMMAND" ]]; then
                    COMMAND="$1"
                else
                    POSITIONAL+=("$1")
                    if [[ "$COMMAND" == wine ]]; then
                        shift
                        POSITIONAL+=("$@")
                        break
                    fi
                fi
                ;;
        esac
        shift
    done
    case "$OPT_CONSOLE" in series-s | series-x) ;; *) die "--console: series-s or series-x" ;; esac
    case "$OPT_PROFILE" in pareto-residency | safe | none) ;; *) die "--profile: pareto-residency, safe or none" ;; esac
    case "$OPT_LAUNCHER" in proton | umu | wine) ;; *) die "--launcher: proton, umu or wine" ;; esac
    case "$OPT_BUILD" in "" | release | diag) ;; *) die "--build: release or diag" ;; esac
}

# ----------------------------------------------------------------- paths --

VICTORY_HOME="${VICTORY_HOME:-${XDG_DATA_HOME:-$HOME/.local/share}/victory}"

# Linux path → the Windows path Wine sees for it. Proton prefixes map Z: to
# the root of the Linux file system (dosdevices/z: → /).
to_win() {
    local p
    p="$(realpath -m -- "$1")"
    printf 'Z:%s' "${p//\//\\}"
}

need() {
    command -v "$1" >/dev/null 2>&1
}

# The checkout must not hold game-derived data (docs/asset-policy.md).
check_outside_repo() {
    local p
    p="$(realpath -m -- "$1")"
    case "$p/" in
        "$ROOT"/*) die "$1 is inside the repository; VIctory refuses game data there (docs/asset-policy.md). Set VICTORY_HOME elsewhere." ;;
    esac
}

# ---------------------------------------------------------------- proton --

steam_roots() {
    local d
    for d in "$HOME/.steam/root" "$HOME/.steam/steam" "$HOME/.local/share/Steam" \
        "$HOME/.var/app/com.valvesoftware.Steam/data/Steam" "$HOME/snap/steam/common/.local/share/Steam"; do
        if [[ -d "$d" ]]; then realpath -- "$d"; fi
    done | awk '!seen[$0]++'
}

# Steam library folders (libraryfolders.vdf), the roots included.
steam_libraries() {
    local root vdf
    while IFS= read -r root; do
        printf '%s\n' "$root"
        for vdf in "$root/steamapps/libraryfolders.vdf" "$root/config/libraryfolders.vdf"; do
            [[ -f "$vdf" ]] || continue
            sed -n 's/^[[:space:]]*"path"[[:space:]]*"\(.*\)"[[:space:]]*$/\1/p' "$vdf" | sed 's/\\\\/\\/g'
        done
    done < <(steam_roots) | awk '!seen[$0]++'
}

# Every Proton found, one per line: "<dir>\t<version>".
find_protons() {
    local lib d candidates=()
    while IFS= read -r lib; do
        candidates+=("$lib"/steamapps/common/Proton*)
    done < <(steam_libraries)
    local root
    while IFS= read -r root; do
        candidates+=("$root"/compatibilitytools.d/*)
    done < <(steam_roots)
    candidates+=(/usr/share/steam/compatibilitytools.d/* /usr/local/share/steam/compatibilitytools.d/*)
    candidates+=("${XDG_DATA_HOME:-$HOME/.local/share}"/Steam/compatibilitytools.d/*)
    for d in "${candidates[@]}"; do
        [[ -f "$d/proton" ]] || continue
        [[ -x "$d/files/bin/wine" || -x "$d/dist/bin/wine" ]] || continue
        local version="unknown"
        if [[ -f "$d/version" ]]; then
            version="$(awk '{print $2}' "$d/version" | head -n1)"
        fi
        printf '%s\t%s\n' "$(realpath -- "$d")" "${version:-unknown}"
    done | awk -F'\t' '!seen[$1]++'
}

proton_wine() {
    if [[ -x "$1/files/bin/wine" ]]; then printf '%s' "$1/files/bin/wine"; else printf '%s' "$1/dist/bin/wine"; fi
}

proton_files() {
    if [[ -d "$1/files" ]]; then printf '%s' "$1/files"; else printf '%s' "$1/dist"; fi
}

PROTON_DIR=""
PROTON_VERSION=""

select_proton() {
    local list
    list="$(find_protons)"
    if [[ -n "$OPT_PROTON" && -d "$OPT_PROTON" ]]; then
        [[ -f "$OPT_PROTON/proton" ]] || die "$OPT_PROTON has no 'proton' script: not a Proton folder"
        PROTON_DIR="$(realpath -- "$OPT_PROTON")"
    elif [[ -n "$OPT_PROTON" ]]; then
        PROTON_DIR="$(printf '%s\n' "$list" | awk -F'\t' -v want="$OPT_PROTON" \
            'BEGIN{w=tolower(want)} index(tolower($1), w) || index(tolower($2), w) {print $1; exit}')"
        [[ -n "$PROTON_DIR" ]] || die "no Proton matches '$OPT_PROTON' (see list-proton)"
    else
        # Proton - Experimental first (what this was tested for), then the
        # newest by version string.
        PROTON_DIR="$(printf '%s\n' "$list" | awk -F'\t' '$1 ~ /Proton - Experimental$/ {print $1; exit}')"
        if [[ -z "$PROTON_DIR" ]]; then
            PROTON_DIR="$(printf '%s\n' "$list" | sort -t$'\t' -k2,2V | tail -n1 | cut -f1)"
        fi
    fi
    if [[ -z "$PROTON_DIR" ]]; then
        die "no Proton found. Install 'Proton Experimental' in Steam (Library → Tools), or pass --proton DIR"
    fi
    PROTON_VERSION="unknown"
    if [[ -f "$PROTON_DIR/version" ]]; then
        PROTON_VERSION="$(awk '{print $2}' "$PROTON_DIR/version" | head -n1)"
    fi
    verbose "Proton: $PROTON_DIR ($PROTON_VERSION)"
}

# -------------------------------------------------------- dependencies --

check_deps() {
    local missing=()
    need python3 || missing+=("python3 (Proton's launcher script)")
    need realpath || missing+=("coreutils (realpath)")
    need awk || missing+=("awk")
    if ((${#missing[@]})); then
        die "missing: ${missing[*]} — run scripts/install-deps-arch.sh"
    fi
    if [[ "$OPT_LAUNCHER" == umu ]] && ! need umu-run; then
        die "--launcher umu needs umu-run (pacman -S umu-launcher)"
    fi
    if ! need vulkaninfo; then
        verbose "vulkaninfo not installed (vulkan-tools): the diagnose report will lack the Vulkan section"
    fi
}

# ------------------------------------------------------------------- exe --

VICTORY_BIN=""

select_exe() {
    local mode="$1" candidates=()
    if [[ -n "$OPT_EXE" ]]; then
        [[ -f "$OPT_EXE" ]] || die "--exe $OPT_EXE does not exist"
        VICTORY_BIN="$(realpath -- "$OPT_EXE")"
        return
    fi
    local want="${OPT_BUILD:-}"
    if [[ -z "$want" ]]; then
        if [[ "$mode" == diag ]]; then want=diag; else want=release; fi
    fi
    local t="$ROOT/target/x86_64-pc-windows-msvc"
    if [[ "$want" == diag ]]; then
        candidates+=("$t/diag/victory.exe" "$ROOT/target/diag/victory.exe" "$ROOT/victory-diag.exe")
    fi
    candidates+=("$t/release/victory.exe" "$ROOT/target/release/victory.exe"
        "$ROOT/victory-3d-rtx-pareto-residency.exe" "$ROOT/victory.exe" "$SCRIPT_DIR/victory.exe")
    local c
    for c in "${candidates[@]}"; do
        if [[ -f "$c" ]]; then
            VICTORY_BIN="$(realpath -- "$c")"
            if [[ "$want" == diag && "$c" != *diag* ]]; then
                warn "no diagnostics build found (scripts/build-diag.sh); using $VICTORY_BIN"
            fi
            return
        fi
    done
    die "no victory.exe found. Build it: scripts/build-release.sh (or pass --exe FILE)"
}

GAME_EXE=""

select_game() {
    local arg="${1:-${VICTORY_GAME_DIR:-}}"
    [[ -n "$arg" ]] || die "give the game's executable or folder: proton-run.sh run /path/to/game_scarlett_master.exe"
    if [[ -d "$arg" ]]; then
        if [[ -f "$arg/game_scarlett_master.exe" ]]; then
            GAME_EXE="$arg/game_scarlett_master.exe"
        else
            local exes=("$arg"/*.exe)
            if ((${#exes[@]} == 1)); then
                GAME_EXE="${exes[0]}"
            else
                die "$arg holds ${#exes[@]} .exe files and no game_scarlett_master.exe: name the executable"
            fi
        fi
    elif [[ -f "$arg" ]]; then
        GAME_EXE="$arg"
    else
        die "$arg does not exist"
    fi
    GAME_EXE="$(realpath -- "$GAME_EXE")"
    [[ -r "$GAME_EXE" ]] || die "$GAME_EXE is not readable"
    if [[ ! -f "$(dirname -- "$GAME_EXE")/MicrosoftGame.config" ]]; then
        warn "no MicrosoftGame.config beside $GAME_EXE: is this the complete dump folder?"
    fi
}

# ------------------------------------------------------------ environment --

# KEY=VALUE pairs set for the child, in order.
ENV_KEYS=()
ENV_VALS=()

# Sets KEY unless the user's environment already has it.
default_env() {
    local key="$1" value="$2"
    if [[ -n "${!key+x}" ]]; then
        verbose "$key kept from the environment: ${!key}"
        return
    fi
    force_env "$key" "$value"
}

force_env() {
    local key="$1" value="$2" i
    for i in "${!ENV_KEYS[@]}"; do
        if [[ "${ENV_KEYS[$i]}" == "$key" ]]; then
            ENV_VALS[i]="$value"
            return
        fi
    done
    ENV_KEYS+=("$key")
    ENV_VALS+=("$value")
}

# Appends to a list variable (separator $3), the user's value first.
append_env() {
    local key="$1" value="$2" sep="$3" i current="${!1:-}"
    for i in "${!ENV_KEYS[@]}"; do
        if [[ "${ENV_KEYS[$i]}" == "$key" ]]; then current="${ENV_VALS[$i]}"; fi
    done
    case "$sep$current$sep" in *"$sep$value$sep"*) return ;; esac
    force_env "$key" "${current:+$current$sep}$value"
}

# The pareto-residency profile: exactly Play-VIctory.cmd's values.
profile_pareto() {
    default_env VICTORY_AMBIENT_AIR 1.5
    default_env VICTORY_TEXTURE_NO_WAIT 1
    default_env VICTORY_RELAY 2
    default_env VICTORY_WIDE_BACK 1
    default_env VICTORY_CARD_REHASH_RUNS 1
    default_env VICTORY_JOIN_COPIES 1
    default_env VICTORY_INDIRECT_WINDOW 1
    default_env VICTORY_RELAY_COPY 1
    default_env VICTORY_CARD_STEPS 2
    default_env VICTORY_INDIRECT_BATCH 2
    default_env VICTORY_MAP_THREADS 1
    default_env VICTORY_CARD_AWAKE 1
    default_env VICTORY_SHOW_AFTER 1
    default_env VICTORY_AMBIENT 0.8
    default_env VICTORY_THIN 1
    default_env VICTORY_JOIN_PARTS 8
    default_env VICTORY_UPLOAD_AHEAD 1
    default_env VICTORY_LEVELS_ON_DEMAND 1
    default_env VICTORY_CARD_BUFFERS_MIN_KB 64
}

# scripts/play.ps1 -Safe: without the newest, faster ways.
profile_safe() {
    default_env VICTORY_TEXTURE_NO_WAIT 1
    default_env VICTORY_RELAY 2
    default_env VICTORY_WIDE_BACK 1
    default_env VICTORY_CARD_REHASH_RUNS 1
    default_env VICTORY_JOIN_COPIES 1
    default_env VICTORY_INDIRECT_WINDOW 1
    default_env VICTORY_RELAY_COPY 1
    default_env VICTORY_CARD_STEPS 2
    default_env VICTORY_INDIRECT_BATCH 2
    default_env VICTORY_MAP_THREADS 1
    default_env VICTORY_TITLE_PRIORITIES 0
    default_env VICTORY_CARD_AWAKE 1
    default_env VICTORY_SHOW_AFTER 1
    default_env VICTORY_AMBIENT 0.8
    default_env VICTORY_SKIP_PIPELINES none
    default_env VICTORY_UNDER_WIDE 0
    default_env VICTORY_LAND_ECHO 0
}

# Both an NVIDIA card and another GPU (an AMD or Intel iGPU)?
mixed_gpus() {
    need lspci || return 1
    local gpus
    gpus="$(lspci -nn 2>/dev/null | grep -Ei 'vga|3d controller|display controller' || true)"
    grep -qi nvidia <<<"$gpus" && grep -Eqi 'amd|ati|intel' <<<"$gpus"
}

apply_gpu() {
    local name="$OPT_GPU"
    if [[ "$name" == auto ]]; then
        if mixed_gpus; then
            name="NVIDIA"
            info "an NVIDIA card and another GPU are present: using the NVIDIA one (--gpu none to leave it to Vulkan)"
        else
            return
        fi
    fi
    if [[ "$name" == none || -z "$name" ]]; then return; fi
    default_env VICTORY_ADAPTER "$name"
    default_env VKD3D_FILTER_DEVICE_NAME "$name"
    default_env DXVK_FILTER_DEVICE_NAME "$name"
}

apply_nv() {
    local item
    local IFS=,
    for item in $OPT_NV; do
        case "$item" in
            raw-access-chains) append_env VKD3D_DISABLE_EXTENSIONS VK_NV_raw_access_chains ";" ;;
            descriptor-buffer) append_env VKD3D_DISABLE_EXTENSIONS VK_EXT_descriptor_buffer ";" ;;
            single-queue) append_env VKD3D_CONFIG single_queue "," ;;
            no-upload-hvv) append_env VKD3D_CONFIG no_upload_hvv "," ;;
            "") ;;
            *) die "--nv: unknown workaround '$item' (raw-access-chains, descriptor-buffer, single-queue, no-upload-hvv)" ;;
        esac
    done
}

apply_layers() {
    local layer
    for layer in "${OPT_LAYERS[@]}"; do
        case "$layer" in
            implicit | all) append_env VK_LOADER_LAYERS_DISABLE "~implicit~" "," ;;
            mangohud) force_env DISABLE_MANGOHUD 1; force_env MANGOHUD 0 ;;
            steam-overlay) force_env DISABLE_VK_LAYER_VALVE_steam_overlay_1 1 ;;
            vkbasalt) force_env DISABLE_VKBASALT 1; force_env ENABLE_VKBASALT 0 ;;
            obs) force_env OBS_VKCAPTURE 0 ;;
            *) append_env VK_LOADER_LAYERS_DISABLE "$layer" "," ;;
        esac
    done
}

LOG_DIR=""

# The environment of a run in `mode` (run, diag, diagnose, wine).
build_env() {
    local mode="$1"
    local data="$VICTORY_HOME" cache="$VICTORY_HOME/cache"
    check_outside_repo "$data"
    mkdir -p "$cache/vkd3d" "$cache/nvidia" "$cache/mesa" "$data/data"

    # Proton: its prefix, the Steam client it may look for, no app id.
    force_env STEAM_COMPAT_DATA_PATH "$PREFIX"
    local steam
    steam="$(steam_roots | head -n1)"
    if [[ -z "$steam" ]]; then
        steam="$VICTORY_HOME/steam-stub"
        mkdir -p "$steam"
    fi
    default_env STEAM_COMPAT_CLIENT_INSTALL_PATH "$steam"
    default_env SteamAppId 0
    default_env SteamGameId 0
    force_env VICTORY_PROTON_VERSION "$PROTON_VERSION"
    force_env WINEPREFIX "$PREFIX/pfx"
    if [[ "$OPT_WAYLAND" == 1 ]]; then default_env PROTON_ENABLE_WAYLAND 1; fi

    # Shader caches that last: vkd3d-proton's pipelines, the drivers' own.
    default_env VKD3D_SHADER_CACHE_PATH "$cache/vkd3d"
    default_env __GL_SHADER_DISK_CACHE 1
    default_env __GL_SHADER_DISK_CACHE_PATH "$cache/nvidia"
    default_env __GL_SHADER_DISK_CACHE_SIZE 10737418240
    default_env __GL_SHADER_DISK_CACHE_SKIP_CLEANUP 1
    default_env MESA_SHADER_CACHE_DIR "$cache/mesa"
    default_env MESA_SHADER_CACHE_MAX_SIZE 10G

    # VIctory: its translations and pipeline library, and the title's saves,
    # outside the prefix (a prefix reset keeps them).
    default_env VICTORY_CACHE_DIR "$(to_win "$cache/cache-pareto")"
    default_env VICTORY_DATA_DIR "$(to_win "$data/data")"
    mkdir -p "$cache/cache-pareto"

    case "$mode" in
        run | wine)
            case "$OPT_PROFILE" in
                pareto-residency) profile_pareto ;;
                safe) profile_safe ;;
                none) ;;
            esac
            default_env VICTORY_LOG warn
            default_env WINEDEBUG -all
            ;;
        diag)
            case "$OPT_PROFILE" in
                pareto-residency) profile_pareto ;;
                safe) profile_safe ;;
                none) ;;
            esac
            default_env VICTORY_LOG info
            default_env WINEDEBUG "err+all,+loaddll"
            default_env VKD3D_DEBUG warn
            default_env VKD3D_SHADER_DEBUG warn
            default_env VKD3D_LOG_FILE "$LOG_DIR/vkd3d.log"
            default_env DXVK_LOG_LEVEL info
            default_env DXVK_LOG_PATH "$LOG_DIR"
            default_env PROTON_LOG 1
            default_env PROTON_LOG_DIR "$LOG_DIR"
            ;;
        diagnose)
            default_env VICTORY_LOG info
            default_env WINEDEBUG "err+all,+loaddll"
            default_env VKD3D_DEBUG warn
            default_env VKD3D_LOG_FILE "$LOG_DIR/vkd3d.log"
            default_env DXVK_LOG_LEVEL info
            default_env DXVK_LOG_PATH "$LOG_DIR"
            ;;
    esac
    local crumbs="$OPT_BREADCRUMBS"
    if [[ -z "$crumbs" && "$mode" == diag ]]; then crumbs=1; fi
    if [[ "$crumbs" == 1 ]]; then append_env VKD3D_CONFIG breadcrumbs ","; fi

    apply_gpu
    apply_nv
    apply_layers
    local kv
    for kv in "${OPT_SET[@]}"; do
        [[ "$kv" == *=* ]] || die "--set wants KEY=VALUE, not '$kv'"
        force_env "${kv%%=*}" "${kv#*=}"
    done
}

print_env() {
    local i
    for i in "${!ENV_KEYS[@]}"; do
        printf '%s=%q\n' "${ENV_KEYS[$i]}" "${ENV_VALS[$i]}"
    done
}

# ---------------------------------------------------------------- prefix --

PREFIX=""

ensure_prefix() {
    if [[ -f "$PREFIX/pfx/system.reg" ]]; then
        return
    fi
    info "making the Wine prefix in $PREFIX (once; this takes a minute)"
    mkdir -p "$PREFIX"
    if [[ "$OPT_DRY" == 1 ]]; then
        note "(dry run: not made)"
        return
    fi
    # Proton builds the prefix and installs vkd3d-proton and DXVK into it.
    local -a envs=()
    local i
    for i in "${!ENV_KEYS[@]}"; do envs+=("${ENV_KEYS[$i]}=${ENV_VALS[$i]}"); done
    if ! env "${envs[@]}" WINEDEBUG=-all python3 "$PROTON_DIR/proton" run cmd /c exit >"$PREFIX/creation.log" 2>&1; then
        warn "Proton reported an error while making the prefix (see $PREFIX/creation.log)"
    fi
    [[ -f "$PREFIX/pfx/system.reg" ]] || die "the prefix was not made: see $PREFIX/creation.log"
    if [[ ! -e "$PREFIX/pfx/dosdevices/z:" ]]; then
        warn "the prefix has no Z: drive: Linux paths cannot be passed; check $PREFIX/pfx/dosdevices"
    fi
}

# Microsoft's compiler in the prefix, for this process only.
apply_d3dcompiler() {
    [[ -n "$OPT_D3DCOMPILER" ]] || return 0
    [[ -f "$OPT_D3DCOMPILER" ]] || die "--d3dcompiler $OPT_D3DCOMPILER does not exist"
    local magic
    magic="$(head -c2 -- "$OPT_D3DCOMPILER")"
    [[ "$magic" == MZ ]] || die "--d3dcompiler $OPT_D3DCOMPILER is not a Windows DLL"
    local dest="$PREFIX/pfx/drive_c/windows/system32/d3dcompiler_47.dll"
    if [[ "$OPT_DRY" != 1 ]]; then
        mkdir -p "$(dirname -- "$dest")"
        cp -f -- "$OPT_D3DCOMPILER" "$dest"
    fi
    append_env WINEDLLOVERRIDES "d3dcompiler_47=n" ";"
    info "using Microsoft's d3dcompiler_47.dll ($OPT_D3DCOMPILER)"
}

# ---------------------------------------------------------------- launch --

# Runs a Windows program with the built environment; output to $1 too.
launch() {
    local logfile="$1"
    shift
    local -a envs=() cmd=()
    local i
    for i in "${!ENV_KEYS[@]}"; do envs+=("${ENV_KEYS[$i]}=${ENV_VALS[$i]}"); done
    case "$OPT_LAUNCHER" in
        proton) cmd=(python3 "$PROTON_DIR/proton" run "$@") ;;
        umu) cmd=(umu-run "$@"); envs+=("PROTONPATH=$PROTON_DIR" "GAMEID=umu-0") ;;
        wine)
            local files
            files="$(proton_files "$PROTON_DIR")"
            envs+=("WINEDLLOVERRIDES=d3d12,d3d12core,dxgi,d3d11,d3d10core=n,b;${WINEDLLOVERRIDES:-}"
                "WINEDLLPATH=$files/lib/wine:$files/lib64/wine:${WINEDLLPATH:-}"
                "WINEFSYNC=${WINEFSYNC:-1}")
            cmd=("$(proton_wine "$PROTON_DIR")" "$@")
            ;;
    esac
    if [[ -n "$LOG_DIR" ]]; then
        print_env >"$LOG_DIR/env.txt"
        printf '%q ' "${cmd[@]}" >"$LOG_DIR/command.txt"
        printf '\n' >>"$LOG_DIR/command.txt"
    fi
    if [[ "$OPT_DRY" == 1 ]]; then
        print_env
        printf '%q ' "${cmd[@]}"
        printf '\n'
        return 0
    fi
    verbose "running: ${cmd[*]}"
    local status=0
    if [[ -n "$logfile" ]]; then
        env "${envs[@]}" "${cmd[@]}" 2>&1 | tee "$logfile" || status=${PIPESTATUS[0]}
    else
        env "${envs[@]}" "${cmd[@]}" || status=$?
    fi
    return "$status"
}

new_log_dir() {
    local mode="$1" base="${OPT_LOG_DIR:-$VICTORY_HOME/logs}"
    LOG_DIR="$base/$(date +%Y%m%d-%H%M%S)-$mode"
    mkdir -p "$LOG_DIR"
    ln -sfn "$LOG_DIR" "$base/latest"
}

# What a run's log says about the things that leave a window white or
# black under Proton.
summarize() {
    local log="$1" status="$2"
    [[ -f "$log" ]] || return 0
    {
        printf 'exit status: %s\n' "$status"
        local pattern
        for pattern in "host platform" "host adapter" "presenting to" "first frame presented" "Present failed" \
            "two-plane composer" "no swap chain" "cannot present" "no argument clamp" "rewritten for Wine" \
            "a shader of ours" "device removed" "DEVICE_REMOVED" "no host D3D12 device" "panicked" "host GPU failure" \
            "no host pipeline library"; do
            local n
            n="$(grep -c -- "$pattern" "$log" || true)"
            if [[ "$n" != 0 ]]; then
                printf '%6s × %s\n' "$n" "$pattern"
                grep -m2 -- "$pattern" "$log" | cut -c1-300 | sed 's/^/         /'
            fi
        done
        if ! grep -q "first frame presented" "$log"; then
            printf '\nNo frame was presented: a white window is the window before any present.\n'
            printf 'Run "proton-run.sh diagnose" to test presentation without the title.\n'
        fi
    } | tee "$LOG_DIR/summary.txt" >&2
    local crashes
    crashes="$VICTORY_HOME/data/crashes.log"
    if [[ -f "$crashes" ]]; then cp -f -- "$crashes" "$LOG_DIR/" 2>/dev/null || true; fi
}

# -------------------------------------------------------------- commands --

cmd_run() {
    local mode="$1"
    select_proton
    select_exe "$mode"
    select_game "${POSITIONAL[0]:-}"
    check_outside_repo "$VICTORY_HOME"
    new_log_dir "$mode"
    build_env "$mode"
    default_env VICTORY_GAME_DIR "$(to_win "$(dirname -- "$GAME_EXE")")"
    ensure_prefix
    apply_d3dcompiler
    info "Proton $PROTON_VERSION ($PROTON_DIR)"
    info "VIctory  $VICTORY_BIN"
    info "game     $GAME_EXE ($OPT_CONSOLE, profile $OPT_PROFILE)"
    info "logs     $LOG_DIR"
    local console_arg
    console_arg="$OPT_CONSOLE"
    local status=0
    launch "$LOG_DIR/victory.log" "$(to_win "$VICTORY_BIN")" run "$(to_win "$GAME_EXE")" \
        --console "$console_arg" --execute "${PASSTHROUGH[@]}" || status=$?
    if [[ "$OPT_DRY" == 1 ]]; then return 0; fi
    summarize "$LOG_DIR/victory.log" "$status"
    return "$status"
}

# Linux-side facts for the report.
system_report() {
    printf '== Linux system ==\n'
    printf 'proton-run.sh %s, checkout %s\n' "$VERSION" "$(git -C "$ROOT" describe --always --dirty 2>/dev/null || echo unknown)"
    printf 'date: %s\n' "$(date -Is)"
    printf 'kernel: %s\n' "$(uname -srmv)"
    if [[ -f /etc/os-release ]]; then
        printf 'os: %s\n' "$(sed -n 's/^PRETTY_NAME=//p' /etc/os-release | tr -d '"')"
    fi
    printf 'session: %s, desktop %s, WAYLAND_DISPLAY=%s DISPLAY=%s\n' "${XDG_SESSION_TYPE:-?}" \
        "${XDG_CURRENT_DESKTOP:-?}" "${WAYLAND_DISPLAY:-}" "${DISPLAY:-}"
    if need lscpu; then lscpu | grep -E '^(Model name|CPU\(s\)|Flags)' | sed -E 's/^(Flags:).*(avx2).*/\1 ... \2 .../'; fi
    if need free; then free -h | sed 's/^/  /'; fi
    local maps
    maps="$(cat /proc/sys/vm/max_map_count 2>/dev/null || echo '?')"
    printf 'vm.max_map_count: %s' "$maps"
    if [[ "$maps" =~ ^[0-9]+$ ]] && ((maps < 1048576)); then
        printf '  WARN: below 1048576; large games under Wine can run out of mappings\n'
    else
        printf '\n'
    fi
    printf 'open files limit: soft %s, hard %s\n' "$(ulimit -Sn)" "$(ulimit -Hn)"
    printf '\n== GPUs ==\n'
    if need lspci; then lspci -nn | grep -Ei 'vga|3d controller|display controller' || true; fi
    if [[ -f /proc/driver/nvidia/version ]]; then sed 's/^/nvidia: /' /proc/driver/nvidia/version; fi
    if need nvidia-smi; then
        nvidia-smi --query-gpu=name,driver_version,memory.total,memory.used,pstate,pcie.link.gen.current,pcie.link.width.current \
            --format=csv 2>&1 | sed 's/^/  /'
    fi
    local p
    for p in /sys/module/nvidia_drm/parameters/modeset /sys/module/nvidia_drm/parameters/fbdev; do
        if [[ -r "$p" ]]; then printf '%s: %s\n' "$p" "$(cat "$p")"; fi
    done
    printf '\n== Vulkan ==\n'
    if need vulkaninfo; then
        local summary full
        summary="$(vulkaninfo --summary 2>&1 || true)"
        printf '%s\n' "$summary" | grep -E 'Vulkan Instance Version|deviceName|driverName|driverInfo|apiVersion|deviceType' | sed 's/^[[:space:]]*/  /'
        full="$(vulkaninfo 2>/dev/null || true)"
        local ext
        for ext in VK_NV_raw_access_chains VK_EXT_mesh_shader VK_EXT_descriptor_buffer VK_KHR_ray_tracing_pipeline \
            VK_EXT_shader_object VK_NV_device_diagnostic_checkpoints VK_EXT_device_fault VK_KHR_present_wait \
            VK_EXT_graphics_pipeline_library VK_KHR_maintenance5; do
            if grep -q -- "$ext" <<<"$full"; then printf '  %-40s present\n' "$ext"; else printf '  %-40s absent\n' "$ext"; fi
        done
    else
        printf 'vulkaninfo not installed (pacman -S vulkan-tools)\n'
    fi
    printf 'implicit layers:\n'
    local f
    for f in /usr/share/vulkan/implicit_layer.d/*.json /etc/vulkan/implicit_layer.d/*.json \
        "$HOME"/.local/share/vulkan/implicit_layer.d/*.json; do
        printf '  %s\n' "$f"
    done
    printf '\n== Proton ==\n'
    printf 'dir: %s\nversion: %s\n' "$PROTON_DIR" "$PROTON_VERSION"
    local files dll
    files="$(proton_files "$PROTON_DIR")"
    for dll in "$files/lib/wine/vkd3d-proton/x86_64-windows/d3d12core.dll" "$files/lib/wine/dxvk/x86_64-windows/dxgi.dll"; do
        if [[ -f "$dll" ]]; then
            printf '%s: %s\n' "${dll#"$files"/}" \
                "$(grep -aoE '(vkd3d-proton|dxvk)[-_ ]?v?[0-9]+\.[0-9]+[0-9A-Za-z.+-]*' "$dll" | head -n1 || echo 'version string not found')"
        fi
    done
    printf 'wine: %s\n' "$("$(proton_wine "$PROTON_DIR")" --version 2>/dev/null || echo unknown)"
    printf 'prefix: %s (%s)\n' "$PREFIX" "$(du -sh "$PREFIX" 2>/dev/null | cut -f1 || echo '?')"
    printf '\n== VIctory build ==\n'
    printf 'exe: %s\n' "$VICTORY_BIN"
    if need sha256sum; then printf 'sha256: %s\n' "$(sha256sum "$VICTORY_BIN" | cut -d' ' -f1)"; fi
    local buildinfo
    buildinfo="$(dirname -- "$VICTORY_BIN")/BUILDINFO.txt"
    if [[ -f "$buildinfo" ]]; then sed 's/^/  /' "$buildinfo"; fi
    printf '\n== Environment set for the run ==\n'
    print_env
}

cmd_diagnose() {
    select_proton
    select_exe diag
    new_log_dir diagnose
    build_env diagnose
    ensure_prefix
    apply_d3dcompiler
    local report="$LOG_DIR/diagnose-report.txt" inner="$LOG_DIR/victory-diagnose.txt"
    info "diagnosing with Proton $PROTON_VERSION and $VICTORY_BIN"
    system_report >"$report" 2>&1
    local status=0
    local -a args=(diagnose --out "$(to_win "$inner")")
    if [[ "$OPT_NO_WINDOW" == 1 ]]; then args+=(--no-window); fi
    launch "$LOG_DIR/victory-diagnose.log" "$(to_win "$VICTORY_BIN")" "${args[@]}" || status=$?
    if [[ "$OPT_DRY" == 1 ]]; then return 0; fi
    {
        printf '\n'
        if [[ -f "$inner" ]]; then
            cat "$inner"
        else
            printf '== victory diagnose ==\nno report was written (exit status %s); its output:\n' "$status"
            tail -n 200 "$LOG_DIR/victory-diagnose.log" 2>/dev/null || true
        fi
        printf '\n== victory diagnose exit status: %s ==\n' "$status"
        if [[ -f "$LOG_DIR/vkd3d.log" ]]; then
            printf '\n== vkd3d-proton log (last 120 lines) ==\n'
            tail -n 120 "$LOG_DIR/vkd3d.log"
        fi
        local d
        for d in "$LOG_DIR"/*_dxgi.log; do
            printf '\n== %s (last 60 lines) ==\n' "$(basename -- "$d")"
            tail -n 60 "$d"
        done
    } >>"$report"
    info "report: $report"
    grep -E '^(FAIL|WARN)' "$report" | sed 's/^/   /' >&2 || true
    grep -m1 -E '^VIctory diagnose' "$report" >&2 || true
    return "$status"
}

cmd_list() {
    local list
    list="$(find_protons)"
    if [[ -z "$list" ]]; then
        warn "no Proton found"
        return 1
    fi
    printf '%s\n' "$list" | awk -F'\t' '{printf "%-28s %s\n", $2, $1}'
}

cmd_info() {
    select_proton
    select_exe run
    LOG_DIR="${OPT_LOG_DIR:-$VICTORY_HOME/logs}/(per run)"
    build_env "${POSITIONAL[0]:-run}"
    printf 'Proton:   %s (%s)\nprefix:   %s\nvictory:  %s\nhome:     %s\nlauncher: %s\n\n' \
        "$PROTON_DIR" "$PROTON_VERSION" "$PREFIX" "$VICTORY_BIN" "$VICTORY_HOME" "$OPT_LAUNCHER"
    print_env
}

cmd_wine() {
    ((${#POSITIONAL[@]})) || die "wine: give a program, e.g. 'wine winecfg'"
    select_proton
    build_env wine
    ensure_prefix
    apply_d3dcompiler
    launch "" "${POSITIONAL[@]}"
}

cmd_reset() {
    [[ -d "$PREFIX" ]] || {
        info "no prefix at $PREFIX"
        return 0
    }
    case "$PREFIX" in "" | / | "$HOME" | "$HOME/") die "refusing to delete $PREFIX" ;; esac
    info "deleting the Wine prefix $PREFIX (caches and saves in $VICTORY_HOME stay)"
    [[ "$OPT_DRY" == 1 ]] || rm -rf -- "$PREFIX"
}

main() {
    parse_args "$@"
    PREFIX="$(realpath -m -- "${OPT_PREFIX:-$VICTORY_HOME/prefix}")"
    check_deps
    case "${COMMAND:-}" in
        run) cmd_run run ;;
        diag) cmd_run diag ;;
        diagnose) cmd_diagnose ;;
        list-proton) cmd_list ;;
        info) cmd_info ;;
        wine) cmd_wine ;;
        reset-prefix) cmd_reset ;;
        logs) realpath -- "${OPT_LOG_DIR:-$VICTORY_HOME/logs}/latest" ;;
        help | "") usage ;;
        *) die "unknown command '$COMMAND' (see --help)" ;;
    esac
}

main "$@"
