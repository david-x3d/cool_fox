//! Which host we run on: Windows, or Wine (and then which Wine, on which
//! kernel, started by which Proton).
//!
//! Wine's `ntdll.dll` exports `wine_get_version`, `wine_get_build_id` and
//! `wine_get_host_version`; Windows' does not. That is the documented way
//! for a program to find out, and it costs one lookup.
//!
//! Workarounds for Wine ask [`wine_fixes`], not [`on_wine`]: the switch
//! `VICTORY_WINE_FIXES` (`auto`, the default; `1` on; `0` off) lets them be
//! tried on Windows, or left out under Wine to see whether one still
//! matters.

use std::sync::OnceLock;

/// What Wine told us about itself and the host.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Wine {
    /// `wine_get_version`, e.g. "9.0" or "10.0" (Proton's own builds say
    /// so too).
    pub version: String,
    /// `wine_get_build_id`, e.g. "wine-10.0 (Staging)" or a Proton tag.
    pub build: String,
    /// `wine_get_host_version`: the host kernel's name ("Linux") and
    /// release ("6.18.2-cachyos").
    pub host: String,
    pub release: String,
}

/// Wine, if we run under it.
pub fn wine() -> Option<&'static Wine> {
    static WINE: OnceLock<Option<Wine>> = OnceLock::new();
    WINE.get_or_init(detect).as_ref()
}

/// Whether we run under Wine (Proton included).
pub fn on_wine() -> bool {
    wine().is_some()
}

/// What `VICTORY_WINE_FIXES` asks for: `None` for automatic.
fn forced() -> Option<bool> {
    parse_switch(std::env::var("VICTORY_WINE_FIXES").ok().as_deref())
}

/// `auto`/unset → `None`; `0`/`off`/`false`/`no` → `Some(false)`;
/// anything else → `Some(true)`.
fn parse_switch(value: Option<&str>) -> Option<bool> {
    let v = value?.trim();
    if v.is_empty() || v.eq_ignore_ascii_case("auto") {
        return None;
    }
    Some(!matches!(v.to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"))
}

/// Whether Wine-specific workarounds are on: under Wine unless
/// `VICTORY_WINE_FIXES=0`, elsewhere only with `VICTORY_WINE_FIXES=1`.
pub fn wine_fixes() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| forced().unwrap_or_else(on_wine))
}

/// Proton's version, if Proton started us: our launcher passes it in
/// `VICTORY_PROTON_VERSION` (from the `version` file of the Proton
/// folder); Proton itself always sets `STEAM_COMPAT_DATA_PATH`.
pub fn proton() -> Option<String> {
    if let Ok(v) = std::env::var("VICTORY_PROTON_VERSION")
        && !v.trim().is_empty()
    {
        return Some(v.trim().to_owned());
    }
    std::env::var_os("STEAM_COMPAT_DATA_PATH").map(|_| "unknown version".to_owned())
}

/// One line for the log: the host, its Wine and Proton, and whether
/// workarounds are on.
pub fn summary() -> String {
    match wine() {
        Some(w) => format!(
            "Wine {} ({}) on {} {}; Proton: {}; Wine workarounds: {}",
            w.version,
            w.build,
            w.host,
            w.release,
            proton().unwrap_or_else(|| "no".to_owned()),
            if wine_fixes() { "on" } else { "off" }
        ),
        None => format!(
            "Windows (no Wine); Wine workarounds: {}",
            if wine_fixes() { "forced on" } else { "off" }
        ),
    }
}

#[cfg(windows)]
fn detect() -> Option<Wine> {
    use std::ffi::{CStr, c_char};
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
    type Text = unsafe extern "C" fn() -> *const c_char;
    type Host = unsafe extern "C" fn(*mut *const c_char, *mut *const c_char);
    let text = |p: *const c_char| -> String {
        if p.is_null() {
            String::new()
        } else {
            // SAFETY: Wine returns NUL-terminated static strings.
            unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
        }
    };
    // SAFETY: plain lookups in ntdll, which is always loaded; the functions
    // have these signatures in every Wine since 1.x.
    unsafe {
        let ntdll = GetModuleHandleA(c"ntdll.dll".as_ptr().cast());
        if ntdll.is_null() {
            return None;
        }
        let version = GetProcAddress(ntdll, c"wine_get_version".as_ptr().cast())?;
        let version: Text = std::mem::transmute(version);
        let mut wine = Wine {
            version: text(version()),
            ..Wine::default()
        };
        if let Some(build) = GetProcAddress(ntdll, c"wine_get_build_id".as_ptr().cast()) {
            let build: Text = std::mem::transmute(build);
            wine.build = text(build());
        }
        if let Some(host) = GetProcAddress(ntdll, c"wine_get_host_version".as_ptr().cast()) {
            let host: Host = std::mem::transmute(host);
            let (mut sys, mut release) = (std::ptr::null(), std::ptr::null());
            host(&mut sys, &mut release);
            wine.host = text(sys);
            wine.release = text(release);
        }
        Some(wine)
    }
}

#[cfg(not(windows))]
fn detect() -> Option<Wine> {
    None
}

#[cfg(test)]
mod tests {
    use super::parse_switch;

    #[test]
    fn the_switch_reads_auto_on_and_off() {
        assert_eq!(parse_switch(None), None);
        assert_eq!(parse_switch(Some("")), None);
        assert_eq!(parse_switch(Some("AUTO")), None);
        for off in ["0", "off", "false", "No"] {
            assert_eq!(parse_switch(Some(off)), Some(false), "{off}");
        }
        for on in ["1", "on", "yes", "true"] {
            assert_eq!(parse_switch(Some(on)), Some(true), "{on}");
        }
    }

    #[cfg(not(windows))]
    #[test]
    fn no_wine_off_windows() {
        assert!(!super::on_wine());
        assert!(super::summary().starts_with("Windows"));
    }
}
