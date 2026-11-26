//! Our own HLSL (clamps, copies, blits, the display composite), compiled
//! with the system's `D3DCompile`, and the root signatures it declares.
//!
//! On Windows that is Microsoft's compiler: the source compiles as written
//! and the root signature comes from the blob, as it always did.
//!
//! Under Wine (Proton) `D3DCompile` is vkd3d-shader's compiler, which (as
//! of Proton Experimental 11) has no `(RW)ByteAddressBuffer` methods and
//! does not embed `[RootSignature(...)]`. Before this, every one of these
//! shaders failed there: no indirect draws, no two-plane composite (the
//! Series S display), no depth-plane pass, no card-side copies. So:
//!
//! - [`compile`] tries the source as written first; if that fails and
//!   [`victory_compat::hlsl::wine_portable`] can rewrite it (structured
//!   buffers of words for byte address buffers, no root signature
//!   attributes), it tries that. Every outcome is recorded ([`report`]).
//! - [`root_signature`] uses the blob's root signature when it has one;
//!   otherwise it builds one from the source's `#define RS "..."` string
//!   ([`victory_compat::rootsig`]) and serializes it in code.
//!
//! `VICTORY_HLSL_PORTABLE=1` compiles the rewritten source first, for
//! trying the Wine path on Windows.

use std::sync::Mutex;

use victory_compat::rootsig::{self, DescriptorKind, Param, RangeKind};
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::ID3DBlob;
use windows::Win32::Graphics::Direct3D12::*;
use windows::core::PCSTR;

/// How one of our shaders compiled.
#[derive(Clone, Debug)]
pub(crate) struct Outcome {
    /// Entry point, profile and a short hash of the source.
    pub(crate) name: String,
    /// "as written", "rewritten for Wine's compiler", or "failed".
    pub(crate) how: &'static str,
    /// The compilers' messages, if it did not compile as written.
    pub(crate) errors: String,
}

static OUTCOMES: Mutex<Vec<Outcome>> = Mutex::new(Vec::new());
/// Root signatures built from strings: (name, ok, message).
static BUILT: Mutex<Vec<(String, bool, String)>> = Mutex::new(Vec::new());

fn record(o: Outcome) {
    let mut all = OUTCOMES.lock().unwrap_or_else(|e| e.into_inner());
    if !all.iter().any(|a| a.name == o.name && a.how == o.how) {
        all.push(o);
    }
}

/// What every compile and root signature so far came to, for the log and
/// the diagnostic report.
pub(crate) fn report() -> String {
    let all = OUTCOMES.lock().unwrap_or_else(|e| e.into_inner());
    let built = BUILT.lock().unwrap_or_else(|e| e.into_inner());
    let mut text = String::new();
    let count = |how: &str| all.iter().filter(|o| o.how == how).count();
    text.push_str(&format!(
        "host HLSL: {} as written, {} rewritten for Wine's compiler, {} failed; {} root signatures built from strings ({} failed)\n",
        count("as written"),
        count("rewritten for Wine's compiler"),
        count("failed"),
        built.len(),
        built.iter().filter(|b| !b.1).count(),
    ));
    for o in all.iter().filter(|o| o.how != "as written") {
        text.push_str(&format!("  {} {}: {}\n", o.name, o.how, o.errors.trim()));
    }
    for (name, ok, message) in built.iter().filter(|b| !b.1) {
        text.push_str(&format!("  root signature {name} (ok: {ok}): {message}\n"));
    }
    text
}

fn text(p: PCSTR) -> String {
    // SAFETY: our PCSTRs come from `s!` literals.
    unsafe { p.to_string() }.unwrap_or_default()
}

fn blob_text(b: &ID3DBlob) -> String {
    // SAFETY: the blob's own bytes.
    let bytes = unsafe { std::slice::from_raw_parts(b.GetBufferPointer().cast::<u8>(), b.GetBufferSize()) };
    String::from_utf8_lossy(bytes).trim_end_matches('\0').to_owned()
}

fn once(source: &str, entry: PCSTR, target: PCSTR) -> Result<Vec<u8>, (windows::core::Error, String)> {
    let mut code: Option<ID3DBlob> = None;
    let mut errors: Option<ID3DBlob> = None;
    // SAFETY: the source and names live through the call; out pointers ours.
    let compiled = unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            windows::core::s!("victory"),
            None,
            None,
            entry,
            target,
            0,
            0,
            &mut code,
            Some(&mut errors),
        )
    };
    let messages = errors.as_ref().map(blob_text).unwrap_or_default();
    if let Err(e) = compiled {
        return Err((e, messages));
    }
    let code = code.ok_or_else(|| (windows::core::Error::empty(), messages.clone()))?;
    // SAFETY: the blob's own bytes.
    let bytes = unsafe { std::slice::from_raw_parts(code.GetBufferPointer().cast::<u8>(), code.GetBufferSize()) };
    Ok(bytes.to_vec())
}

fn portable_first() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_HLSL_PORTABLE").is_some_and(|v| v == "1"))
}

/// Compiles function `entry` of `source` for `target`: as written, or else
/// rewritten for Wine's compiler (see the module's description).
pub(crate) fn compile(source: &str, entry: PCSTR, target: PCSTR) -> windows::core::Result<Vec<u8>> {
    let name = format!(
        "{}/{} [{}]",
        text(entry),
        text(target),
        &blake3::hash(source.as_bytes()).to_hex()[..8]
    );
    let portable = victory_compat::hlsl::wine_portable(source);
    if portable_first()
        && let Some(p) = &portable
        && let Ok(code) = once(p, entry, target)
    {
        record(Outcome { name, how: "rewritten for Wine's compiler", errors: "VICTORY_HLSL_PORTABLE=1".into() });
        return Ok(code);
    }
    let (first, messages) = match once(source, entry, target) {
        Ok(code) => {
            record(Outcome { name, how: "as written", errors: String::new() });
            return Ok(code);
        }
        Err(e) => e,
    };
    if let Some(p) = &portable {
        match once(p, entry, target) {
            Ok(code) => {
                tracing::info!(
                    shader = %name,
                    "a shader of ours compiled once rewritten for Wine's compiler (as written: {})",
                    messages.trim()
                );
                record(Outcome { name, how: "rewritten for Wine's compiler", errors: messages });
                return Ok(code);
            }
            Err((_, again)) => {
                tracing::warn!(shader = %name, "a shader of ours: {} / rewritten: {}", messages.trim(), again.trim());
                record(Outcome { name, how: "failed", errors: format!("{} / rewritten: {}", messages.trim(), again.trim()) });
                return Err(first);
            }
        }
    }
    tracing::warn!(shader = %name, "a shader of ours: {}", messages.trim());
    record(Outcome { name, how: "failed", errors: messages });
    Err(first)
}

/// The root signature of a shader of ours compiled from `source`: the
/// blob's own if it has one (Microsoft's compilers), else the one its
/// `[RootSignature(...)]` string describes, built in code.
pub(crate) fn root_signature(device: &ID3D12Device, code: &[u8], source: &str) -> windows::core::Result<ID3D12RootSignature> {
    if rootsig::blob_has_root_signature(code) {
        // SAFETY: a compiled container's bytes.
        match unsafe { device.CreateRootSignature(0, code) } {
            Ok(root) => return Ok(root),
            Err(e) => tracing::warn!(error = %e, "the blob's root signature was refused: building it from its string"),
        }
    }
    let Some(string) = rootsig::string_in(source) else {
        tracing::warn!("a shader of ours without a root signature, in its blob or its source");
        return Err(windows::core::Error::from_hresult(windows::Win32::Foundation::E_INVALIDARG));
    };
    let name = format!("[{}]", &blake3::hash(string.as_bytes()).to_hex()[..8]);
    let result = rootsig::parse(&string)
        .map_err(|e| {
            tracing::warn!(%e, "a root signature string of ours");
            windows::core::Error::from_hresult(windows::Win32::Foundation::E_INVALIDARG)
        })
        .and_then(|rs| build(device, &rs));
    let mut built = BUILT.lock().unwrap_or_else(|e| e.into_inner());
    if !built.iter().any(|b| b.0 == name) {
        built.push((name, result.is_ok(), result.as_ref().err().map(|e| e.to_string()).unwrap_or_else(|| string.clone())));
    }
    result
}

/// Builds and makes `rs` (root signature 1.1; flags left out keep 1.0's
/// volatile meaning, the most permissive).
pub(crate) fn build(device: &ID3D12Device, rs: &rootsig::RootSignature) -> windows::core::Result<ID3D12RootSignature> {
    let bytes = serialize(rs)?;
    // SAFETY: a serialized root signature.
    unsafe { device.CreateRootSignature(0, &bytes) }
}

/// `rs` serialized as root signature 1.1.
pub(crate) fn serialize(rs: &rootsig::RootSignature) -> windows::core::Result<Vec<u8>> {
    let vis = |v: u32| D3D12_SHADER_VISIBILITY(v as i32);
    // Ranges live in one vector per table, all made before any parameter
    // points into them.
    let tables: Vec<Vec<D3D12_DESCRIPTOR_RANGE1>> = rs
        .params
        .iter()
        .map(|p| match p {
            Param::Table { ranges, .. } => ranges
                .iter()
                .map(|r| {
                    let volatile = if r.kind == RangeKind::Sampler {
                        D3D12_DESCRIPTOR_RANGE_FLAG_DESCRIPTORS_VOLATILE
                    } else {
                        D3D12_DESCRIPTOR_RANGE_FLAG_DESCRIPTORS_VOLATILE | D3D12_DESCRIPTOR_RANGE_FLAG_DATA_VOLATILE
                    };
                    D3D12_DESCRIPTOR_RANGE1 {
                        RangeType: D3D12_DESCRIPTOR_RANGE_TYPE(r.kind as i32),
                        NumDescriptors: r.count,
                        BaseShaderRegister: r.register,
                        RegisterSpace: r.space,
                        Flags: r.flags.map_or(volatile, |f| D3D12_DESCRIPTOR_RANGE_FLAGS(f as i32)),
                        OffsetInDescriptorsFromTableStart: r.offset,
                    }
                })
                .collect(),
            _ => Vec::new(),
        })
        .collect();
    let params: Vec<D3D12_ROOT_PARAMETER1> = rs
        .params
        .iter()
        .zip(&tables)
        .map(|(p, ranges)| match p {
            Param::Constants { register, space, count, visibility } => D3D12_ROOT_PARAMETER1 {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
                Anonymous: D3D12_ROOT_PARAMETER1_0 {
                    Constants: D3D12_ROOT_CONSTANTS { ShaderRegister: *register, RegisterSpace: *space, Num32BitValues: *count },
                },
                ShaderVisibility: vis(*visibility),
            },
            Param::Descriptor { kind, register, space, visibility, flags } => D3D12_ROOT_PARAMETER1 {
                ParameterType: match kind {
                    DescriptorKind::Cbv => D3D12_ROOT_PARAMETER_TYPE_CBV,
                    DescriptorKind::Srv => D3D12_ROOT_PARAMETER_TYPE_SRV,
                    DescriptorKind::Uav => D3D12_ROOT_PARAMETER_TYPE_UAV,
                },
                Anonymous: D3D12_ROOT_PARAMETER1_0 {
                    Descriptor: D3D12_ROOT_DESCRIPTOR1 {
                        ShaderRegister: *register,
                        RegisterSpace: *space,
                        Flags: flags.map_or(D3D12_ROOT_DESCRIPTOR_FLAG_DATA_VOLATILE, |f| D3D12_ROOT_DESCRIPTOR_FLAGS(f as i32)),
                    },
                },
                ShaderVisibility: vis(*visibility),
            },
            Param::Table { visibility, .. } => D3D12_ROOT_PARAMETER1 {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
                Anonymous: D3D12_ROOT_PARAMETER1_0 {
                    DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE1 {
                        NumDescriptorRanges: ranges.len() as u32,
                        pDescriptorRanges: ranges.as_ptr(),
                    },
                },
                ShaderVisibility: vis(*visibility),
            },
        })
        .collect();
    let samplers: Vec<D3D12_STATIC_SAMPLER_DESC> = rs
        .samplers
        .iter()
        .map(|s| D3D12_STATIC_SAMPLER_DESC {
            Filter: D3D12_FILTER(s.filter as i32),
            AddressU: D3D12_TEXTURE_ADDRESS_MODE(s.address[0] as i32),
            AddressV: D3D12_TEXTURE_ADDRESS_MODE(s.address[1] as i32),
            AddressW: D3D12_TEXTURE_ADDRESS_MODE(s.address[2] as i32),
            MipLODBias: s.mip_lod_bias,
            MaxAnisotropy: s.max_anisotropy,
            ComparisonFunc: D3D12_COMPARISON_FUNC(s.comparison as i32),
            BorderColor: D3D12_STATIC_BORDER_COLOR(s.border as i32),
            MinLOD: s.min_lod,
            MaxLOD: s.max_lod,
            ShaderRegister: s.register,
            RegisterSpace: s.space,
            ShaderVisibility: vis(s.visibility),
        })
        .collect();
    let desc = D3D12_VERSIONED_ROOT_SIGNATURE_DESC {
        Version: D3D_ROOT_SIGNATURE_VERSION_1_1,
        Anonymous: D3D12_VERSIONED_ROOT_SIGNATURE_DESC_0 {
            Desc_1_1: D3D12_ROOT_SIGNATURE_DESC1 {
                NumParameters: params.len() as u32,
                pParameters: params.as_ptr(),
                NumStaticSamplers: samplers.len() as u32,
                pStaticSamplers: samplers.as_ptr(),
                Flags: D3D12_ROOT_SIGNATURE_FLAGS(rs.flags as i32),
            },
        },
    };
    // SAFETY: the description points at live vectors (`tables`, `params`,
    // `samplers`); the blob is read in full before it is released.
    unsafe {
        let mut blob: Option<ID3DBlob> = None;
        let mut error: Option<ID3DBlob> = None;
        if let Err(e) = D3D12SerializeVersionedRootSignature(&desc, &mut blob, Some(&mut error)) {
            tracing::warn!("root signature of ours: {}", error.as_ref().map(blob_text).unwrap_or_default());
            return Err(e);
        }
        let blob = blob.ok_or_else(windows::core::Error::empty)?;
        Ok(std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize()).to_vec())
    }
}

#[cfg(test)]
mod tests {
    /// Every root signature string the tree uses serializes, and (with a
    /// host GPU) is made; the composite's compiles and gets its root
    /// signature both ways.
    #[test]
    fn our_root_signature_strings_serialize() {
        for s in [
            "DescriptorTable(SRV(t0, numDescriptors=2), visibility=SHADER_VISIBILITY_PIXEL), StaticSampler(s0, filter=FILTER_MIN_MAG_MIP_LINEAR, addressU=TEXTURE_ADDRESS_CLAMP, addressV=TEXTURE_ADDRESS_CLAMP)",
            "RootConstants(num32BitConstants=6, b0), SRV(t0), UAV(u0), UAV(u1)",
            "RootFlags(CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED), RootConstants(num32BitConstants=5, b0)",
            "RootConstants(num32BitConstants=2, b0), CBV(b1), DescriptorTable(SRV(t0, numDescriptors=unbounded)), DescriptorTable(Sampler(s0))",
            "DescriptorTable(SRV(t0,numDescriptors=64,flags=DESCRIPTORS_VOLATILE|DATA_VOLATILE)), UAV(u0)",
        ] {
            let rs = victory_compat::rootsig::parse(s).unwrap();
            super::serialize(&rs).unwrap_or_else(|e| panic!("{s}: {e}"));
        }
    }

    /// Every runtime shader of ours, as `crate::selftest` lists them.
    fn runtime_shaders() -> Vec<(String, windows::core::PCSTR, windows::core::PCSTR)> {
        use windows::core::s;
        let mut all = vec![
            (crate::compose::SOURCE.to_owned(), s!("vs"), s!("vs_5_1")),
            (crate::compose::SOURCE.to_owned(), s!("ps"), s!("ps_5_1")),
            (crate::host::PLANE_CORNERS.to_owned(), s!("corner"), s!("vs_5_1")),
            (crate::host::PLANE_STEPS.to_owned(), s!("plane"), s!("ps_5_1")),
            (crate::host::PLANE_FLOATS.to_owned(), s!("plane"), s!("ps_5_1")),
            (crate::host::CARD_COMPARE.to_owned(), s!("main"), s!("cs_5_1")),
            (crate::host::upcheck::SOURCE.to_owned(), s!("main"), s!("cs_5_1")),
            (crate::host::send::SCATTER.to_owned(), s!("main"), s!("cs_5_1")),
            (crate::host::awake::COUNT.to_owned(), s!("main"), s!("cs_5_1")),
        ];
        for source in [crate::indirect::SOURCE, crate::indirect::batch::SOURCE] {
            all.push((format!("#define WIDEST 65535u\n#define REST 0\n{source}"), s!("main"), s!("cs_5_1")));
        }
        for (part, entry) in [("KEEP", s!("keep")), ("KEEP", s!("mean")), ("PLACE", s!("place")), ("GATHER", s!("gather")), ("RAISE", s!("raise")), ("AIR", s!("clear_air"))] {
            all.push((format!("#define {part}\n{}", crate::ambient::SOURCE), entry, s!("cs_5_1")));
        }
        all
    }

    /// The Wine path checked with Microsoft's compiler, no GPU needed: every
    /// runtime shader rewritten for Wine's compiler still compiles, and its
    /// root signature string serializes (as the host builds it under Wine).
    #[test]
    fn the_wine_rewrites_compile_and_their_root_signatures_serialize() {
        for (source, entry, target) in runtime_shaders() {
            // SAFETY: `s!` literals.
            let name = unsafe { format!("{}/{}", entry.to_string().unwrap(), target.to_string().unwrap()) };
            super::once(&source, entry, target).unwrap_or_else(|e| panic!("{name} as written: {}", e.1));
            if let Some(portable) = victory_compat::hlsl::wine_portable(&source) {
                assert!(!portable.contains("[RootSignature"), "{name}");
                super::once(&portable, entry, target).unwrap_or_else(|e| panic!("{name} rewritten: {}\n{portable}", e.1));
            }
            if let Some(string) = victory_compat::rootsig::string_in(&source) {
                let rs = victory_compat::rootsig::parse(&string).unwrap_or_else(|e| panic!("{name}: {e}"));
                super::serialize(&rs).unwrap_or_else(|e| panic!("{name}: {string}: {e}"));
            }
        }
    }

    #[test]
    fn the_composite_gets_a_root_signature_either_way() {
        let Some(host) = crate::host::host() else {
            return; // no host GPU here
        };
        let source = crate::compose::SOURCE;
        let ps = super::compile(source, windows::core::s!("ps"), windows::core::s!("ps_5_1")).unwrap();
        super::root_signature(&host.device, &ps, source).unwrap();
        // Without the blob's: from the string.
        super::root_signature(&host.device, &[], source).unwrap();
        let portable = victory_compat::hlsl::wine_portable(source).unwrap();
        super::compile(&portable, windows::core::s!("vs"), windows::core::s!("vs_5_1")).unwrap();
    }
}
