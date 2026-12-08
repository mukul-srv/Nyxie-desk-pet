//! Optionally turn off Windows' own pop-up for apps whose notifications Nyxie
//! relays. This edits the per-app Windows setting, remembers what it changed,
//! and puts it back when the option is switched off or Nyxie is uninstalled.

use std::collections::BTreeMap;
use std::path::PathBuf;

use windows_sys::Win32::System::Registry::{
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_DWORD,
    RRF_RT_REG_DWORD,
};

const ROOT: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Notifications\\Settings\\";
const VALUE: &str = "ShowBanner";

/// App id -> the value it had before (None: it had none).
type Changed = BTreeMap<String, Option<u32>>;

fn saved_path() -> PathBuf {
    crate::store::path().with_file_name("banners.json")
}

fn saved() -> Changed {
    std::fs::read_to_string(saved_path())
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn read(key: &str) -> Option<u32> {
    let mut value = 0u32;
    let mut size = 4u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide(key).as_ptr(),
            wide(VALUE).as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&mut value as *mut u32).cast(),
            &mut size,
        )
    };
    (status == 0).then_some(value)
}

fn write(key: &str, value: Option<u32>) -> bool {
    let (key, name) = (wide(key), wide(VALUE));
    unsafe {
        match value {
            Some(value) => RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), REG_DWORD, (&value as *const u32).cast(), 4) == 0,
            None => RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) == 0,
        }
    }
}

/// App ids become key paths under ROOT. Classic apps' ids contain backslashes,
/// which Windows stores as nested keys; empty parts are refused.
fn valid(app: &str) -> bool {
    !app.is_empty() && app.len() <= 200 && !app.split('\\').any(str::is_empty) && !app.chars().any(char::is_control)
}

pub fn hide(app: &str) {
    if !valid(app) {
        return;
    }
    let mut changed = saved();
    if changed.contains_key(app) {
        return;
    }
    let key = format!("{ROOT}{app}");
    let before = read(&key);
    // Record first: a change we cannot remember is a change we cannot undo.
    changed.insert(app.to_owned(), before);
    let recorded = serde_json::to_string(&changed).is_ok_and(|text| std::fs::write(saved_path(), text).is_ok());
    if recorded && !write(&key, Some(0)) {
        crate::log("couldn't hide an app's notification banner");
    }
}

pub fn restore() {
    let changed = saved();
    if changed.is_empty() {
        return;
    }
    for (app, before) in changed.iter().filter(|(app, _)| valid(app)) {
        write(&format!("{ROOT}{app}"), *before);
    }
    let _ = std::fs::remove_file(saved_path());
}

#[cfg(test)]
#[test]
fn accepts_real_app_ids_and_refuses_malformed_ones() {
    assert!(valid("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"));
    assert!(valid(r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\WindowsPowerShell\v1.0\powershell.exe"));
    assert!(!valid(r"\Run"));
    assert!(!valid(""));
}
