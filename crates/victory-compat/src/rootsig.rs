//! HLSL root signature strings (`#define RS "UAV(u0), ..."`), parsed into
//! a description with Direct3D 12's own numbers, so that the host side can
//! build the root signature in code when the shader compiler did not put it
//! in the blob (Wine's, vkd3d-shader, does not).
//!
//! The grammar is Microsoft's ("Specifying Root Signatures in HLSL"):
//! `RootFlags`, `RootConstants`, `CBV`/`SRV`/`UAV`, `DescriptorTable` of
//! `CBV`/`SRV`/`UAV`/`Sampler` ranges, and `StaticSampler`, with their
//! optional `space`, `visibility`, `flags`, `numDescriptors`, `offset` and
//! sampler fields. Keywords are matched without regard to case, as the
//! compilers do.
//!
//! Descriptor and range flags left out are `None`: the host side chooses
//! (the volatile meaning of root signature 1.0, the most permissive one).

use std::fmt;

/// `D3D12_SHADER_VISIBILITY`.
pub const VISIBILITY_ALL: u32 = 0;

/// `D3D12_DESCRIPTOR_RANGE_TYPE`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RangeKind {
    Srv = 0,
    Uav = 1,
    Cbv = 2,
    Sampler = 3,
}

/// A root descriptor's kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DescriptorKind {
    Cbv,
    Srv,
    Uav,
}

/// `numDescriptors = unbounded`.
pub const UNBOUNDED: u32 = u32::MAX;
/// `offset = DESCRIPTOR_RANGE_OFFSET_APPEND` (the default).
pub const APPEND: u32 = u32::MAX;

#[derive(Clone, Debug, PartialEq)]
pub struct Range {
    pub kind: RangeKind,
    pub register: u32,
    pub space: u32,
    /// [`UNBOUNDED`] for `unbounded`.
    pub count: u32,
    /// [`APPEND`] unless given.
    pub offset: u32,
    /// `D3D12_DESCRIPTOR_RANGE_FLAGS`, if given.
    pub flags: Option<u32>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Param {
    Constants {
        register: u32,
        space: u32,
        count: u32,
        visibility: u32,
    },
    Descriptor {
        kind: DescriptorKind,
        register: u32,
        space: u32,
        visibility: u32,
        /// `D3D12_ROOT_DESCRIPTOR_FLAGS`, if given.
        flags: Option<u32>,
    },
    Table {
        ranges: Vec<Range>,
        visibility: u32,
    },
}

/// `D3D12_STATIC_SAMPLER_DESC`'s fields.
#[derive(Clone, Debug, PartialEq)]
pub struct StaticSampler {
    pub register: u32,
    pub space: u32,
    pub visibility: u32,
    pub filter: u32,
    pub address: [u32; 3],
    pub mip_lod_bias: f32,
    pub max_anisotropy: u32,
    pub comparison: u32,
    pub border: u32,
    pub min_lod: f32,
    pub max_lod: f32,
}

impl Default for StaticSampler {
    /// HLSL's defaults: anisotropic filtering, wrap, 16, less-equal, opaque
    /// white, all levels.
    fn default() -> Self {
        StaticSampler {
            register: 0,
            space: 0,
            visibility: VISIBILITY_ALL,
            filter: 0x55,
            address: [1; 3],
            mip_lod_bias: 0.0,
            max_anisotropy: 16,
            comparison: 4,
            border: 2,
            min_lod: 0.0,
            max_lod: f32::MAX,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RootSignature {
    /// `D3D12_ROOT_SIGNATURE_FLAGS`.
    pub flags: u32,
    pub params: Vec<Param>,
    pub samplers: Vec<StaticSampler>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error(pub String);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "root signature string: {}", self.0)
    }
}

impl std::error::Error for Error {}

fn err<T>(text: impl Into<String>) -> Result<T, Error> {
    Err(Error(text.into()))
}

/// A parsed element: `Name(args)` or a bare word.
#[derive(Debug)]
enum Arg {
    Node(String, Vec<Arg>),
    Word(String),
    Pair(String, Vec<String>),
}

struct Lexer<'a> {
    s: &'a [u8],
    at: usize,
}

impl Lexer<'_> {
    fn skip(&mut self) {
        while self.at < self.s.len() && self.s[self.at].is_ascii_whitespace() {
            self.at += 1;
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.skip();
        self.s.get(self.at).copied()
    }

    fn eat(&mut self, c: u8) -> bool {
        if self.peek() == Some(c) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    fn word(&mut self) -> Result<String, Error> {
        self.skip();
        let start = self.at;
        while self.at < self.s.len()
            && (self.s[self.at].is_ascii_alphanumeric() || b"_.+-".contains(&self.s[self.at]))
        {
            self.at += 1;
        }
        if start == self.at {
            return err(format!(
                "a name or number expected at {}: {:?}",
                start,
                String::from_utf8_lossy(&self.s[start..])
            ));
        }
        Ok(String::from_utf8_lossy(&self.s[start..self.at]).into_owned())
    }

    /// `arg (, arg)*` up to (not including) `)` or the end.
    fn args(&mut self) -> Result<Vec<Arg>, Error> {
        let mut out = Vec::new();
        loop {
            match self.peek() {
                None | Some(b')') => return Ok(out),
                _ => {}
            }
            let name = self.word()?;
            if self.eat(b'(') {
                let inner = self.args()?;
                if !self.eat(b')') {
                    return err(format!("')' expected after {name}("));
                }
                out.push(Arg::Node(name, inner));
            } else if self.eat(b'=') {
                let mut values = vec![self.word()?];
                while self.eat(b'|') {
                    values.push(self.word()?);
                }
                out.push(Arg::Pair(name, values));
            } else {
                // `RootFlags(A | B)`: each flag a word of its own.
                out.push(Arg::Word(name));
                while self.eat(b'|') {
                    out.push(Arg::Word(self.word()?));
                }
            }
            if !self.eat(b',') {
                return Ok(out);
            }
        }
    }
}

fn number(text: &str) -> Result<u32, Error> {
    let t = text.trim_end_matches(['u', 'U']);
    let parsed = match t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        Some(hex) => u32::from_str_radix(hex, 16),
        None => t.parse(),
    };
    parsed.map_err(|_| Error(format!("a number expected, not {text:?}")))
}

fn float(text: &str) -> Result<f32, Error> {
    let t = text.trim_end_matches(['f', 'F']);
    if t.eq_ignore_ascii_case("FLOAT32_MAX") || t.eq_ignore_ascii_case("D3D12_FLOAT32_MAX") {
        return Ok(f32::MAX);
    }
    t.parse().map_err(|_| Error(format!("a number expected, not {text:?}")))
}

/// `b3` → 3 for prefix `b`.
fn register(word: &str, prefix: char) -> Option<u32> {
    let mut chars = word.chars();
    let first = chars.next()?;
    if !first.eq_ignore_ascii_case(&prefix) {
        return None;
    }
    chars.as_str().parse().ok()
}

fn upper(s: &str) -> String {
    s.to_ascii_uppercase()
}

fn visibility(v: &str) -> Result<u32, Error> {
    let name = upper(v);
    let name = name.strip_prefix("SHADER_VISIBILITY_").unwrap_or(&name);
    Ok(match name {
        "ALL" => 0,
        "VERTEX" => 1,
        "HULL" => 2,
        "DOMAIN" => 3,
        "GEOMETRY" => 4,
        "PIXEL" => 5,
        "AMPLIFICATION" => 6,
        "MESH" => 7,
        _ => return err(format!("unknown visibility {v}")),
    })
}

fn root_flags(values: &[String]) -> Result<u32, Error> {
    let mut flags = 0;
    for v in values {
        let name = upper(v);
        flags |= match name.as_str() {
            "0" | "NONE" => 0,
            "ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT" => 0x1,
            "DENY_VERTEX_SHADER_ROOT_ACCESS" => 0x2,
            "DENY_HULL_SHADER_ROOT_ACCESS" => 0x4,
            "DENY_DOMAIN_SHADER_ROOT_ACCESS" => 0x8,
            "DENY_GEOMETRY_SHADER_ROOT_ACCESS" => 0x10,
            "DENY_PIXEL_SHADER_ROOT_ACCESS" => 0x20,
            "ALLOW_STREAM_OUTPUT" => 0x40,
            "LOCAL_ROOT_SIGNATURE" => 0x80,
            "DENY_AMPLIFICATION_SHADER_ROOT_ACCESS" => 0x100,
            "DENY_MESH_SHADER_ROOT_ACCESS" => 0x200,
            "CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED" => 0x400,
            "SAMPLER_HEAP_DIRECTLY_INDEXED" => 0x800,
            _ => return err(format!("unknown root flag {v}")),
        };
    }
    Ok(flags)
}

/// Descriptor range flags and root descriptor flags share their names.
fn descriptor_flags(values: &[String]) -> Result<u32, Error> {
    let mut flags = 0;
    for v in values {
        flags |= match upper(v).as_str() {
            "0" | "NONE" => 0,
            "DESCRIPTORS_VOLATILE" => 0x1,
            "DATA_VOLATILE" => 0x2,
            "DATA_STATIC_WHILE_SET_AT_EXECUTE" => 0x4,
            "DATA_STATIC" => 0x8,
            "DESCRIPTORS_STATIC_KEEPING_BUFFER_BOUNDS_CHECKS" => 0x10000,
            _ => return err(format!("unknown descriptor flag {v}")),
        };
    }
    Ok(flags)
}

fn filter(v: &str) -> Result<u32, Error> {
    let name = upper(v);
    let mut name = name.strip_prefix("FILTER_").unwrap_or(&name);
    let mut add = 0;
    for (prefix, value) in [("COMPARISON_", 0x80), ("MINIMUM_", 0x100), ("MAXIMUM_", 0x180)] {
        if let Some(rest) = name.strip_prefix(prefix) {
            add = value;
            name = rest;
        }
    }
    let base = match name {
        "MIN_MAG_MIP_POINT" => 0x0,
        "MIN_MAG_POINT_MIP_LINEAR" => 0x1,
        "MIN_POINT_MAG_LINEAR_MIP_POINT" => 0x4,
        "MIN_POINT_MAG_MIP_LINEAR" => 0x5,
        "MIN_LINEAR_MAG_MIP_POINT" => 0x10,
        "MIN_LINEAR_MAG_POINT_MIP_LINEAR" => 0x11,
        "MIN_MAG_LINEAR_MIP_POINT" => 0x14,
        "MIN_MAG_MIP_LINEAR" => 0x15,
        "MIN_MAG_ANISOTROPIC_MIP_POINT" => 0x54,
        "ANISOTROPIC" => 0x55,
        _ => return err(format!("unknown filter {v}")),
    };
    Ok(base + add)
}

fn address(v: &str) -> Result<u32, Error> {
    let name = upper(v);
    let name = name.strip_prefix("TEXTURE_ADDRESS_").unwrap_or(&name);
    Ok(match name {
        "WRAP" => 1,
        "MIRROR" => 2,
        "CLAMP" => 3,
        "BORDER" => 4,
        "MIRROR_ONCE" => 5,
        _ => return err(format!("unknown address mode {v}")),
    })
}

fn comparison(v: &str) -> Result<u32, Error> {
    let name = upper(v);
    let name = name.strip_prefix("COMPARISON_").unwrap_or(&name);
    Ok(match name {
        "NEVER" => 1,
        "LESS" => 2,
        "EQUAL" => 3,
        "LESS_EQUAL" => 4,
        "GREATER" => 5,
        "NOT_EQUAL" => 6,
        "GREATER_EQUAL" => 7,
        "ALWAYS" => 8,
        _ => return err(format!("unknown comparison {v}")),
    })
}

fn border(v: &str) -> Result<u32, Error> {
    let name = upper(v);
    let name = name.strip_prefix("STATIC_BORDER_COLOR_").unwrap_or(&name);
    Ok(match name {
        "TRANSPARENT_BLACK" => 0,
        "OPAQUE_BLACK" => 1,
        "OPAQUE_WHITE" => 2,
        _ => return err(format!("unknown border colour {v}")),
    })
}

fn single<'a>(key: &str, values: &'a [String]) -> Result<&'a str, Error> {
    match values {
        [one] => Ok(one),
        _ => err(format!("{key} takes one value")),
    }
}

/// The register (`b`/`t`/`u`/`s` + number) among `args` and the key-value
/// pairs, for elements of the form `Kind(reg, key = value, ...)`.
fn register_and_pairs<'a>(
    what: &str,
    prefix: char,
    args: &'a [Arg],
) -> Result<(u32, Vec<(String, &'a [String])>), Error> {
    let mut reg = None;
    let mut pairs = Vec::new();
    for a in args {
        match a {
            Arg::Word(w) => match register(w, prefix) {
                Some(r) if reg.is_none() => reg = Some(r),
                _ => return err(format!("{what}: unexpected {w}")),
            },
            Arg::Pair(k, v) => pairs.push((k.to_ascii_lowercase(), v.as_slice())),
            Arg::Node(n, _) => return err(format!("{what}: unexpected {n}(...)")),
        }
    }
    let Some(reg) = reg else {
        return err(format!("{what}: no {prefix} register"));
    };
    Ok((reg, pairs))
}

fn range(kind: RangeKind, name: &str, args: &[Arg]) -> Result<Range, Error> {
    let prefix = match kind {
        RangeKind::Srv => 't',
        RangeKind::Uav => 'u',
        RangeKind::Cbv => 'b',
        RangeKind::Sampler => 's',
    };
    let (register, pairs) = register_and_pairs(name, prefix, args)?;
    let mut r = Range {
        kind,
        register,
        space: 0,
        count: 1,
        offset: APPEND,
        flags: None,
    };
    for (k, v) in pairs {
        match k.as_str() {
            "space" => r.space = number(single(&k, v)?)?,
            "numdescriptors" => {
                let n = single(&k, v)?;
                r.count = if n.eq_ignore_ascii_case("unbounded") { UNBOUNDED } else { number(n)? };
            }
            "offset" => {
                let n = single(&k, v)?;
                r.offset = if n.eq_ignore_ascii_case("DESCRIPTOR_RANGE_OFFSET_APPEND") {
                    APPEND
                } else {
                    number(n)?
                };
            }
            "flags" => r.flags = Some(descriptor_flags(v)?),
            _ => return err(format!("{name}: unknown field {k}")),
        }
    }
    Ok(r)
}

/// Parses an HLSL root signature string.
pub fn parse(text: &str) -> Result<RootSignature, Error> {
    let mut lexer = Lexer {
        s: text.as_bytes(),
        at: 0,
    };
    let items = lexer.args()?;
    if lexer.peek().is_some() {
        return err(format!("unexpected text at {}", lexer.at));
    }
    let mut rs = RootSignature::default();
    for item in items {
        let Arg::Node(name, args) = item else {
            return err(format!("an element expected, not {item:?}"));
        };
        match upper(&name).as_str() {
            "ROOTFLAGS" => {
                let mut words = Vec::new();
                for a in &args {
                    match a {
                        Arg::Word(w) => words.push(w.clone()),
                        _ => return err("RootFlags takes flags"),
                    }
                }
                rs.flags |= root_flags(&words)?;
            }
            "ROOTCONSTANTS" => {
                let (register, pairs) = register_and_pairs(&name, 'b', &args)?;
                let (mut count, mut space, mut vis) = (None, 0, VISIBILITY_ALL);
                for (k, v) in pairs {
                    match k.as_str() {
                        "num32bitconstants" => count = Some(number(single(&k, v)?)?),
                        "space" => space = number(single(&k, v)?)?,
                        "visibility" => vis = visibility(single(&k, v)?)?,
                        _ => return err(format!("RootConstants: unknown field {k}")),
                    }
                }
                let Some(count) = count else {
                    return err("RootConstants without num32BitConstants");
                };
                rs.params.push(Param::Constants {
                    register,
                    space,
                    count,
                    visibility: vis,
                });
            }
            kind @ ("CBV" | "SRV" | "UAV") => {
                let (kind, prefix) = match kind {
                    "CBV" => (DescriptorKind::Cbv, 'b'),
                    "SRV" => (DescriptorKind::Srv, 't'),
                    _ => (DescriptorKind::Uav, 'u'),
                };
                let (register, pairs) = register_and_pairs(&name, prefix, &args)?;
                let (mut space, mut vis, mut flags) = (0, VISIBILITY_ALL, None);
                for (k, v) in pairs {
                    match k.as_str() {
                        "space" => space = number(single(&k, v)?)?,
                        "visibility" => vis = visibility(single(&k, v)?)?,
                        "flags" => flags = Some(descriptor_flags(v)?),
                        _ => return err(format!("{name}: unknown field {k}")),
                    }
                }
                rs.params.push(Param::Descriptor {
                    kind,
                    register,
                    space,
                    visibility: vis,
                    flags,
                });
            }
            "DESCRIPTORTABLE" => {
                let mut ranges = Vec::new();
                let mut vis = VISIBILITY_ALL;
                for a in &args {
                    match a {
                        Arg::Node(n, inner) => {
                            let kind = match upper(n).as_str() {
                                "SRV" => RangeKind::Srv,
                                "UAV" => RangeKind::Uav,
                                "CBV" => RangeKind::Cbv,
                                "SAMPLER" => RangeKind::Sampler,
                                _ => return err(format!("DescriptorTable: unknown range {n}")),
                            };
                            ranges.push(range(kind, n, inner)?);
                        }
                        Arg::Pair(k, v) if k.eq_ignore_ascii_case("visibility") => {
                            vis = visibility(single(k, v)?)?;
                        }
                        other => return err(format!("DescriptorTable: unexpected {other:?}")),
                    }
                }
                if ranges.is_empty() {
                    return err("an empty DescriptorTable");
                }
                rs.params.push(Param::Table {
                    ranges,
                    visibility: vis,
                });
            }
            "STATICSAMPLER" => {
                let (register, pairs) = register_and_pairs(&name, 's', &args)?;
                let mut s = StaticSampler {
                    register,
                    ..StaticSampler::default()
                };
                for (k, v) in pairs {
                    let one = single(&k, v)?;
                    match k.as_str() {
                        "space" => s.space = number(one)?,
                        "visibility" => s.visibility = visibility(one)?,
                        "filter" => s.filter = filter(one)?,
                        "addressu" => s.address[0] = address(one)?,
                        "addressv" => s.address[1] = address(one)?,
                        "addressw" => s.address[2] = address(one)?,
                        "miplodbias" => s.mip_lod_bias = float(one)?,
                        "maxanisotropy" => s.max_anisotropy = number(one)?,
                        "comparisonfunc" => s.comparison = comparison(one)?,
                        "bordercolor" => s.border = border(one)?,
                        "minlod" => s.min_lod = float(one)?,
                        "maxlod" => s.max_lod = float(one)?,
                        _ => return err(format!("StaticSampler: unknown field {k}")),
                    }
                }
                rs.samplers.push(s);
            }
            _ => return err(format!("unknown element {name}")),
        }
    }
    Ok(rs)
}

/// The string a source's `[RootSignature(NAME)]` names, from its
/// `#define NAME "..."` (adjacent literals joined, `\` line ends
/// followed), or the literal itself in `[RootSignature("...")]`.
pub fn string_in(source: &str) -> Option<String> {
    let at = find_ignore_case(source, "[RootSignature(")?;
    let rest = &source[at + "[RootSignature(".len()..];
    let inner = rest[..rest.find(")]")?].trim();
    if inner.starts_with('"') {
        return Some(literals(inner));
    }
    let name = inner;
    for line in logical_lines(source) {
        let line = line.trim_start();
        let Some(def) = line.strip_prefix('#') else {
            continue;
        };
        let def = def.trim_start();
        let Some(def) = def.strip_prefix("define") else {
            continue;
        };
        let def = def.trim_start();
        if let Some(value) = def.strip_prefix(name)
            && value.starts_with([' ', '\t'])
        {
            return Some(literals(value.trim()));
        }
    }
    None
}

fn find_ignore_case(hay: &str, needle: &str) -> Option<usize> {
    let (h, n) = (hay.as_bytes(), needle.as_bytes());
    (0..h.len().checked_sub(n.len())? + 1).find(|&i| h[i..i + n.len()].eq_ignore_ascii_case(n))
}

/// Source lines with `\` continuations joined.
fn logical_lines(source: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for line in source.lines() {
        if let Some(head) = line.strip_suffix('\\') {
            cur.push_str(head);
            cur.push(' ');
        } else {
            cur.push_str(line);
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// The text of the string literals in `s`, joined ("a" "b" → ab).
fn literals(s: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        match (inside, c) {
            (false, '"') => inside = true,
            (true, '"') => inside = false,
            (true, '\\') => {
                if let Some(n) = chars.next() {
                    out.push(n);
                }
            }
            (true, c) => out.push(c),
            _ => {}
        }
    }
    out
}

/// Whether a compiled shader container (DXBC or DXIL: the same container)
/// has a root signature part (`RTS0`). Microsoft's compilers put one there
/// for `[RootSignature(...)]`; Wine's does not.
pub fn blob_has_root_signature(code: &[u8]) -> bool {
    let word = |at: usize| -> Option<u32> {
        code.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    if code.get(..4) != Some(b"DXBC") {
        return false;
    }
    let Some(count) = word(28) else { return false };
    (0..count.min(64) as usize).any(|i| {
        word(32 + 4 * i)
            .and_then(|offset| code.get(offset as usize..offset as usize + 4))
            .is_some_and(|fourcc| fourcc == b"RTS0")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A container of the given parts, as compilers lay one out.
    fn container(parts: &[&[u8; 4]]) -> Vec<u8> {
        let mut c = b"DXBC".to_vec();
        c.extend([0; 16]);
        c.extend([1, 0, 0, 0]);
        let header = 32 + 4 * parts.len();
        let total = header + 8 * parts.len();
        c.extend((total as u32).to_le_bytes());
        c.extend((parts.len() as u32).to_le_bytes());
        for i in 0..parts.len() {
            c.extend(((header + 8 * i) as u32).to_le_bytes());
        }
        for p in parts {
            c.extend(*p);
            c.extend(0u32.to_le_bytes());
        }
        c
    }

    #[test]
    fn root_signature_parts_are_found() {
        assert!(blob_has_root_signature(&container(&[b"SHEX", b"RTS0", b"STAT"])));
        assert!(!blob_has_root_signature(&container(&[b"SHEX", b"STAT"])));
        assert!(!blob_has_root_signature(b"DXBC"));
        assert!(!blob_has_root_signature(&[]));
        let mut bad = container(&[b"RTS0"]);
        bad[32] = 0xff; // an offset past the end
        assert!(!blob_has_root_signature(&bad));
    }

    /// Every root signature string the tree's own shaders use parses.
    #[test]
    fn the_trees_strings_parse() {
        let strings = [
            "DescriptorTable(SRV(t0, numDescriptors = 2)), UAV(u0), StaticSampler(s0, filter = FILTER_MIN_MAG_MIP_POINT)",
            "UAV(u0)",
            "RootConstants(num32BitConstants=6, b0), SRV(t0), SRV(t1), UAV(u0), UAV(u1)",
            "RootConstants(num32BitConstants=2, b0), SRV(t0), UAV(u0)",
            "RootFlags(CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED), RootConstants(num32BitConstants=5, b0)",
            "RootConstants(num32BitConstants=4, b0)",
            "RootFlags(ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT)",
            "RootConstants(num32BitConstants = 1, b0)",
            "SRV(t0), SRV(t1), SRV(t2), SRV(t3), SRV(t4), UAV(u0), UAV(u1)",
            "DescriptorTable(SRV(t0))",
            "RootConstants(num32BitConstants=2, b0), CBV(b1), DescriptorTable(SRV(t0, numDescriptors=unbounded)), DescriptorTable(Sampler(s0))",
            "RootFlags(0)",
            "SRV(t0), DescriptorTable(UAV(u0)), UAV(u1)",
            "SRV(t0), UAV(u0)",
            "RootConstants(num32BitConstants=2, b0), SRV(t0), UAV(u0), UAV(u1), UAV(u2)",
            "DescriptorTable(SRV(t0,numDescriptors=64,flags=DESCRIPTORS_VOLATILE|DATA_VOLATILE)), UAV(u0)",
            "RootConstants(num32BitConstants=4,b0), DescriptorTable(SRV(t0,numDescriptors=4),CBV(b1)), UAV(u0), StaticSampler(s0,filter=FILTER_MIN_MAG_MIP_LINEAR,addressU=TEXTURE_ADDRESS_WRAP,addressV=TEXTURE_ADDRESS_WRAP)",
            "DescriptorTable(SRV(t0, numDescriptors=2), visibility=SHADER_VISIBILITY_PIXEL), StaticSampler(s0, filter=FILTER_MIN_MAG_MIP_LINEAR, addressU=TEXTURE_ADDRESS_CLAMP, addressV=TEXTURE_ADDRESS_CLAMP)",
            "RootConstants(num32BitConstants=2,b0), DescriptorTable(SRV(t0,numDescriptors=4,flags=DESCRIPTORS_VOLATILE)), UAV(u0), StaticSampler(s0,filter=FILTER_MIN_MAG_MIP_POINT,addressU=TEXTURE_ADDRESS_WRAP,addressV=TEXTURE_ADDRESS_WRAP,addressW=TEXTURE_ADDRESS_WRAP)",
            "RootConstants(num32BitConstants=12, b0), DescriptorTable(SRV(t0)), DescriptorTable(UAV(u0)), UAV(u1), UAV(u2)",
            "DescriptorTable(SRV(t0), visibility = SHADER_VISIBILITY_PIXEL)",
            "RootConstants(num32BitConstants=1,b0), DescriptorTable(SRV(t0,numDescriptors=2,flags=DESCRIPTORS_VOLATILE)), UAV(u0)",
            "RootConstants(num32BitConstants=4,b0), DescriptorTable(SRV(t0,numDescriptors=8)), UAV(u0), DescriptorTable(CBV(b1,numDescriptors=8))",
            "RootConstants(num32BitConstants=5, b0), SRV(t0), SRV(t1), UAV(u0)",
        ];
        for s in strings {
            parse(s).unwrap_or_else(|e| panic!("{s}: {e}"));
        }
    }

    #[test]
    fn a_composer_string_reads_as_written() {
        let rs = parse(
            "DescriptorTable(SRV(t0, numDescriptors=2), visibility=SHADER_VISIBILITY_PIXEL), \
             StaticSampler(s0, filter=FILTER_MIN_MAG_MIP_LINEAR, addressU=TEXTURE_ADDRESS_CLAMP, addressV=TEXTURE_ADDRESS_CLAMP)",
        )
        .unwrap();
        assert_eq!(rs.flags, 0);
        assert_eq!(
            rs.params,
            [Param::Table {
                ranges: vec![Range {
                    kind: RangeKind::Srv,
                    register: 0,
                    space: 0,
                    count: 2,
                    offset: APPEND,
                    flags: None
                }],
                visibility: 5
            }]
        );
        let s = &rs.samplers[0];
        assert_eq!((s.register, s.filter, s.address), (0, 0x15, [3, 3, 1]));
        assert_eq!((s.max_anisotropy, s.comparison, s.border, s.max_lod), (16, 4, 2, f32::MAX));
    }

    #[test]
    fn constants_descriptors_flags_and_unbounded() {
        let rs = parse(
            "RootFlags(CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED), RootConstants(num32BitConstants=2, b0, space=1), CBV(b1), \
             DescriptorTable(SRV(t0, numDescriptors=unbounded, flags=DESCRIPTORS_VOLATILE|DATA_VOLATILE)), \
             UAV(u3, flags=DATA_VOLATILE, visibility=SHADER_VISIBILITY_MESH)",
        )
        .unwrap();
        assert_eq!(rs.flags, 0x400);
        let both = parse("RootFlags(ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT | DENY_PIXEL_SHADER_ROOT_ACCESS)").unwrap();
        assert_eq!(both.flags, 0x21);
        assert_eq!(
            rs.params[0],
            Param::Constants {
                register: 0,
                space: 1,
                count: 2,
                visibility: 0
            }
        );
        assert!(matches!(
            rs.params[1],
            Param::Descriptor {
                kind: DescriptorKind::Cbv,
                register: 1,
                flags: None,
                ..
            }
        ));
        let Param::Table { ranges, .. } = &rs.params[2] else {
            panic!()
        };
        assert_eq!((ranges[0].count, ranges[0].flags), (UNBOUNDED, Some(3)));
        assert_eq!(
            rs.params[3],
            Param::Descriptor {
                kind: DescriptorKind::Uav,
                register: 3,
                space: 0,
                visibility: 7,
                flags: Some(2)
            }
        );
    }

    #[test]
    fn filters_with_prefixes() {
        assert_eq!(filter("FILTER_COMPARISON_MIN_MAG_MIP_LINEAR").unwrap(), 0x95);
        assert_eq!(filter("FILTER_MAXIMUM_ANISOTROPIC").unwrap(), 0x1d5);
        assert_eq!(filter("FILTER_MIN_MAG_MIP_POINT").unwrap(), 0);
    }

    #[test]
    fn bad_strings_are_refused() {
        for s in ["UAV(", "UAV(t0)", "Bogus(u0)", "RootConstants(b0)", "DescriptorTable()", "UAV(u0) x"] {
            assert!(parse(s).is_err(), "{s}");
        }
    }

    #[test]
    fn the_string_is_found_through_its_define() {
        let src = "#define RS \"RootConstants(num32BitConstants=4, b0), \" \\\n  \"UAV(u0)\"\n[RootSignature(RS)]\n[numthreads(1,1,1)] void main() {}";
        assert_eq!(string_in(src).unwrap(), "RootConstants(num32BitConstants=4, b0), UAV(u0)");
        let src = "#define RSX \"UAV(u1)\"\n#define RS \"UAV(u0)\"\n[RootSignature(RS)] void f() {}";
        assert_eq!(string_in(src).unwrap(), "UAV(u0)");
        assert_eq!(string_in("[RootSignature(\"SRV(t0)\")] void f() {}").unwrap(), "SRV(t0)");
        assert_eq!(string_in("void f() {}"), None);
    }
}
