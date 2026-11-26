//! Our HLSL, rewritten for Wine's `D3DCompile` when it does not take it as
//! written.
//!
//! Under Wine (Proton), `D3DCompile` is vkd3d-shader's HLSL compiler. As of
//! Proton Experimental 11 (reported on upstream VIctory's `proton-fixes`
//! branch, 2026-11-24) it has no `(RW)ByteAddressBuffer` methods
//! ("Method 'Load' is not defined") and does not embed
//! `[RootSignature(...)]`. [`wine_portable`] rewrites a source so that it
//! needs neither:
//!
//! - `RWByteAddressBuffer x` becomes `RWStructuredBuffer<uint> x` (and the
//!   read-only one `StructuredBuffer<uint>`). With a stride of 4 bytes,
//!   element `a >> 2` is the word at byte `a`, so the same buffers, root
//!   descriptors and raw views address the same bytes. (Byte addresses
//!   these shaders use are all multiples of 4, as `Load` requires.)
//! - `x.Load(a)` → `x[(a) >> 2]`, `LoadN` → a `uintN` of N words,
//!   `x.Store(a, v)` → an assignment, `StoreN` → a block of N assignments,
//!   `x.InterlockedOp(a, ...)` → `InterlockedOp(x[(a) >> 2], ...)`,
//!   `x.GetDimensions(n)` → the structured form, times 4.
//! - `[RootSignature(...)]` attributes are removed: the host builds the
//!   root signature from the string instead ([`crate::rootsig`]).
//!
//! The rewrite is only ever a second attempt: Microsoft's compiler takes
//! the source as written, so native Windows keeps byte-for-byte the shaders
//! it had.

use std::collections::HashSet;

/// `source` rewritten for a compiler without byte address buffer methods
/// or embedded root signatures, or `None` if nothing in it needs that, or
/// it uses a form this cannot rewrite.
pub fn wine_portable(source: &str) -> Option<String> {
    let without = strip_root_signatures(source);
    let (typed, names) = retype(&without);
    let mut r = Rewriter { names, next: 0 };
    let out = r.text(&typed)?;
    (out != source).then_some(out)
}

fn ident_start(c: u8) -> bool {
    c.is_ascii_alphabetic() || c == b'_'
}

fn ident_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

/// Where the comment, string or preprocessor line at `i` ends, if one
/// starts there (`line_start`: `i` begins a line, after blanks).
fn skip_opaque(b: &[u8], i: usize, line_start: bool) -> Option<usize> {
    let rest = &b[i..];
    if rest.starts_with(b"//") || (line_start && rest.first() == Some(&b'#')) {
        // To the end of the line, following `\` continuations.
        let mut j = i;
        while j < b.len() {
            if b[j] == b'\n' && (j == 0 || b[j - 1] != b'\\') {
                return Some(j);
            }
            j += 1;
        }
        return Some(b.len());
    }
    if rest.starts_with(b"/*") {
        let end = b[i + 2..].windows(2).position(|w| w == b"*/");
        return Some(end.map_or(b.len(), |e| i + 2 + e + 2));
    }
    if rest.first() == Some(&b'"') {
        let mut j = i + 1;
        while j < b.len() && b[j] != b'"' {
            j += if b[j] == b'\\' { 2 } else { 1 };
        }
        return Some((j + 1).min(b.len()));
    }
    None
}

/// Whether `i` is the first non-blank of its line.
fn at_line_start(b: &[u8], i: usize) -> bool {
    b[..i].iter().rev().take_while(|&&c| c != b'\n').all(|c| c.is_ascii_whitespace())
}

/// The index of the bracket closing the one at `open`.
fn matching(b: &[u8], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut i = open;
    while i < b.len() {
        if let Some(end) = skip_opaque(b, i, false) {
            i = end;
            continue;
        }
        match b[i] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn skip_ws(b: &[u8], mut i: usize) -> usize {
    while i < b.len() && b[i].is_ascii_whitespace() {
        i += 1;
    }
    i
}

/// Calls `f(start, end)` for every identifier outside comments, strings
/// and preprocessor lines; `f` returns where to go on from.
fn idents(b: &[u8], mut f: impl FnMut(usize, usize) -> usize) {
    let mut i = 0;
    while i < b.len() {
        if let Some(end) = skip_opaque(b, i, at_line_start(b, i)) {
            i = end;
            continue;
        }
        if ident_start(b[i]) && (i == 0 || !ident_char(b[i - 1])) {
            let mut j = i;
            while j < b.len() && ident_char(b[j]) {
                j += 1;
            }
            i = f(i, j).max(j);
            continue;
        }
        i += 1;
    }
}

/// `source` without its `[RootSignature(...)]` attributes.
fn strip_root_signatures(source: &str) -> String {
    let b = source.as_bytes();
    let mut cut = Vec::new();
    idents(b, |s, e| {
        if &b[s..e] == b"RootSignature" && s > 0 {
            let open = s - 1;
            let before = b[..open].iter().rposition(|c| !c.is_ascii_whitespace());
            let at = skip_ws(b, e);
            if b[open] == b'[' || before.is_some_and(|p| b[p] == b'[') {
                let bracket = if b[open] == b'[' { open } else { before.unwrap_or(open) };
                if at < b.len()
                    && b[at] == b'('
                    && let Some(end) = matching(b, bracket)
                {
                    cut.push((bracket, end + 1));
                    return end + 1;
                }
            }
        }
        e
    });
    let mut out = String::with_capacity(source.len());
    let mut from = 0;
    for (s, e) in cut {
        out.push_str(&source[from..s]);
        from = e;
    }
    out.push_str(&source[from..]);
    out
}

/// The source with byte address buffer types replaced by structured
/// buffers of words, and the names declared with them.
fn retype(source: &str) -> (String, HashSet<String>) {
    let b = source.as_bytes();
    let mut edits = Vec::new();
    let mut names = HashSet::new();
    idents(b, |s, e| {
        let with = match &b[s..e] {
            b"RWByteAddressBuffer" => "RWStructuredBuffer<uint>",
            b"ByteAddressBuffer" => "StructuredBuffer<uint>",
            _ => return e,
        };
        edits.push((s, e, with));
        let n = skip_ws(b, e);
        let mut m = n;
        while m < b.len() && ident_char(b[m]) {
            m += 1;
        }
        if m > n {
            names.insert(source[n..m].to_owned());
        }
        e
    });
    let mut out = String::with_capacity(source.len() + 16 * edits.len());
    let mut from = 0;
    for (s, e, with) in edits {
        out.push_str(&source[from..s]);
        out.push_str(with);
        from = e;
    }
    out.push_str(&source[from..]);
    (out, names)
}

struct Rewriter {
    names: HashSet<String>,
    /// For names of our own temporaries.
    next: u32,
}

/// Arguments of a call, split at top-level commas.
fn split_args(s: &str) -> Vec<&str> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let (mut depth, mut from, mut i) = (0i32, 0, 0);
    while i < b.len() {
        if let Some(end) = skip_opaque(b, i, false) {
            i = end;
            continue;
        }
        match b[i] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b',' if depth == 0 => {
                out.push(s[from..i].trim());
                from = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    let last = s[from..].trim();
    if !last.is_empty() || !out.is_empty() {
        out.push(last);
    }
    out
}

impl Rewriter {
    /// `text` with every method call on our buffers rewritten; `None` if
    /// one cannot be.
    fn text(&mut self, text: &str) -> Option<String> {
        let b = text.as_bytes();
        let mut out = String::with_capacity(text.len());
        let mut from = 0;
        let mut i = 0;
        while i < b.len() {
            if let Some(end) = skip_opaque(b, i, at_line_start(b, i)) {
                i = end;
                continue;
            }
            if !(ident_start(b[i]) && (i == 0 || !(ident_char(b[i - 1]) || b[i - 1] == b'.'))) {
                i += 1;
                continue;
            }
            let mut j = i;
            while j < b.len() && ident_char(b[j]) {
                j += 1;
            }
            if !self.names.contains(&text[i..j]) {
                i = j;
                continue;
            }
            // name [index] . method ( args )
            let mut k = skip_ws(b, j);
            let mut receiver = text[i..j].to_owned();
            if k < b.len() && b[k] == b'[' {
                let close = matching(b, k)?;
                receiver.push('[');
                receiver.push_str(&self.text(&text[k + 1..close])?);
                receiver.push(']');
                k = skip_ws(b, close + 1);
            }
            if k >= b.len() || b[k] != b'.' {
                i = j;
                continue;
            }
            let m0 = skip_ws(b, k + 1);
            let mut m1 = m0;
            while m1 < b.len() && ident_char(b[m1]) {
                m1 += 1;
            }
            let method = &text[m0..m1];
            let open = skip_ws(b, m1);
            if open >= b.len() || b[open] != b'(' {
                return None;
            }
            let close = matching(b, open)?;
            let inner = self.text(&text[open + 1..close])?;
            let args = split_args(&inner);
            let after = skip_ws(b, close + 1);
            let statement = after < b.len() && b[after] == b';';
            let (with, end) = self.call(&receiver, method, &args, statement)?;
            out.push_str(&text[from..i]);
            out.push_str(&with);
            let end = if end { after + 1 } else { close + 1 };
            from = end;
            i = end;
        }
        out.push_str(&text[from..]);
        Some(out)
    }

    /// The replacement of `receiver.method(args)`, and whether it also
    /// takes the `;` after it (a block in place of a statement).
    fn call(&mut self, r: &str, method: &str, args: &[&str], statement: bool) -> Option<(String, bool)> {
        let word = |a: &str| format!("{r}[(({a}) >> 2)]");
        let words = |a: &str, n: u32| -> String {
            let parts: Vec<String> = (0..n)
                .map(|w| if w == 0 { word(a) } else { format!("{r}[(({a}) >> 2) + {w}]") })
                .collect();
            format!("uint{n}({})", parts.join(", "))
        };
        // The width of `Load2`..`Store4`.
        let n = u32::from(method.as_bytes().last().map_or(1, |c| c.wrapping_sub(b'0')));
        Some(match (method, args) {
            ("Load", [a]) => (word(a), false),
            ("Load2" | "Load3" | "Load4", [a]) => (words(a, n), false),
            ("Store", [a, v]) => (format!("{} = ({v})", word(a)), false),
            ("Store2" | "Store3" | "Store4", [a, v]) if statement => {
                let count = n;
                let id = self.next;
                self.next += 1;
                let mut block = format!("{{ uint vic_at{id} = (({a}) >> 2); uint{count} vic_v{id} = ({v});");
                for (w, c) in ["x", "y", "z", "w"].iter().take(count as usize).enumerate() {
                    block.push_str(&format!(" {r}[vic_at{id} + {w}] = vic_v{id}.{c};"));
                }
                block.push_str(" }");
                (block, true)
            }
            (op, [a, rest @ ..]) if op.starts_with("Interlocked") && !rest.is_empty() => {
                (format!("{op}({}, {})", word(a), rest.join(", ")), false)
            }
            ("GetDimensions", [size]) if statement => {
                let id = self.next;
                self.next += 1;
                (
                    format!("{{ uint vic_stride{id}; {r}.GetDimensions({size}, vic_stride{id}); {size} *= 4; }}"),
                    true,
                )
            }
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::wine_portable;

    fn norm(s: &str) -> String {
        s.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn loads_stores_and_atomics_become_words() {
        let src = "#define RS \"UAV(u0)\"\nRWByteAddressBuffer b : register(u0);\n[RootSignature(RS)]\n[numthreads(1, 1, 1)]\nvoid main() { b.Store(8, b.Load(0) + b.Load(4)); }\n";
        let out = wine_portable(src).unwrap();
        assert!(!out.contains("RootSignature"), "{out}");
        assert!(out.contains("RWStructuredBuffer<uint> b : register(u0);"));
        assert!(
            norm(&out).contains("b[((8) >> 2)] = (b[((0) >> 2)] + b[((4) >> 2)]);"),
            "{out}"
        );
        // The define is kept for the host to read.
        assert!(out.contains("#define RS \"UAV(u0)\""));
    }

    #[test]
    fn wide_loads_stores_and_dimensions() {
        let src = r#"
ByteAddressBuffer src : register(t0);
RWByteAddressBuffer dst : register(u0);
[numthreads(64, 1, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    uint4 v = src.Load4(id.x * 16);
    uint3 g = min(dst.Load3(at), uint3(65535, 65535, 65535));
    if (v.x) dst.Store2(at, uint2(v.y, v.z)); else dst.Store3(at + 4, g);
    uint size;
    src.GetDimensions(size);
    uint before;
    dst.InterlockedAdd(0, v.w, before);
    dst.InterlockedCompareExchange(4, 0, 1, before);
}
"#;
        let out = norm(&wine_portable(src).unwrap());
        assert!(out.contains("StructuredBuffer<uint> src : register(t0);"));
        assert!(out.contains("RWStructuredBuffer<uint> dst : register(u0);"));
        assert!(out.contains(
            "uint4(src[((id.x * 16) >> 2)], src[((id.x * 16) >> 2) + 1], src[((id.x * 16) >> 2) + 2], src[((id.x * 16) >> 2) + 3])"
        ));
        assert!(out.contains("min(uint3(dst[((at) >> 2)], dst[((at) >> 2) + 1], dst[((at) >> 2) + 2]), uint3("));
        assert!(
            out.contains(
                "if (v.x) { uint vic_at0 = ((at) >> 2); uint2 vic_v0 = (uint2(v.y, v.z)); dst[vic_at0 + 0] = vic_v0.x; dst[vic_at0 + 1] = vic_v0.y; } else { uint vic_at1"
            ),
            "{out}"
        );
        assert!(out.contains("{ uint vic_stride2; src.GetDimensions(size, vic_stride2); size *= 4; }"));
        assert!(out.contains("InterlockedAdd(dst[((0) >> 2)], v.w, before);"));
        assert!(out.contains("InterlockedCompareExchange(dst[((4) >> 2)], 0, 1, before);"));
        assert!(!out.contains(".Load") && !out.contains(".Store") && !out.contains("dst.Interlocked"));
    }

    #[test]
    fn arrays_of_buffers() {
        let src = "ByteAddressBuffer v[8] : register(t0);\nuint f(uint i, uint a) { return v[i].Load(a * 4) + v[NonUniformResourceIndex(i)].Load2(a).y; }";
        let out = norm(&wine_portable(src).unwrap());
        assert!(out.contains("StructuredBuffer<uint> v[8] : register(t0);"));
        assert!(out.contains("return v[i][((a * 4) >> 2)] + uint2(v[NonUniformResourceIndex(i)][((a) >> 2)]"), "{out}");
    }

    #[test]
    fn comments_strings_and_other_names_are_left() {
        let src = "// b.Load(0) in a comment\n/* b.Store(0, 1) */\nRWByteAddressBuffer b : register(u0);\nstruct S { uint Load; };\n[numthreads(1,1,1)] void main() { S s; s.Load = b.Load(0); }";
        let out = wine_portable(src).unwrap();
        assert!(out.contains("// b.Load(0) in a comment"));
        assert!(out.contains("/* b.Store(0, 1) */"));
        assert!(norm(&out).contains("s.Load = b[((0) >> 2)];"), "{out}");
    }

    #[test]
    fn only_root_signatures_to_strip() {
        let src = "#define RS \"DescriptorTable(SRV(t0))\"\nTexture2D t : register(t0);\n[RootSignature(RS)]\nfloat4 ps(float4 p : SV_Position) : SV_Target { return t.Load(int3(p.xy, 0)); }";
        let out = wine_portable(src).unwrap();
        assert!(!out.contains("[RootSignature"));
        // A texture's Load is not a buffer's.
        assert!(out.contains("t.Load(int3(p.xy, 0))"));
    }

    #[test]
    fn nothing_to_do_and_unknown_forms() {
        assert_eq!(wine_portable("float4 ps() : SV_Target { return 1; }"), None);
        // A wide store used as an expression cannot become a block.
        assert_eq!(
            wine_portable("RWByteAddressBuffer b : register(u0); void f() { for (b.Store2(0, uint2(1, 2)), 1;;) {} }"),
            None
        );
    }

    /// Every host shader source of the GPU crate that uses byte address
    /// buffers rewrites (checked over the sources themselves, so a new
    /// shader with a form the rewriter lacks fails here, on Linux too).
    #[test]
    fn the_trees_shaders_rewrite() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../victory-gpu/src");
        let mut seen = 0;
        let mut stack = vec![root];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                    continue;
                }
                if path.extension().is_none_or(|e| e != "rs") {
                    continue;
                }
                let text = std::fs::read_to_string(&path).unwrap();
                for source in raw_strings(&text) {
                    if !source.contains("ByteAddressBuffer") || source.contains("{RS}") {
                        continue;
                    }
                    seen += 1;
                    let out = wine_portable(&source)
                        .unwrap_or_else(|| panic!("{}: a source the rewrite refuses:\n{source}", path.display()));
                    for left in [".Load(", ".Load2(", ".Load3(", ".Load4(", ".Store(", ".Store2(", ".Store3(", ".Store4("] {
                        assert!(
                            !buffer_method_left(&out, left),
                            "{}: {left} left in\n{out}",
                            path.display()
                        );
                    }
                }
            }
        }
        assert!(seen >= 15, "only {seen} sources found");
    }

    /// Whether `out` still calls `method` on something other than a
    /// texture (our sources name textures with these words).
    fn buffer_method_left(out: &str, method: &str) -> bool {
        out.match_indices(method).any(|(at, _)| {
            let before = &out[..at];
            let name: String = before
                .chars()
                .rev()
                .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == ']' || *c == '[')
                .collect();
            let name: String = name.chars().rev().collect();
            let base = name.split('[').next().unwrap_or("");
            out.contains(&format!("StructuredBuffer<uint> {base}"))
        })
    }

    /// The `r#"..."#` literals of a Rust source.
    fn raw_strings(text: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut rest = text;
        while let Some(at) = rest.find("r#\"") {
            let body = &rest[at + 3..];
            let Some(end) = body.find("\"#") else { break };
            out.push(body[..end].to_owned());
            rest = &body[end + 2..];
        }
        out
    }
}
