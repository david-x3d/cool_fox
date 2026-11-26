# Proton compatibility: what was changed, why, and what is still unknown

This fork (cool_fox, the codec_d Series S / pareto-residency build) runs on
Linux through Proton: `victory.exe` is a Windows program, Proton's Wine runs
it, vkd3d-proton turns its Direct3D 12 into Vulkan and DXVK provides DXGI.
This file lists every change made for that, the evidence behind each, and
what could not be verified.

**What was and was not tested.** The work was done in a cloud container with
no GPU, no Proton, no Steam and no game files. Everything below marked
*verified* was verified there (unit tests, type checks for the Windows target,
static checks against Wine's real DLL export tables, the launcher against a
stub Proton) or by the GitHub Actions jobs (`.github/workflows/build.yml`:
the native and cross builds, the Windows tests and `victory diagnose` on the
runner's WARP adapter). **Nothing was run on an NVIDIA GPU, under Proton, or
with the title.** Whether the white window is gone is not known until
`scripts/proton-run.sh diagnose` and a run on the target machine say so.

### CI results (GitHub Actions, run 45789879794, 2026-11-26)

- `victory.exe` cross-compiled and linked with cargo-xwin on Ubuntu, release
  and diagnostics builds (artifacts `victory-proton-release`,
  `victory-proton-diag`); the native MSVC build compiled on Windows.
- On the Windows runner (no GPU: the WARP software adapter, Microsoft's
  compiler), `victory diagnose` with `VICTORY_HLSL_PORTABLE=1` — the code
  path Wine takes: every shader compiled from its rewritten source, root
  signatures built from their strings — passed every check: all 16 host
  shaders compiled, 9 root signatures built from strings, every pipeline
  made, and the Series S composite drawn with them read back exactly as
  expected (`[127, 128, 0, 255]` for red under half-covering green). As
  written, and with a window: 30 flip-model presents succeeded and the back
  buffer read back as drawn.
- Linux: shellcheck, the launcher test against a stub Proton (24 checks),
  `victory-compat` tests and clippy, the translator's host-independent tests,
  the asset policy.

This shows the rewritten shaders are valid HLSL that does the same thing and
that the root signatures built in code match; it does not show that
vkd3d-shader accepts them, nor anything about NVIDIA or Proton.

## The white window: what it means and what was found

A window that stays white under Wine is a window nothing was ever presented
to: Wine paints the window class's background until the first Vulkan present
reaches it. So the question is why no frame reached the title's window. The
code was searched for every way that can happen under Proton but not on
Windows. Found, and fixed:

| # | Cause | Effect under Proton | Status |
|---|---|---|---|
| 1 | Every host shader of ours (HLSL compiled at run time with `D3DCompile`) uses `RWByteAddressBuffer` methods and/or relies on an embedded `[RootSignature]`. Under Wine `D3DCompile` is vkd3d-shader's compiler, which has neither (upstream VIctory measured this on Proton Experimental 11). | No **Series S two-plane composite** (the pareto-residency profile runs Series S, so every frame goes through it), no indirect-argument clamp (every indirect draw and dispatch dropped), no depth-plane pass, no card-side compare/scatter/awake passes, no ambient pass. | Fixed. Verified: the rewrite and the root-signature parser have unit tests over every shader in the tree; on Windows CI every rewritten shader compiles with Microsoft's compiler and every root-signature string serializes through D3D12; `VICTORY_HLSL_PORTABLE=1 victory diagnose` runs the whole Wine path on WARP. Not verified: vkd3d-shader itself (not reachable from the cloud environment). |
| 2 | The shader translator ended programs in several `ret` blocks. dxil-spirv (vkd3d-proton) cannot structure a loop left both by a break and a return and writes invalid SPIR-V (upstream 45aceea, seen as a crash in `vkCreateGraphicsPipelines` on RADV). | Invalid SPIR-V: a driver crash, a failed pipeline or a lost device, on any vendor. | Fixed: one returning block per program, asserted at the end of every lowering in debug builds (exercised by the Windows test suite). Not verified on NVIDIA. |
| 3 | `CreatePipelineLibrary` with an empty blob got the windows crate's dangling non-null pointer, which vkd3d-proton refuses (upstream e5a8c2f). | No pipeline library: every pipeline recompiled every run (long first frames). | Fixed. |
| 4 | `WSAConnectByList` and `GetAddrInfoExA` are not exported by Wine's `ws2_32`; the HLE forwarded to them through `host!`, which panics (upstream d469fe9). | The process ends if the title calls them. | Fixed (the call fails as unsupported / name not found). Verified against Wine 9.0's export tables: these two are the only host functions of the HLE missing there, out of 76. |
| 5 | The swap chain went on the first visible top-level window of the process in Z order. | If anything else of the process is a visible top-level window under Wine, frames go there and the title's window stays white. | Fixed: the HLE's `CreateWindowEx` notes the title's top-level windows; the presenter uses the newest visible one (falls back to the old search). The window used is logged. |
| 6 | `Present`'s result was ignored and nothing said whether a frame was ever presented. | A white window could not be told apart from a failing present or a device loss. | Fixed: the first presented frame is logged (`first frame presented`), failing presents are logged with the device's removal reason, and the launcher's run summary says "No frame was presented" when the log has none. |
| 7 | A composer that failed to build was rebuilt every frame (a compile per frame). | Slow frames, log noise. | Fixed: built once; the failure is logged once as an error. |
| 8 | The host device went on the default adapter. | With the Ryzen 7000 iGPU enabled in the firmware, the default Vulkan/DXGI adapter can be the iGPU (no mesh shaders, little memory). | `VICTORY_ADAPTER=<name>` picks an adapter; the launcher sets it, `VKD3D_FILTER_DEVICE_NAME` and `DXVK_FILTER_DEVICE_NAME` to `NVIDIA` automatically when `lspci` shows an NVIDIA card and another GPU. The adapter in use is logged. |

Which of these produced the white window on the target machine is not
known. Causes 1 and 2 are the strongest candidates (1 removes the Series S
display path entirely; 2 can stop the device before the first present).

## Changes, by place

**`crates/victory-compat` (new, platform-neutral, tested on Linux).**
- `platform`: Wine detection through `ntdll`'s `wine_get_version`,
  `wine_get_build_id`, `wine_get_host_version`; Proton's version from the
  launcher (`VICTORY_PROTON_VERSION`) or `STEAM_COMPAT_DATA_PATH`;
  `wine_fixes()` with the `VICTORY_WINE_FIXES=auto|0|1` switch. Every Wine
  check in the tree now asks here (the old one in `xmem` delegates).
- `rootsig`: a parser for HLSL root signature strings (`RootFlags`,
  `RootConstants`, `CBV/SRV/UAV`, `DescriptorTable` ranges, `StaticSampler`
  with every field), and `blob_has_root_signature` (the DXBC `RTS0` part).
- `hlsl`: `wine_portable(source)` rewrites `(RW)ByteAddressBuffer` to
  `(RW)StructuredBuffer<uint>` — the same bytes at `index = byte >> 2` —
  with `Load/Load2-4`, `Store/Store2-4`, `Interlocked*`, `GetDimensions`
  and arrays of buffers, and strips `[RootSignature]` attributes. Comments,
  strings and preprocessor lines are left alone; forms it cannot rewrite
  make it decline rather than guess.

**`crates/victory-gpu/src/hlsl.rs` (new).** `compile` tries the source as
written (on Windows nothing changes: same compiler, same bytes), then the
Wine rewrite; `root_signature` uses the blob's root signature when it has
one, else builds it from the string (root signature 1.1; flags left out are
given 1.0's volatile meaning, the most permissive). Every compile's outcome is
recorded for the diagnose report. All runtime compile sites use it: the
composite, the depth-plane pass, the indirect clamp and its batched variant,
card compare, upload check, scatter, awake, ambient, in-place, replay merge,
and the tests.

**Translator (`victory-shader`).** One returning block (see 2 above).

**GPU runtime.** Pipeline library null blob (3); present results and first
present (6); composer built once (7); `VICTORY_ADAPTER` and adapter logging
(8); present to the title's window (5); `VICTORY_SHOW_TARGET` in diagnostics
builds (from upstream 9823139: presents an intermediate render target, to
tell "nothing renders" from "the final composite is wrong").

**HLE.** `WSAConnectByList`, `GetAddrInfoExA` (4); the title's windows are
noted for the presenter (5); the DXIL-hash refusal test is skipped under
Wine (upstream 4782660: vkd3d-proton does not check container hashes).

**`victory diagnose` (new command, `victory-gpu/src/selftest.rs`).** Without
the title and on a device of its own: Wine/Proton and the DLLs actually
loaded (`d3d12.dll`, `d3d12core.dll`, `dxgi.dll`, `d3dcompiler_47.dll`),
RAM, the steering environment, adapters with memory budgets and which one
the runtime takes, D3D12 features against what the translator needs (shader
model 6.6, mesh shaders, wave ops, binding tier 3, root signature 1.1),
every runtime host shader (compiled, root signature, pipeline), the Series S
composite drawn off screen and checked pixel by pixel, a flip-model swap
chain presented to with back buffers read back and frame times measured, GPU
fence and `WaitOnAddress` round trips, and the device's removal state at the
end. Exit code 1 if anything failed.

**Linux tooling.** `scripts/proton-run.sh`, `scripts/build-release.sh`,
`scripts/build-diag.sh`, `scripts/install-deps-arch.sh`,
`tests/proton-run/selftest.sh`, `.github/workflows/build.yml` (see
[linux-proton.md](linux-proton.md)).

## Upstream `Slaktarn700/VIctory` `proton-fixes`, commit by commit

| Commit | What | Here |
|---|---|---|
| 4828716 | Indirect clamp built with Wine's compiler (structured buffers, root signature in code) | Generalised: every host shader, automatically, without changing the Windows bytecode |
| e5a8c2f | Empty pipeline library with a null blob | Ported |
| d469fe9 | `WSAConnectByList`, `GetAddrInfoExA` missing in Wine | Ported (adapted to this fork's `blocked_lookup`) |
| 4782660 | DXIL hash test skipped under Wine | Ported |
| 45aceea | One returning block per program | Ported, plus the counted-dispatch early-out and a debug assertion |
| 6f732b6 | Mirror heap slots the title writes into its own memory | Not needed: this fork re-reads title heap records as bytes and compares them (`Copied::changes`, commit 44629de) |
| c69bd9a | Root SRVs as bounded one-view tables | Already here (`bounded_root_srvs`, on by default) |
| 4f9aa10, 27eefe4 | Write-watch askings once per submission under Wine | Covered by this fork's own per-submission asking (`ask_ahead` / `ask_once`), on every platform |
| 9823139 | `VICTORY_SHOW_TARGET` | Ported (diagnostics builds) |
| 45e24f9 | Debug pixel shader, and as a fallback for untranslatable pixel shaders | Not ported: the fallback draws slope-coloured surfaces in place of the title's in every build, which hides failures rather than reporting them |
| 0496398 | `VICTORY_PIPELINE_WAIT_MS` | Already here |
| 993dff8 | Heap refresh inside the submission lock | Not applicable (belongs to 6f732b6) |
| b7cc788, 2115124 | Docs, a short `proton-run.sh` | Replaced by the launcher and docs here |

## `VK_NV_raw_access_chains`: disabled or not?

Not by default. vkd3d-proton uses `VK_NV_raw_access_chains` on NVIDIA only
(upstream's testing was all on AMD, where it does not exist), for
byte-address and structured buffer access. With it, dxil-spirv hands the
driver the **alignment operand** of each DXIL `rawBufferLoad/Store`; a
translator that declared more alignment than its addresses have would read
wrong data on NVIDIA alone. Every `rawBufferLoad`/`rawBufferStore` this
translator emits declares an alignment of 4 (checked at every emission site
in `emit/lower.rs` and `emit/intersect.rs`), which every dword access
satisfies. So there is no known reason to disable it, and disabling it costs
performance on NVIDIA. It stays available for A/B testing:
`proton-run.sh --nv raw-access-chains run ...` (sets
`VKD3D_DISABLE_EXTENSIONS=VK_NV_raw_access_chains` for that process only).
If a run with it disabled renders and one without does not, that is a
driver or dxil-spirv issue worth reporting with the logs `diag` writes.

The other `--nv` switches are likewise for A/B tests, none on by default:
`descriptor-buffer` (vkd3d-proton without `VK_EXT_descriptor_buffer`; this
fork's descriptor heaps then fall back from 4M to the 1M-view size it probes
for), `single-queue` (vkd3d-proton on one queue, for synchronization
questions), `no-upload-hvv` (no host-visible VRAM for upload heaps).

## Checked and found fine

- **Linked Windows API.** The 218 function names the code uses that
  `windows`/`windows-sys` link were looked up in Wine 9.0's DLLs. All the
  program imports are there (the memory and wait functions, such as
  `VirtualAlloc2`, `MapViewOfFile3` and `WaitOnAddress`, through Wine's
  API-set mapping to `kernelbase.dll`); the only misses were names the HLE
  defines itself, `DxcCreateInstance` (loaded at run time) and the two
  `ws2_32` functions of item 4. Proton's Wine is newer.
- **Descriptor heaps.** Host view heaps are sized by probing what the device
  takes (4M, 2M, then 1M views) and shaders clamp indices to the last slot,
  so a vkd3d-proton limit on NVIDIA degrades to a smaller heap rather than a
  failure.
- **Wave size.** NVIDIA reports 32-lane waves; the translator already lowers
  console wave64 programs for them.

## Remaining uncertainties (need the target machine)

1. Whether Proton Experimental's vkd3d-shader compiles the rewritten HLSL.
   Microsoft's compiler does; vkd3d-shader's HLSL support could not be
   tested here. `victory diagnose` reports each shader as "as written",
   "rewritten for Wine's compiler" or "failed", with the compiler's message.
   If one fails, `proton-run.sh --d3dcompiler /path/to/d3dcompiler_47.dll`
   (your own 64-bit copy of Microsoft's compiler, e.g. from a Windows
   install or the Windows SDK) puts it in the prefix and makes Wine use it
   for that run, the same compiler as on Windows.
2. Root descriptors read the same words through a rewritten structured
   buffer as through a byte address buffer (they are GPU addresses with no
   view, so this holds by construction). Every runtime shader of ours binds
   its byte address buffers that way; only test shaders bind them through
   descriptor tables, where a structured declaration over a raw view relies
   on vkd3d-proton treating both alike. The diagnose pixel test covers the
   composite; the compute passes are only compiled and made there.
3. Whether the translated title shaders produce valid SPIR-V on NVIDIA in
   every case: the single-exit fix addresses the known case; others would
   show as pipeline creation errors in the `diag` log
   (`VKD3D_SHADER_DEBUG`).
4. Device loss on NVIDIA: `diag` turns on vkd3d-proton breadcrumbs, which
   name the command that was running.
5. Performance: Wine emulates write watching page by page; this fork already
   asks once per submission, but the title's frame times under Proton on an
   RTX 4090 are unmeasured.
6. The NVIDIA driver 620.73.04 and the Proton Experimental build in use on
   the target machine are both newer than anything known here.
