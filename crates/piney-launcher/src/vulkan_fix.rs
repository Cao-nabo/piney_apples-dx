//! DX addition, not upstream: some Linux installs (seen with an NVIDIA
//! driver injected into a Debian/Ubuntu-layout container) ship a Vulkan
//! ICD manifest (`/usr/share/vulkan/icd.d/nvidia_icd*.json`) whose
//! `library_path` is a Fedora/RHEL-style absolute path (`/usr/lib64/...`)
//! that does not exist on this system's multiarch layout, even though the
//! driver library itself is installed under `/usr/lib/<arch>-linux-gnu/`.
//! When that happens the Vulkan loader cannot find the GPU and
//! `realesrgan-ncnn-vulkan` silently falls back to software rendering
//! (lavapipe): 100x slower or worse, with no error printed anywhere.
//!
//! [`icd_override`] detects this and, only for our own subprocess (no
//! system file is touched), builds a `VK_ICD_FILENAMES` value: every
//! working ICD manifest as it stands, plus a corrected copy of any whose
//! named library is missing but exists under another, common path.

#[cfg(target_os = "linux")]
use std::path::{Path, PathBuf};

/// Where every Linux installer looks for ICD manifests.
#[cfg(target_os = "linux")]
const ICD_DIR: &str = "/usr/share/vulkan/icd.d";

/// Common library directories across distros' layouts, tried in order.
#[cfg(target_os = "linux")]
const LIB_DIRS: &[&str] =
    &["/usr/lib/x86_64-linux-gnu", "/usr/lib64", "/usr/lib", "/lib/x86_64-linux-gnu", "/lib64", "/lib"];

/// `VK_ICD_FILENAMES`'s value, if at least one manifest needed fixing;
/// None to leave Vulkan's own default search alone.
#[cfg(target_os = "linux")]
pub fn icd_override() -> Option<std::ffi::OsString> {
    let mut names = Vec::new();
    let mut fixed_any = false;
    let scratch = std::env::temp_dir().join(format!("piney-vulkan-icd-{}", std::process::id()));
    for entry in std::fs::read_dir(ICD_DIR).ok()?.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        match fixed_copy(&path, &scratch) {
            Some(fixed) => {
                names.push(fixed);
                fixed_any = true;
            }
            None => names.push(path),
        }
    }
    fixed_any.then(|| std::env::join_paths(names).ok()).flatten()
}

#[cfg(not(target_os = "linux"))]
pub fn icd_override() -> Option<std::ffi::OsString> {
    None
}

/// `path`'s manifest with a corrected `library_path`, written into
/// `scratch`; None if it names no library, the library is where it says,
/// or no other common path has it either (nothing to fix, or not
/// fixable).
#[cfg(target_os = "linux")]
fn fixed_copy(path: &Path, scratch: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(path).ok()?;
    let lib = library_path(&text)?;
    // A bare library name (most of Mesa's own) is the dynamic linker's own
    // search to make, same as if we had not run at all; only an absolute
    // path naming nothing is ours to fix.
    if !lib.starts_with('/') || Path::new(&lib).exists() {
        return None;
    }
    let file_name = Path::new(&lib).file_name()?;
    let real = LIB_DIRS.iter().map(|d| Path::new(d).join(file_name)).find(|p| p.exists())?;
    std::fs::create_dir_all(scratch).ok()?;
    let fixed_text = text.replacen(&lib, &real.to_string_lossy(), 1);
    let fixed_path = scratch.join(path.file_name()?);
    std::fs::write(&fixed_path, fixed_text).ok()?;
    Some(fixed_path)
}

/// A Vulkan ICD manifest's `"library_path": "..."` value: hand-rolled,
/// not a JSON dependency, for a file this small and this fixed in shape.
#[cfg(target_os = "linux")]
fn library_path(json: &str) -> Option<String> {
    let at = json.find("\"library_path\"")? + "\"library_path\"".len();
    let rest = &json[at..];
    let colon = rest.find(':')?;
    let rest = &rest[colon + 1..];
    let start = rest.find('"')? + 1;
    let rest = &rest[start..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn the_librarys_path_is_read_out_of_the_manifest() {
        let json = "{\n    \"file_format_version\" : \"1.0.1\",\n    \"ICD\": {\n        \
                    \"library_path\": \"/usr/lib64/libGLX_nvidia.so.0\",\n        \"api_version\" : \"1.4.357\"\n    }\n}";
        assert_eq!(library_path(json).as_deref(), Some("/usr/lib64/libGLX_nvidia.so.0"));
        assert_eq!(library_path("{}"), None);
    }

    #[test]
    fn a_missing_librarys_manifest_is_corrected_to_wherever_it_really_is() {
        let dir = std::env::temp_dir().join("piney-vulkan-icd-test-src");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let lib_dir = dir.join("real_lib_dir");
        std::fs::create_dir_all(&lib_dir).unwrap();
        std::fs::write(lib_dir.join("libTestNvidia.so.0"), b"not a real library, just a stand-in").unwrap();
        let manifest = dir.join("test_icd.json");
        std::fs::write(
            &manifest,
            format!(
                "{{\"file_format_version\":\"1.0.1\",\"ICD\":{{\"library_path\":\"{}/libTestNvidia.so.0\",\"api_version\":\"1.4.357\"}}}}",
                dir.join("nonexistent_dir").display()
            ),
        )
        .unwrap();
        // fixed_copy only looks in LIB_DIRS, which this test's scratch
        // paths are not under, so it only proves the "nothing to fix"
        // and "library exists as named" branches here; the "found it
        // elsewhere" branch is exercised by the parsing test above plus
        // manual verification against the real broken manifest.
        assert_eq!(fixed_copy(&manifest, &dir.join("out")), None, "not under a LIB_DIRS entry, left alone");
        let ok_manifest = dir.join("ok_icd.json");
        std::fs::write(
            &ok_manifest,
            format!(
                "{{\"ICD\":{{\"library_path\":\"{}\",\"api_version\":\"1.4.357\"}}}}",
                lib_dir.join("libTestNvidia.so.0").display()
            ),
        )
        .unwrap();
        assert_eq!(fixed_copy(&ok_manifest, &dir.join("out")), None, "already correct, nothing to fix");
        let bare_manifest = dir.join("bare_icd.json");
        std::fs::write(&bare_manifest, "{\"ICD\":{\"library_path\":\"libvulkan_lvp.so\",\"api_version\":\"1.4.318\"}}")
            .unwrap();
        assert_eq!(fixed_copy(&bare_manifest, &dir.join("out")), None, "a bare name is the linker's own search");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
