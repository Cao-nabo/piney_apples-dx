//! DX addition, not upstream: loads a texture's upscaled replacement from a
//! texpack folder (built by `piney-texpack`) if one is configured and has
//! it, instead of the disc's own copy. The game's own files and memory are
//! never touched; with no texpack configured this does nothing.

use std::sync::OnceLock;

use crate::assets::Image;

/// `PINEY_TEXPACK=DIR` points at a folder of `<file>_<texture>_<clut>.tex`
/// files (`piney-texpack pack`'s output). Read once per process.
fn pack_dir() -> Option<&'static str> {
    static DIR: OnceLock<Option<String>> = OnceLock::new();
    DIR.get_or_init(|| std::env::var("PINEY_TEXPACK").ok()).as_deref()
}

/// The texpack's replacement for `(file, texture, clut)`, level 0, if a
/// texpack is configured and has that file. `.tex`'s own format (written by
/// `piney-texpack`): `b"PnTx"`, a mip count (u32 LE), then each level's
/// width, height (u32 LE each) and raw RGBA8 (bottom-up row order, matching
/// [`crate::assets::Image`]'s own).
pub fn load(file: &str, texture: u32, clut: u32) -> Option<Image> {
    let dir = pack_dir()?;
    let path = std::path::Path::new(dir).join(format!("{file}_{texture}_{clut}.tex"));
    let data = std::fs::read(path).ok()?;
    let rest = data.strip_prefix(b"PnTx")?;
    let (count, rest) = rest.split_at_checked(4)?;
    if u32::from_le_bytes(count.try_into().ok()?) == 0 {
        return None;
    }
    let (w, rest) = rest.split_at_checked(4)?;
    let (h, rest) = rest.split_at_checked(4)?;
    let (width, height) = (u32::from_le_bytes(w.try_into().ok()?), u32::from_le_bytes(h.try_into().ok()?));
    let want = (width as usize) * (height as usize) * 4;
    let rgba = rest.get(..want)?.to_vec();
    Some(Image { width, height, levels: 1, rgba })
}
