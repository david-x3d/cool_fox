#!/usr/bin/env bash
# Tests scripts/proton-run.sh against a stand-in Steam and Proton (a stub
# `proton` script that records how it was called), with no Wine, GPU or
# game: Proton discovery and choice, Linux→Windows paths (with spaces), the
# pareto-residency settings against Play-VIctory.cmd, the user's own values
# winning, the NVIDIA and layer switches, the iGPU choice, the diagnose
# report, and refusals.
#
#   tests/proton-run/selftest.sh
# Checks are strings `eval`ed later (SC2016), over variables they read
# (SC2034).
# shellcheck disable=SC2016,SC2034
set -euo pipefail
ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)"
RUN="$ROOT/scripts/proton-run.sh"
WORK="$(mktemp -d)"
trap 'rm -rf -- "$WORK"' EXIT

fails=0
ok() { printf 'ok    %s\n' "$1"; }
bad() {
    printf 'FAIL  %s\n' "$1"
    fails=$((fails + 1))
}
check() { if eval "$2"; then ok "$1"; else bad "$1"; fi; }

export HOME="$WORK/home" STUB_OUT="$WORK/out"
unset XDG_DATA_HOME VICTORY_HOME PROTON VICTORY_EXE VICTORY_GAME_DIR
mkdir -p "$STUB_OUT" "$WORK/bin" "$WORK/game dir/with space"
common="$HOME/.local/share/Steam/steamapps/common"

make_proton() {
    local dir="$common/$1"
    mkdir -p "$dir/files/bin"
    printf '%s\n' "$2" >"$dir/version"
    cat >"$dir/proton" <<'EOF'
#!/usr/bin/env python3
import json, os, sys
data = os.environ["STEAM_COMPAT_DATA_PATH"]
os.makedirs(os.path.join(data, "pfx", "dosdevices"), exist_ok=True)
open(os.path.join(data, "pfx", "system.reg"), "a").close()
z = os.path.join(data, "pfx", "dosdevices", "z:")
if not os.path.lexists(z):
    os.symlink("/", z)
keep = ("VICTORY", "VKD3D", "DXVK", "WINE", "STEAM", "Steam", "__GL", "PROTON", "VK_", "MESA", "DISABLE")
rec = {"proton": os.path.dirname(os.path.abspath(__file__)), "argv": sys.argv[1:],
       "env": {k: v for k, v in os.environ.items() if k.startswith(keep)}}
with open(os.path.join(os.environ["STUB_OUT"], "calls.jsonl"), "a") as f:
    f.write(json.dumps(rec) + "\n")
if "diagnose" in sys.argv:
    out = sys.argv[sys.argv.index("--out") + 1].replace("Z:", "").replace("\\", "/")
    open(out, "w").write("VIctory diagnose - 1 passed, 0 warnings, 0 failed\n== Host ==\nPASS  stub\n")
print("first frame presented (stub)")
EOF
    chmod +x "$dir/proton"
    printf '#!/bin/sh\necho wine-stub\n' >"$dir/files/bin/wine"
    chmod +x "$dir/files/bin/wine"
}
make_proton "Proton 9.0 (Beta)" "1720000000 proton-9.0-4"
make_proton "Proton - Experimental" "1731427123 experimental-11.0-20261112"
printf 'MZ' >"$WORK/game dir/with space/game_scarlett_master.exe"
printf '<Game/>' >"$WORK/game dir/with space/MicrosoftGame.config"
printf 'MZ' >"$WORK/victory.exe"
cat >"$WORK/bin/lspci" <<'EOF'
#!/bin/sh
echo '01:00.0 VGA compatible controller [0300]: NVIDIA Corporation AD102 [GeForce RTX 4090] [10de:2684]'
echo '13:00.0 VGA compatible controller [0300]: Advanced Micro Devices, Inc. [AMD/ATI] Raphael [1002:164e]'
EOF
chmod +x "$WORK/bin/lspci"
export PATH="$WORK/bin:$PATH"
GAME="$WORK/game dir/with space"

# The newest call's field, by a Python expression over `r`.
last() { python3 -c "import json,sys; r=json.loads(open(sys.argv[1]).read().splitlines()[-1]); print($1)" "$STUB_OUT/calls.jsonl"; }

list="$("$RUN" list-proton)"
check "both Protons are listed" '[[ $(wc -l <<<"$list") == 2 ]]'

"$RUN" --exe "$WORK/victory.exe" run "$GAME" -- --unimplemented zero >"$WORK/run.out" 2>&1 || bad "run exited non-zero: $(tail -n3 "$WORK/run.out")"
check "Proton - Experimental is the default" '[[ "$(last "r[\"proton\"]")" == *"Proton - Experimental" ]]'
check "the prefix is made first" '[[ "$(python3 -c "import json;print(json.loads(open(\"$STUB_OUT/calls.jsonl\").readline())[\"argv\"])")" == *cmd* ]]'
argv="$(last 'chr(10).join(r["argv"])')"
check "victory.exe is passed as a Windows path" 'grep -qxF "Z:${WORK//\//\\}\\victory.exe" <<<"$argv"'
check "the game path keeps its spaces" 'grep -qxF "Z:${GAME//\//\\}\\game_scarlett_master.exe" <<<"$argv"'
check "Series S and --execute, as Play-VIctory.cmd" 'grep -qx -- "series-s" <<<"$argv" && grep -qx -- "--execute" <<<"$argv"'
check "arguments after -- reach victory" '[[ "$(tail -n2 <<<"$argv" | tr "\n" " ")" == "--unimplemented zero " ]]'
parity="$(python3 - "$ROOT/Play-VIctory.cmd" "$STUB_OUT/calls.jsonl" <<'EOF'
import json, re, sys
cmd = dict(re.findall(r'if not defined (VICTORY_\w+) set "\1=([^"]*)"', open(sys.argv[1]).read()))
for k in ("VICTORY_CACHE_DIR", "VICTORY_GAME_DIR"):
    cmd.pop(k, None)
env = json.loads(open(sys.argv[2]).read().splitlines()[-1])["env"]
bad = {k: (v, env.get(k)) for k, v in cmd.items() if env.get(k) != v}
print(f"{len(cmd)} {bad}")
EOF
)"
check "every Play-VIctory.cmd switch has its value ($parity)" '[[ "$parity" == "19 {}" ]]'
check "caches persist outside the prefix" '[[ "$(last "r[\"env\"][\"VKD3D_SHADER_CACHE_PATH\"]")" == "$HOME/.local/share/victory/cache/vkd3d" ]]'
check "the NVIDIA card is chosen beside an iGPU" '[[ "$(last "r[\"env\"].get(\"VKD3D_FILTER_DEVICE_NAME\")")" == NVIDIA ]]'
check "no global Vulkan layer switch by default" '[[ "$(last "r[\"env\"].get(\"VK_LOADER_LAYERS_DISABLE\")")" == None ]]'
check "a run's log and summary are kept" '[[ -f "$HOME/.local/share/victory/logs/latest/victory.log" && -f "$HOME/.local/share/victory/logs/latest/summary.txt" ]]'

VICTORY_THIN=0 "$RUN" --proton 9.0 --gpu none --nv raw-access-chains,no-upload-hvv --disable-layer implicit \
    --set VICTORY_TEST_SET=bar --exe "$WORK/victory.exe" diag "$GAME/game_scarlett_master.exe" >/dev/null 2>&1 || bad "diag exited non-zero"
check "--proton picks by name" '[[ "$(last "r[\"proton\"]")" == *"Proton 9.0 (Beta)" ]]'
check "the user's own value wins" '[[ "$(last "r[\"env\"][\"VICTORY_THIN\"]")" == 0 ]]'
check "--nv raw-access-chains" '[[ "$(last "r[\"env\"][\"VKD3D_DISABLE_EXTENSIONS\"]")" == VK_NV_raw_access_chains ]]'
check "diag turns breadcrumbs on, --nv adds to VKD3D_CONFIG" '[[ "$(last "r[\"env\"][\"VKD3D_CONFIG\"]")" == breadcrumbs,no_upload_hvv ]]'
check "--disable-layer implicit" '[[ "$(last "r[\"env\"][\"VK_LOADER_LAYERS_DISABLE\"]")" == "~implicit~" ]]'
check "--gpu none sets no filter" '[[ "$(last "r[\"env\"].get(\"VKD3D_FILTER_DEVICE_NAME\")")" == None ]]'
check "--set KEY=VALUE" '[[ "$(last "r[\"env\"].get(\"VICTORY_TEST_SET\")")" == bar ]]'
check "diag logs vkd3d-proton to the run's folder" '[[ "$(last "r[\"env\"][\"VKD3D_LOG_FILE\"]")" == "$HOME/.local/share/victory/logs/"*-diag/vkd3d.log ]]'

printf 'MZfake' >"$WORK/d3dcompiler_47.dll"
"$RUN" --d3dcompiler "$WORK/d3dcompiler_47.dll" --exe "$WORK/victory.exe" run "$GAME" >/dev/null 2>&1 || bad "run --d3dcompiler exited non-zero"
check "--d3dcompiler overrides for this process" '[[ "$(last "r[\"env\"].get(\"WINEDLLOVERRIDES\")")" == "d3dcompiler_47=n" ]]'
check "--d3dcompiler copies the DLL into the prefix" '[[ -f "$HOME/.local/share/victory/prefix/pfx/drive_c/windows/system32/d3dcompiler_47.dll" ]]'
"$RUN" --exe "$WORK/victory.exe" diagnose >/dev/null 2>&1 || bad "diagnose exited non-zero"
report="$HOME/.local/share/victory/logs/latest/diagnose-report.txt"
check "diagnose writes one report with both halves" 'grep -q "^== Linux system ==" "$report" && grep -q "^VIctory diagnose" "$report"'

if VICTORY_HOME="$ROOT/cache" "$RUN" --exe "$WORK/victory.exe" run "$GAME" >/dev/null 2>&1; then
    bad "a VICTORY_HOME inside the repository is refused"
else
    ok "a VICTORY_HOME inside the repository is refused"
fi
if "$RUN" --exe "$WORK/victory.exe" --nv bogus run "$GAME" >/dev/null 2>&1; then bad "unknown --nv refused"; else ok "unknown --nv refused"; fi
if HOME="$WORK/empty" "$RUN" --exe "$WORK/victory.exe" run "$GAME" >/dev/null 2>&1; then bad "no Proton is an error"; else ok "no Proton is an error"; fi

if ((fails)); then
    printf '\n%s failed\n' "$fails"
    exit 1
fi
printf '\nall passed\n'
