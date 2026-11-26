//! What the host platform differs in, kept in one place.
//!
//! VIctory is a Windows program; on Linux it runs under Wine (Proton), with
//! vkd3d-proton for Direct3D 12 and DXVK for DXGI. Three things differ there
//! that the rest of the tree has to know about:
//!
//! - [`platform`]: whether we run under Wine, which Wine, on which host, and
//!   whether Proton started us. Every Wine-only workaround asks here, so the
//!   native Windows paths stay as they are.
//! - [`rootsig`]: under Wine, `D3DCompile` is vkd3d-shader's HLSL compiler,
//!   which does not embed a `[RootSignature(...)]` in the blob. Our own
//!   compute and blit shaders define their root signatures as HLSL strings
//!   (`#define RS "..."`); this parses those strings so the host side can
//!   build the same root signature in code.
//! - [`hlsl`]: vkd3d-shader's HLSL compiler has no `(RW)ByteAddressBuffer`
//!   methods. This rewrites such a source to structured buffers of words,
//!   which address the same bytes, for a second attempt when the first
//!   compile fails.

pub mod hlsl;
pub mod platform;
pub mod rootsig;
