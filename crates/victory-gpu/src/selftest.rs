//! `victory diagnose`: what this host can do, tested without the title.
//!
//! On a device of its own (not the runtime's), with no game files, it
//! checks the things a run depends on and that differ under Proton:
//!
//! - the host: Windows or Wine/Proton, the D3D12/DXGI/compiler DLLs loaded,
//!   memory, the environment that steers vkd3d-proton and DXVK;
//! - the adapters, which one `D3D12CreateDevice` takes by default, their
//!   memory budgets;
//! - the device's features against what the translator needs (shader
//!   model 6.6, mesh shaders, waves, binding tier 3);
//! - every host shader of ours: compiled (as written or rewritten for
//!   Wine's compiler), its root signature, its pipeline;
//! - the Series S display composite drawn off screen and read back, pixel
//!   checked;
//! - a window presented to through a flip-model swap chain, the back buffer
//!   read back before each present is checked, frame times measured;
//! - GPU fences and `WaitOnAddress` wake-ups, timed.
//!
//! Every check says PASS, WARN, FAIL or INFO; nothing here claims more than
//! it measured.

use std::fmt::Write as _;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::HANDLE;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::{Interface, PCSTR, s};

/// What to run.
#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// The windowed present test (a window opens for a few seconds).
    pub window: bool,
    /// Frames presented in it.
    pub frames: u32,
}

impl Default for Options {
    fn default() -> Self {
        Options { window: true, frames: 180 }
    }
}

/// The report, and how many checks failed or warned.
pub struct Report {
    pub text: String,
    pub failed: usize,
    pub warned: usize,
}

struct Out {
    text: String,
    failed: usize,
    warned: usize,
    passed: usize,
}

impl Out {
    fn section(&mut self, name: &str) {
        let _ = write!(self.text, "\n== {name} ==\n");
    }
    fn line(&mut self, kind: &str, text: impl AsRef<str>) {
        match kind {
            "FAIL" => self.failed += 1,
            "WARN" => self.warned += 1,
            "PASS" => self.passed += 1,
            _ => {}
        }
        let _ = writeln!(self.text, "{kind:4}  {}", text.as_ref());
    }
    fn info(&mut self, text: impl AsRef<str>) {
        self.line("INFO", text);
    }
    fn check(&mut self, ok: bool, pass: impl AsRef<str>, fail: impl AsRef<str>) -> bool {
        if ok {
            self.line("PASS", pass);
        } else {
            self.line("FAIL", fail);
        }
        ok
    }
}

/// Runs every check; never panics on a missing capability.
pub fn run(options: Options) -> Report {
    let mut o = Out { text: String::new(), failed: 0, warned: 0, passed: 0 };
    let started = Instant::now();
    host_section(&mut o);
    let device = adapters_section(&mut o);
    if let Some(device) = &device {
        features_section(&mut o, device);
        let queue = queue(device);
        match &queue {
            Ok(q) => {
                shaders_section(&mut o, device);
                composite_section(&mut o, device, q);
                if options.window {
                    present_section(&mut o, device, q, options.frames.max(10));
                } else {
                    o.section("Presentation");
                    o.info("skipped (--no-window)");
                }
                sync_section(&mut o, device, q);
            }
            Err(e) => {
                o.section("Queue");
                o.line("FAIL", format!("no direct command queue: {e}"));
            }
        }
        o.section("Device state at the end");
        // SAFETY: a plain query.
        match unsafe { device.GetDeviceRemovedReason() } {
            Ok(()) => o.line("PASS", "the device was not removed"),
            Err(e) => o.line("FAIL", format!("the device was removed: {e} ({:#x})", e.code().0)),
        }
    }
    o.section("Host HLSL (all compiles of this run)");
    for line in crate::hlsl::report().lines() {
        o.info(line);
    }
    let head = format!(
        "VIctory diagnose — {} passed, {} warnings, {} failed ({:.1} s)\nversion {}, translator {}\n",
        o.passed,
        o.warned,
        o.failed,
        started.elapsed().as_secs_f64(),
        env!("CARGO_PKG_VERSION"),
        &env!("VICTORY_TRANSLATOR")[..12],
    );
    Report { text: head + &o.text, failed: o.failed, warned: o.warned }
}

fn host_section(o: &mut Out) {
    o.section("Host");
    o.info(victory_compat::platform::summary());
    if let Some(w) = victory_compat::platform::wine() {
        o.info(format!("Wine version {} build \"{}\", host kernel {} {}", w.version, w.build, w.host, w.release));
    }
    for dll in ["d3d12.dll", "d3d12core.dll", "dxgi.dll", "d3dcompiler_47.dll", "dxil.dll", "dxcompiler.dll"] {
        o.info(format!("{dll:20} {}", module_path(dll).unwrap_or_else(|| "(not loaded)".into())));
    }
    let cpu = [("avx2", std::arch::is_x86_feature_detected!("avx2")), ("bmi2", std::arch::is_x86_feature_detected!("bmi2"))];
    for (name, has) in cpu {
        o.check(has, format!("CPU has {name}"), format!("CPU lacks {name} (required)"));
    }
    o.info(format!("logical processors: {}", std::thread::available_parallelism().map_or(0, |n| n.get())));
    memory_lines(o);
    let mut env: Vec<(String, String)> = std::env::vars()
        .filter(|(k, _)| {
            ["VKD3D_", "DXVK_", "PROTON_", "WINE", "VICTORY_", "__GL_", "__NV_", "STEAM_COMPAT_", "VK_"].iter().any(|p| k.starts_with(p))
        })
        .collect();
    env.sort();
    if env.is_empty() {
        o.info("no VKD3D_/DXVK_/PROTON_/WINE*/VICTORY_/VK_ variables set");
    }
    for (k, v) in env {
        o.info(format!("env {k}={v}"));
    }
}

fn memory_lines(o: &mut Out) {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    // SAFETY: a sized structure of ours.
    if unsafe { GlobalMemoryStatusEx(&mut m) } != 0 {
        let gb = |b: u64| b as f64 / (1u64 << 30) as f64;
        o.info(format!(
            "RAM {:.1} GB, {:.1} GB free; commit limit {:.1} GB, {:.1} GB free",
            gb(m.ullTotalPhys),
            gb(m.ullAvailPhys),
            gb(m.ullTotalPageFile),
            gb(m.ullAvailPageFile)
        ));
        if m.ullTotalPhys < 30 << 30 {
            o.line("WARN", "less than 32 GB of RAM: the title's world needs much more than its menus (README)");
        }
    }
}

fn module_path(dll: &str) -> Option<String> {
    use windows::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW};
    let wide: Vec<u16> = dll.encode_utf16().chain([0]).collect();
    // SAFETY: a NUL-terminated name; a buffer of ours.
    unsafe {
        let module = GetModuleHandleW(windows::core::PCWSTR(wide.as_ptr())).ok()?;
        let mut buf = [0u16; 512];
        let n = GetModuleFileNameW(Some(module), &mut buf) as usize;
        Some(String::from_utf16_lossy(&buf[..n]))
    }
}

fn adapters_section(o: &mut Out) -> Option<ID3D12Device> {
    o.section("Adapters");
    // SAFETY: plain factory creation and queries.
    let factory = match unsafe { CreateDXGIFactory2::<IDXGIFactory4>(DXGI_CREATE_FACTORY_FLAGS(0)) } {
        Ok(f) => f,
        Err(e) => {
            o.line("FAIL", format!("no DXGI factory: {e}"));
            return None;
        }
    };
    let mut hardware = Vec::new();
    for i in 0.. {
        // SAFETY: as above.
        let Ok(adapter) = (unsafe { factory.EnumAdapters1(i) }) else { break };
        // SAFETY: as above.
        let Ok(d) = (unsafe { adapter.GetDesc1() }) else { continue };
        let name = String::from_utf16_lossy(&d.Description).trim_end_matches('\0').to_owned();
        let software = d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0;
        o.info(format!(
            "adapter {i}: {name} (vendor {:04x} device {:04x}), {} MB dedicated, {} MB shared{}, LUID {:08x}:{:08x}",
            d.VendorId,
            d.DeviceId,
            d.DedicatedVideoMemory >> 20,
            d.SharedSystemMemory >> 20,
            if software { ", software" } else { "" },
            d.AdapterLuid.HighPart,
            d.AdapterLuid.LowPart,
        ));
        if let Ok(a3) = adapter.cast::<IDXGIAdapter3>() {
            for (group, what) in [(DXGI_MEMORY_SEGMENT_GROUP_LOCAL, "local"), (DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL, "non-local")] {
                let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
                // SAFETY: an out structure of ours.
                if unsafe { a3.QueryVideoMemoryInfo(0, group, &mut info) }.is_ok() {
                    o.info(format!(
                        "  {what} memory: budget {} MB, in use {} MB",
                        info.Budget >> 20,
                        info.CurrentUsage >> 20
                    ));
                }
            }
        }
        if !software {
            hardware.push((name, d.VendorId, d.DedicatedVideoMemory, d.AdapterLuid));
        }
    }
    if hardware.is_empty() {
        o.line("FAIL", "no hardware adapter (is vkd3d-proton/DXVK in use, and the Vulkan driver installed?)");
    }
    let mut device: Option<ID3D12Device> = None;
    // SAFETY: plain device creation on the adapter the runtime takes (the
    // default one, or the one `VICTORY_ADAPTER` names).
    let made = unsafe {
        match crate::host::named_adapter() {
            Some(adapter) => D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_12_0, &mut device),
            None => D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut device),
        }
    };
    let device = match (made, device) {
        (Ok(()), Some(device)) => device,
        (made, _) => {
            o.line("FAIL", format!("D3D12CreateDevice (feature level 12.0) failed: {:?}", made.err()));
            return None;
        }
    };
    // SAFETY: a plain query.
    let luid = unsafe { device.GetAdapterLuid() };
    let chosen = hardware.iter().find(|h| h.3.LowPart == luid.LowPart && h.3.HighPart == luid.HighPart);
    match chosen {
        Some((name, vendor, vram, _)) => {
            o.line("PASS", format!("the runtime's device is on {name}"));
            let biggest = hardware.iter().map(|h| h.2).max().unwrap_or(0);
            if hardware.len() > 1 && *vram < biggest {
                o.line(
                    "WARN",
                    "the default adapter is not the one with the most video memory: with an integrated GPU enabled (Ryzen 7000 has one), set VICTORY_ADAPTER (proton-run.sh --gpu NAME also sets VKD3D_FILTER_DEVICE_NAME and DXVK_FILTER_DEVICE_NAME) or disable it",
                );
            }
            if *vendor == 0x10de {
                o.info("NVIDIA: waves of 32 lanes; console wave64 programs are lowered for them (VICTORY_WAVE_LOCAL)");
            }
        }
        None => o.line("WARN", "the runtime's device matches no listed hardware adapter"),
    }
    Some(device)
}

fn feature<T: Default>(device: &ID3D12Device, f: D3D12_FEATURE) -> Option<T> {
    let mut data = T::default();
    // SAFETY: a structure of the size given, of the type the feature names.
    unsafe { device.CheckFeatureSupport(f, (&raw mut data).cast(), size_of::<T>() as u32) }.ok()?;
    Some(data)
}

fn features_section(o: &mut Out, device: &ID3D12Device) {
    o.section("D3D12 features");
    let mut sm = None;
    for model in (0x60..=0x69).rev() {
        let mut d = D3D12_FEATURE_DATA_SHADER_MODEL { HighestShaderModel: D3D_SHADER_MODEL(model) };
        // SAFETY: as in `feature`.
        let ok = unsafe { device.CheckFeatureSupport(D3D12_FEATURE_SHADER_MODEL, (&raw mut d).cast(), size_of_val(&d) as u32) };
        if ok.is_ok() {
            sm = Some(d.HighestShaderModel.0);
            break;
        }
    }
    let sm = sm.unwrap_or(0);
    o.check(
        sm >= 0x66,
        format!("shader model {}.{}", sm >> 4, sm & 15),
        format!("shader model {}.{}: 6.6 is required", sm >> 4, sm & 15),
    );
    if let Some(d) = feature::<D3D12_FEATURE_DATA_D3D12_OPTIONS>(device, D3D12_FEATURE_D3D12_OPTIONS) {
        o.check(
            d.ResourceBindingTier.0 >= 3,
            format!("resource binding tier {}", d.ResourceBindingTier.0),
            format!("resource binding tier {}: 3 is required (directly indexed heaps)", d.ResourceBindingTier.0),
        );
        o.info(format!("tiled resources tier {}, resource heap tier {}", d.TiledResourcesTier.0, d.ResourceHeapTier.0));
    }
    if let Some(d) = feature::<D3D12_FEATURE_DATA_D3D12_OPTIONS1>(device, D3D12_FEATURE_D3D12_OPTIONS1) {
        o.check(d.WaveOps.as_bool(), format!("wave operations, {}-{} lanes", d.WaveLaneCountMin, d.WaveLaneCountMax), "no wave operations");
        o.info(format!("64-bit integer shader ops: {}", d.Int64ShaderOps.as_bool()));
    }
    if let Some(d) = feature::<D3D12_FEATURE_DATA_D3D12_OPTIONS5>(device, D3D12_FEATURE_D3D12_OPTIONS5) {
        o.info(format!("ray tracing tier {:#x}, render passes tier {}", d.RaytracingTier.0, d.RenderPassesTier.0));
    }
    match feature::<D3D12_FEATURE_DATA_D3D12_OPTIONS7>(device, D3D12_FEATURE_D3D12_OPTIONS7) {
        Some(d) => {
            o.check(d.MeshShaderTier.0 >= 10, format!("mesh shader tier {}", d.MeshShaderTier.0), "no mesh shaders (required)");
            o.info(format!("sampler feedback tier {}", d.SamplerFeedbackTier.0));
        }
        None => {
            o.line("FAIL", "OPTIONS7 not reported: no mesh shaders");
        }
    }
    if let Some(d) = feature::<D3D12_FEATURE_DATA_D3D12_OPTIONS9>(device, D3D12_FEATURE_D3D12_OPTIONS9) {
        o.info(format!(
            "64-bit atomics on typed resources {}, in group shared memory {}",
            d.AtomicInt64OnTypedResourceSupported.as_bool(),
            d.AtomicInt64OnGroupSharedSupported.as_bool()
        ));
    }
    if let Some(d) = feature::<D3D12_FEATURE_DATA_D3D12_OPTIONS12>(device, D3D12_FEATURE_D3D12_OPTIONS12) {
        o.info(format!("enhanced barriers {}, relaxed format casting {}", d.EnhancedBarriersSupported.as_bool(), d.RelaxedFormatCastingSupported.as_bool()));
    }
    let mut rs = D3D12_FEATURE_DATA_ROOT_SIGNATURE { HighestVersion: D3D_ROOT_SIGNATURE_VERSION_1_1 };
    // SAFETY: as in `feature`.
    let ok = unsafe { device.CheckFeatureSupport(D3D12_FEATURE_ROOT_SIGNATURE, (&raw mut rs).cast(), size_of_val(&rs) as u32) };
    o.check(ok.is_ok() && rs.HighestVersion.0 >= D3D_ROOT_SIGNATURE_VERSION_1_1.0, "root signature 1.1", "no root signature 1.1");
    if let Some(d) = feature::<D3D12_FEATURE_DATA_GPU_VIRTUAL_ADDRESS_SUPPORT>(device, D3D12_FEATURE_GPU_VIRTUAL_ADDRESS_SUPPORT) {
        o.info(format!("GPU virtual address bits: {} per resource, {} per process", d.MaxGPUVirtualAddressBitsPerResource, d.MaxGPUVirtualAddressBitsPerProcess));
    }
}

fn queue(device: &ID3D12Device) -> windows::core::Result<ID3D12CommandQueue> {
    // SAFETY: plain creation.
    unsafe {
        device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() })
    }
}

/// A compute pipeline of one of our shaders: compiled, root signature,
/// pipeline state.
fn compute(device: &ID3D12Device, source: &str, entry: PCSTR) -> Result<(), String> {
    let code = crate::hlsl::compile(source, entry, s!("cs_5_1")).map_err(|e| format!("compile: {e}"))?;
    let root = crate::hlsl::root_signature(device, &code, source).map_err(|e| format!("root signature: {e}"))?;
    // SAFETY: the description points at live data.
    unsafe {
        device
            .CreateComputePipelineState::<ID3D12PipelineState>(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&root),
                CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
                ..Default::default()
            })
            .map_err(|e| format!("pipeline: {e}"))?;
    }
    Ok(())
}

fn graphics(
    device: &ID3D12Device,
    (vs_source, vs_entry): (&str, PCSTR),
    (ps_source, ps_entry): (&str, PCSTR),
    root_source: &str,
    rtv: Option<DXGI_FORMAT>,
    dsv: Option<DXGI_FORMAT>,
) -> Result<(ID3D12RootSignature, ID3D12PipelineState), String> {
    let vs = crate::hlsl::compile(vs_source, vs_entry, s!("vs_5_1")).map_err(|e| format!("vertex shader: {e}"))?;
    let ps = crate::hlsl::compile(ps_source, ps_entry, s!("ps_5_1")).map_err(|e| format!("pixel shader: {e}"))?;
    let code = if std::ptr::eq(root_source, vs_source) { &vs } else { &ps };
    let root = crate::hlsl::root_signature(device, code, root_source).map_err(|e| format!("root signature: {e}"))?;
    let mut desc = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
        // SAFETY: a borrowed pointer, never released by the description.
        pRootSignature: unsafe { std::mem::transmute_copy(&root) },
        VS: D3D12_SHADER_BYTECODE { pShaderBytecode: vs.as_ptr().cast(), BytecodeLength: vs.len() },
        PS: D3D12_SHADER_BYTECODE { pShaderBytecode: ps.as_ptr().cast(), BytecodeLength: ps.len() },
        SampleMask: u32::MAX,
        RasterizerState: D3D12_RASTERIZER_DESC { FillMode: D3D12_FILL_MODE_SOLID, CullMode: D3D12_CULL_MODE_NONE, DepthClipEnable: true.into(), ..Default::default() },
        PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        ..Default::default()
    };
    if let Some(f) = rtv {
        desc.NumRenderTargets = 1;
        desc.RTVFormats[0] = f;
        desc.BlendState.RenderTarget[0].RenderTargetWriteMask = D3D12_COLOR_WRITE_ENABLE_ALL.0 as u8;
    }
    if let Some(f) = dsv {
        desc.DSVFormat = f;
        desc.DepthStencilState = D3D12_DEPTH_STENCIL_DESC {
            DepthEnable: true.into(),
            DepthWriteMask: D3D12_DEPTH_WRITE_MASK_ALL,
            DepthFunc: D3D12_COMPARISON_FUNC_ALWAYS,
            ..Default::default()
        };
    }
    // SAFETY: the description points at live data.
    let pso = unsafe { device.CreateGraphicsPipelineState(&desc) }.map_err(|e| format!("pipeline: {e}"))?;
    Ok((root, pso))
}

fn shaders_section(o: &mut Out, device: &ID3D12Device) {
    o.section("Host shaders (compiled, root signature, pipeline)");
    let result = |o: &mut Out, what: &str, r: Result<(), String>, fallback: &str| match r {
        Ok(()) => o.line("PASS", what),
        Err(e) => o.line("FAIL", format!("{what}: {e} — {fallback}")),
    };
    let r = graphics(
        device,
        (crate::compose::SOURCE, s!("vs")),
        (crate::compose::SOURCE, s!("ps")),
        crate::compose::SOURCE,
        Some(DXGI_FORMAT_R8G8B8A8_UNORM),
        None,
    )
    .map(|_| ());
    result(o, "two-plane display composite (Series S)", r, "only the base plane would be shown");
    for (steps, source, format, name) in [
        (true, crate::host::PLANE_STEPS, DXGI_FORMAT_D16_UNORM, "depth plane pass, 16-bit steps"),
        (false, crate::host::PLANE_FLOATS, DXGI_FORMAT_D32_FLOAT, "depth plane pass, floats"),
    ] {
        let _ = steps;
        let r = graphics(device, (crate::host::PLANE_CORNERS, s!("corner")), (source, s!("plane")), source, None, Some(format)).map(|_| ());
        result(o, name, r, "such depth planes stay as they are");
    }
    let r = crate::indirect::make_from(device, crate::indirect::SOURCE).map(|_| ()).map_err(|e| e.to_string());
    result(o, "indirect argument clamp", r, "every indirect draw and dispatch would be dropped");
    let r = crate::indirect::make_from(device, crate::indirect::batch::SOURCE).map(|_| ()).map_err(|e| e.to_string());
    result(o, "batched indirect clamp (VICTORY_INDIRECT_BATCH)", r, "batched indirect work would be dropped");
    for (name, source, fallback) in [
        ("card compare (VICTORY_CARD_REHASH_RUNS)", crate::host::CARD_COMPARE, "compares fall back to the CPU"),
        ("upload check", crate::host::upcheck::SOURCE, "uploads are not checked on the card"),
        ("card scatter (VICTORY_CARD_STEPS)", crate::host::send::SCATTER, "card steps fall back to the CPU"),
        ("card awake (VICTORY_CARD_AWAKE)", crate::host::awake::COUNT, "the card is not kept awake"),
    ] {
        let r = compute(device, source, s!("main"));
        result(o, name, r, fallback);
    }
    for (part, entry) in [("KEEP", s!("keep")), ("KEEP", s!("mean")), ("PLACE", s!("place")), ("GATHER", s!("gather")), ("RAISE", s!("raise")), ("AIR", s!("clear_air"))] {
        let source = format!("#define {part}\n{}", crate::ambient::SOURCE);
        // SAFETY: our `s!` literal.
        let name = format!("ambient light pass {} (VICTORY_AMBIENT)", unsafe { entry.to_string() }.unwrap_or_default());
        let r = compute(device, &source, entry);
        result(o, &name, r, "no ambient light pass");
    }
}

/// A committed resource.
fn resource(
    device: &ID3D12Device,
    heap: D3D12_HEAP_TYPE,
    desc: &D3D12_RESOURCE_DESC,
    state: D3D12_RESOURCE_STATES,
    clear: Option<&D3D12_CLEAR_VALUE>,
) -> windows::core::Result<ID3D12Resource> {
    let props = D3D12_HEAP_PROPERTIES { Type: heap, ..Default::default() };
    let mut r: Option<ID3D12Resource> = None;
    // SAFETY: plain creation with live descriptions.
    unsafe {
        device.CreateCommittedResource(&props, D3D12_HEAP_FLAG_NONE, desc, state, clear.map(std::ptr::from_ref), &mut r)?;
    }
    r.ok_or_else(windows::core::Error::empty)
}

fn buffer_desc(size: u64) -> D3D12_RESOURCE_DESC {
    D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: size,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        ..Default::default()
    }
}

fn texture_desc(w: u32, h: u32, format: DXGI_FORMAT, flags: D3D12_RESOURCE_FLAGS) -> D3D12_RESOURCE_DESC {
    D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: u64::from(w),
        Height: h,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Flags: flags,
        ..Default::default()
    }
}

/// One list run to completion on `queue`.
struct Runner {
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    fence: ID3D12Fence,
    event: HANDLE,
    value: u64,
}

impl Runner {
    fn new(device: &ID3D12Device) -> windows::core::Result<Self> {
        // SAFETY: plain creation.
        unsafe {
            let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)?;
            let list: ID3D12GraphicsCommandList = device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None)?;
            let fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?;
            let event = CreateEventW(None, false, false, None)?;
            Ok(Runner { allocator, list, fence, event, value: 0 })
        }
    }

    /// Closes, runs and waits for the list (up to 10 s); reopens it.
    fn run(&mut self, queue: &ID3D12CommandQueue) -> Result<Duration, String> {
        let started = Instant::now();
        // SAFETY: our open list, queue and fence.
        unsafe {
            self.list.Close().map_err(|e| format!("Close: {e}"))?;
            queue.ExecuteCommandLists(&[Some(self.list.cast::<ID3D12CommandList>().map_err(|e| e.to_string())?)]);
            self.value += 1;
            queue.Signal(&self.fence, self.value).map_err(|e| format!("Signal: {e}"))?;
            if self.fence.GetCompletedValue() < self.value {
                self.fence.SetEventOnCompletion(self.value, self.event).map_err(|e| format!("SetEventOnCompletion: {e}"))?;
                if WaitForSingleObject(self.event, 10_000).0 != 0 {
                    return Err("the GPU did not finish within 10 s".into());
                }
            }
            let took = started.elapsed();
            self.allocator.Reset().map_err(|e| format!("allocator Reset: {e}"))?;
            self.list.Reset(&self.allocator, None).map_err(|e| format!("list Reset: {e}"))?;
            Ok(took)
        }
    }
}

/// Copies `texture` (in `state`) into a read-back buffer with `runner` and
/// returns its first row's RGBA8 pixels, then returns the texture to
/// `state`.
fn read_rgba8(
    device: &ID3D12Device,
    queue: &ID3D12CommandQueue,
    runner: &mut Runner,
    texture: &ID3D12Resource,
    state: D3D12_RESOURCE_STATES,
    row: u32,
) -> Result<Vec<[u8; 4]>, String> {
    let mut footprint = D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default();
    let mut total = 0;
    // SAFETY: a live texture; outputs for one subresource.
    let desc = unsafe { texture.GetDesc() };
    // SAFETY: as above.
    unsafe { device.GetCopyableFootprints(&desc, 0, 1, 0, Some(&mut footprint), None, None, Some(&mut total)) };
    let back = resource(device, D3D12_HEAP_TYPE_READBACK, &buffer_desc(total), D3D12_RESOURCE_STATE_COPY_DEST, None)
        .map_err(|e| format!("read-back buffer: {e}"))?;
    let l = &runner.list;
    // SAFETY: an open list; locations naming live resources.
    unsafe {
        l.ResourceBarrier(&[crate::host::transition(texture, state, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
        let to = D3D12_TEXTURE_COPY_LOCATION {
            pResource: std::mem::transmute_copy(&back),
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: footprint },
        };
        let from = D3D12_TEXTURE_COPY_LOCATION {
            pResource: std::mem::transmute_copy(texture),
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
        };
        l.CopyTextureRegion(&to, 0, 0, 0, &from, None);
        l.ResourceBarrier(&[crate::host::transition(texture, D3D12_RESOURCE_STATE_COPY_SOURCE, state)]);
    }
    runner.run(queue)?;
    let mut data = std::ptr::null_mut();
    // SAFETY: a read-back buffer the GPU finished writing; read in bounds.
    unsafe {
        back.Map(0, None, Some(&mut data)).map_err(|e| format!("Map: {e}"))?;
        let start = data.cast::<u8>().add((footprint.Offset + u64::from(row) * u64::from(footprint.Footprint.RowPitch)) as usize);
        let px = std::slice::from_raw_parts(start.cast::<[u8; 4]>(), footprint.Footprint.Width as usize).to_vec();
        back.Unmap(0, None);
        Ok(px)
    }
}

/// Uploads a texture of one RGBA8 colour, left ready for pixel shaders.
fn solid_texture(
    device: &ID3D12Device,
    queue: &ID3D12CommandQueue,
    runner: &mut Runner,
    size: u32,
    rgba: [u8; 4],
) -> Result<ID3D12Resource, String> {
    let desc = texture_desc(size, size, DXGI_FORMAT_R8G8B8A8_UNORM, D3D12_RESOURCE_FLAG_NONE);
    let texture = resource(device, D3D12_HEAP_TYPE_DEFAULT, &desc, D3D12_RESOURCE_STATE_COPY_DEST, None).map_err(|e| format!("texture: {e}"))?;
    let mut footprint = D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default();
    let mut total = 0;
    // SAFETY: outputs for one subresource.
    unsafe { device.GetCopyableFootprints(&desc, 0, 1, 0, Some(&mut footprint), None, None, Some(&mut total)) };
    let upload = resource(device, D3D12_HEAP_TYPE_UPLOAD, &buffer_desc(total), D3D12_RESOURCE_STATE_GENERIC_READ, None)
        .map_err(|e| format!("upload buffer: {e}"))?;
    let mut data = std::ptr::null_mut();
    // SAFETY: a mapped upload buffer of `total` bytes, written in bounds.
    unsafe {
        upload.Map(0, None, Some(&mut data)).map_err(|e| format!("Map: {e}"))?;
        for y in 0..size as usize {
            let row = data.cast::<u8>().add(footprint.Offset as usize + y * footprint.Footprint.RowPitch as usize);
            for x in 0..size as usize {
                std::ptr::copy_nonoverlapping(rgba.as_ptr(), row.add(4 * x), 4);
            }
        }
        upload.Unmap(0, None);
        let to = D3D12_TEXTURE_COPY_LOCATION {
            pResource: std::mem::transmute_copy(&texture),
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
        };
        let from = D3D12_TEXTURE_COPY_LOCATION {
            pResource: std::mem::transmute_copy(&upload),
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: footprint },
        };
        runner.list.CopyTextureRegion(&to, 0, 0, 0, &from, None);
        runner.list.ResourceBarrier(&[crate::host::transition(
            &texture,
            D3D12_RESOURCE_STATE_COPY_DEST,
            D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
        )]);
    }
    runner.run(queue)?;
    drop(upload);
    Ok(texture)
}

fn near(a: [u8; 4], b: [u8; 4]) -> bool {
    a.iter().zip(b).all(|(&x, y)| x.abs_diff(y) <= 3)
}

/// The Series S display composite, drawn off screen as the presenter draws
/// it, and its pixels checked.
fn composite_section(o: &mut Out, device: &ID3D12Device, queue: &ID3D12CommandQueue) {
    o.section("Series S display composite, off screen");
    let r = (|| -> Result<(Vec<[u8; 4]>, [u8; 4]), String> {
        const SIZE: u32 = 64;
        let mut runner = Runner::new(device).map_err(|e| e.to_string())?;
        // The scene red, the interface green at half cover: o + s (1 - a).
        let scene = solid_texture(device, queue, &mut runner, SIZE, [255, 0, 0, 255])?;
        let over = solid_texture(device, queue, &mut runner, SIZE, [0, 128, 0, 128])?;
        let a = 128.0 / 255.0;
        let expect = [((1.0 - a) * 255.0_f64).round() as u8, 128, 0, 255];
        let (root, pso) = graphics(
            device,
            (crate::compose::SOURCE, s!("vs")),
            (crate::compose::SOURCE, s!("ps")),
            crate::compose::SOURCE,
            Some(DXGI_FORMAT_R8G8B8A8_UNORM),
            None,
        )?;
        let target_desc = texture_desc(SIZE, SIZE, DXGI_FORMAT_R8G8B8A8_UNORM, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET);
        let target = resource(device, D3D12_HEAP_TYPE_DEFAULT, &target_desc, D3D12_RESOURCE_STATE_RENDER_TARGET, None)
            .map_err(|e| format!("target: {e}"))?;
        // SAFETY: plain creation; views of live resources in heaps of ours;
        // an open list.
        unsafe {
            let rtvs: ID3D12DescriptorHeap = device
                .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC { Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV, NumDescriptors: 1, ..Default::default() })
                .map_err(|e| e.to_string())?;
            let views: ID3D12DescriptorHeap = device
                .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                    NumDescriptors: 2,
                    Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                    NodeMask: 0,
                })
                .map_err(|e| e.to_string())?;
            let rtv = rtvs.GetCPUDescriptorHandleForHeapStart();
            device.CreateRenderTargetView(&target, None, rtv);
            let step = device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) as usize;
            let cpu = views.GetCPUDescriptorHandleForHeapStart();
            for (i, t) in [&scene, &over].into_iter().enumerate() {
                device.CreateShaderResourceView(t, None, D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu.ptr + i * step });
            }
            let l = &runner.list;
            l.ClearRenderTargetView(rtv, &[0.0, 0.0, 1.0, 1.0], None);
            l.OMSetRenderTargets(1, Some(&rtv), false, None);
            l.SetDescriptorHeaps(&[Some(views.clone())]);
            l.SetGraphicsRootSignature(&root);
            l.SetPipelineState(&pso);
            l.SetGraphicsRootDescriptorTable(0, views.GetGPUDescriptorHandleForHeapStart());
            l.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            l.RSSetViewports(&[D3D12_VIEWPORT { Width: SIZE as f32, Height: SIZE as f32, MaxDepth: 1.0, ..Default::default() }]);
            l.RSSetScissorRects(&[windows::Win32::Foundation::RECT { left: 0, top: 0, right: SIZE as i32, bottom: SIZE as i32 }]);
            l.DrawInstanced(3, 1, 0, 0);
            runner.run(queue)?;
            drop((rtvs, views));
        }
        let px = read_rgba8(device, queue, &mut runner, &target, D3D12_RESOURCE_STATE_RENDER_TARGET, 32)?;
        Ok((px, expect))
    })();
    match r {
        Ok((px, expect)) => {
            let wrong = px.iter().filter(|&&p| !near(p, expect)).count();
            o.check(
                wrong == 0,
                format!("all {} pixels of a row are {:?}, as the composite should make them", px.len(), expect),
                format!(
                    "{wrong} of {} pixels wrong: first {:?}, expected {:?} (blue {:?} = nothing drawn)",
                    px.len(),
                    px[0],
                    expect,
                    [0, 0, 255, 255]
                ),
            );
        }
        Err(e) => o.line("FAIL", format!("the composite could not be drawn: {e}")),
    }
}

/// A window presented to through a flip-model swap chain, as the runtime
/// presents: each back buffer cleared to a colour of its frame, read back
/// before the present now and then, frame times measured.
fn present_section(o: &mut Out, device: &ID3D12Device, queue: &ID3D12CommandQueue, frames: u32) {
    o.section("Presentation (a window opens for a few seconds)");
    let r = (|| -> Result<(), String> {
        const W: u32 = 640;
        const H: u32 = 360;
        let hwnd = crate::host::window(W, H).map_err(|e| format!("no window: {e}"))?;
        // SAFETY: plain creation and queries for our window and queue.
        unsafe {
            let factory: IDXGIFactory2 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).map_err(|e| e.to_string())?;
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: W,
                Height: H,
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                ..Default::default()
            };
            let swap = factory
                .CreateSwapChainForHwnd(queue, hwnd, &desc, None, None)
                .map_err(|e| format!("CreateSwapChainForHwnd: {e} ({:#x})", e.code().0))?
                .cast::<IDXGISwapChain3>()
                .map_err(|e| format!("no IDXGISwapChain3: {e}"))?;
            o.line("PASS", "flip-model swap chain made for a window, on the D3D12 queue");
            if let Ok(d) = swap.GetDesc1() {
                o.info(format!("swap chain {}x{} format {} buffers {} effect {}", d.Width, d.Height, d.Format.0, d.BufferCount, d.SwapEffect.0));
            }
            if let Ok(output) = swap.GetContainingOutput()
                && let Ok(d) = output.GetDesc()
            {
                let r = d.DesktopCoordinates;
                o.info(format!(
                    "on output {} ({}x{})",
                    String::from_utf16_lossy(&d.DeviceName).trim_end_matches('\0'),
                    r.right - r.left,
                    r.bottom - r.top
                ));
            }
            let rtvs: ID3D12DescriptorHeap = device
                .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC { Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV, NumDescriptors: 1, ..Default::default() })
                .map_err(|e| e.to_string())?;
            let rtv = rtvs.GetCPUDescriptorHandleForHeapStart();
            let mut runner = Runner::new(device).map_err(|e| e.to_string())?;
            let mut times = Vec::with_capacity(frames as usize);
            let mut failures = Vec::new();
            let mut checked = 0;
            let mut wrong = 0;
            let started = Instant::now();
            let mut last = Instant::now();
            for frame in 0..frames {
                let index = swap.GetCurrentBackBufferIndex();
                let back: ID3D12Resource = swap.GetBuffer(index).map_err(|e| format!("GetBuffer: {e}"))?;
                device.CreateRenderTargetView(&back, None, rtv);
                let t = frame as f32 / frames as f32;
                let colour = [t, 1.0 - t, 0.5, 1.0];
                let l = &runner.list;
                l.ResourceBarrier(&[crate::host::transition(&back, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_RENDER_TARGET)]);
                l.ClearRenderTargetView(rtv, &colour, None);
                l.ResourceBarrier(&[crate::host::transition(&back, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_PRESENT)]);
                runner.run(queue)?;
                if frame % 30 == 5 {
                    let px = read_rgba8(device, queue, &mut runner, &back, D3D12_RESOURCE_STATE_PRESENT, H / 2)?;
                    let want = colour.map(|c| (c * 255.0).round() as u8);
                    checked += 1;
                    if !near(px[W as usize / 2], want) {
                        wrong += 1;
                        if wrong == 1 {
                            o.info(format!("frame {frame}: back buffer {:?}, cleared to {:?}", px[W as usize / 2], want));
                        }
                    }
                }
                drop(back);
                let hr = swap.Present(1, DXGI_PRESENT(0));
                if hr.is_err() {
                    failures.push((frame, hr));
                    if failures.len() > 5 {
                        break;
                    }
                }
                let now = Instant::now();
                times.push(now - last);
                last = now;
            }
            let total = started.elapsed();
            o.check(
                failures.is_empty(),
                format!("{frames} presents succeeded"),
                format!("presents failed: {:?}", failures.iter().map(|(f, hr)| format!("frame {f}: {hr:?}")).collect::<Vec<_>>()),
            );
            o.check(
                checked > 0 && wrong == 0,
                format!("back buffers held what was drawn ({checked} read back)"),
                format!("{wrong} of {checked} back buffers read back wrong"),
            );
            times.sort();
            if let (Some(min), Some(max)) = (times.first(), times.last()) {
                let mid = times[times.len() / 2];
                o.info(format!(
                    "frame times (vsync on): median {:.2} ms, min {:.2} ms, max {:.2} ms; {:.1} frames a second over {:.2} s",
                    mid.as_secs_f64() * 1e3,
                    min.as_secs_f64() * 1e3,
                    max.as_secs_f64() * 1e3,
                    times.len() as f64 / total.as_secs_f64(),
                    total.as_secs_f64()
                ));
            }
            o.info("you should have seen the window fade from green to red; a white or black window means the compositor never showed the presents");
            // Close our window.
            let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(Some(hwnd), windows::Win32::UI::WindowsAndMessaging::WM_CLOSE, Default::default(), Default::default());
            Ok(())
        }
    })();
    if let Err(e) = r {
        o.line("FAIL", format!("presentation: {e}"));
    }
}

/// GPU fences and `WaitOnAddress`, the runtime's ways of waiting.
fn sync_section(o: &mut Out, device: &ID3D12Device, queue: &ID3D12CommandQueue) {
    o.section("Synchronization");
    // GPU fence round trips: an empty list, signal, wait for the event.
    match Runner::new(device) {
        Ok(mut runner) => {
            let mut times = Vec::new();
            let mut err = None;
            for _ in 0..200 {
                match runner.run(queue) {
                    Ok(t) => times.push(t),
                    Err(e) => {
                        err = Some(e);
                        break;
                    }
                }
            }
            match err {
                Some(e) => o.line("FAIL", format!("fence round trip: {e}")),
                None => {
                    times.sort();
                    o.line(
                        "PASS",
                        format!(
                            "200 GPU fence round trips: median {:.0} us, max {:.0} us",
                            times[100].as_secs_f64() * 1e6,
                            times[199].as_secs_f64() * 1e6
                        ),
                    );
                }
            }
            // A value signalled from the CPU is seen.
            // SAFETY: our fence.
            let seen = unsafe { runner.fence.Signal(1 << 40).is_ok() && runner.fence.GetCompletedValue() == 1 << 40 };
            o.check(seen, "a fence value set from the CPU is seen", "a fence value set from the CPU is not seen");
        }
        Err(e) => o.line("FAIL", format!("no fence: {e}")),
    }
    // WaitOnAddress, woken from another thread.
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};
    use windows_sys::Win32::System::Threading::{WaitOnAddress, WakeByAddressAll};
    let word = Arc::new(AtomicU32::new(0));
    let mut lat = Vec::new();
    let mut lost = 0;
    for i in 1..=50u32 {
        let w = Arc::clone(&word);
        let at = Instant::now();
        let waker = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(1));
            w.store(i, Ordering::Release);
            // SAFETY: the address of a live word.
            unsafe { WakeByAddressAll(w.as_ptr().cast()) };
            Instant::now()
        });
        let undesired = i - 1;
        while word.load(Ordering::Acquire) == undesired {
            // SAFETY: the word outlives the call; `undesired` is ours.
            let ok = unsafe { WaitOnAddress(word.as_ptr().cast(), (&raw const undesired).cast(), 4, 1000) };
            if ok == 0 && word.load(Ordering::Acquire) == undesired {
                lost += 1;
                break;
            }
        }
        let woke = Instant::now();
        if let Ok(sent) = waker.join() {
            lat.push(woke.saturating_duration_since(sent));
        }
        let _ = at;
    }
    lat.sort();
    o.check(
        lost == 0,
        format!(
            "WaitOnAddress woken 50 times: median {:.0} us, max {:.0} us after the wake",
            lat.get(25).map_or(0.0, |d| d.as_secs_f64() * 1e6),
            lat.last().map_or(0.0, |d| d.as_secs_f64() * 1e6)
        ),
        format!("WaitOnAddress missed {lost} wakes (timed out)"),
    );
}
