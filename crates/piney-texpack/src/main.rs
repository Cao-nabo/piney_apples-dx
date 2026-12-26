//! DX addition, not upstream: extracts the game's textures so they can be
//! AI-upscaled offline (Real-ESRGAN), then packs the upscaled results into
//! a texpack the renderer swaps in at load time. Either as two manual
//! steps, with the upscale (which needs a real GPU) by hand in between:
//!
//! ```sh
//! piney-texpack extract DISC.iso OUT_DIR [--min PIXELS]
//! # upscale every PNG in OUT_DIR in place with realesrgan-ncnn-vulkan,
//! # same filenames, same folder
//! piney-texpack pack OUT_DIR TEXPACK_DIR
//! ```
//!
//! or as one step driving realesrgan-ncnn-vulkan itself (what
//! `piney-launcher`'s texture upscale option runs):
//!
//! ```sh
//! piney-texpack run DISC.iso REALESRGAN_BIN MODEL SCALE TEXPACK_DIR [--min PIXELS]
//! ```
//!
//! A texpack is a folder of `<file>_<texture>_<clut>.tex` files, one per
//! upscaled texture, read by [`piney_render`]'s loader when present instead
//! of the disc's own copy. Deleting the folder (or not passing `--texpack`)
//! reverts to the original textures; nothing on disc or in the game's own
//! data is touched.

use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use piney_data::archive::{Archive, Origin};
use piney_data::ccs::Ccs;
use piney_data::iso::Iso;
use piney_data::texture::{self, flip_rows};

const USAGE: &str = "usage: piney-texpack extract DISC.iso OUT_DIR [--min PIXELS] | pack OUT_DIR TEXPACK_DIR | run DISC.iso REALESRGAN_BIN MODEL SCALE TEXPACK_DIR [--min PIXELS]";

/// `say TEXT` and `done`/`failed TEXT`, the same two lines of
/// `piney-launcher`'s own build subprocess protocol
/// (`piney-launcher/src/builder.rs`'s `Message`) — so `run`'s stdout can be
/// read by the exact same line-reading code, for a second, simpler job
/// alongside the main disc build.
fn say(text: &str) {
    println!("say {}", text.replace('\\', "\\\\").replace('\n', "\\n").replace('\r', "\\r"));
}

/// Below this many pixels a side, a texture is UI/mask art not worth an AI
/// upscale (matches the spirit of Otogi's texpack's 32px floor).
const DEFAULT_MIN: u32 = 32;

/// 2D UI/HUD chrome: the desktop overlay and its wallpapers, the dialogue
/// window, the controller-settings menu, the bitmap font and the map's
/// arrow icon (`piney-desktop`'s `DESK_FILE`/`WINDOW_FILE`/`CONTROL_FILE`/
/// `FONT_FILE`, `piney-toppage`'s `TOP_FILE`, `piney-world`'s `xallow0`).
/// Skipped by name regardless of size and left at native res, for two
/// separate reasons: Real-ESRGAN is a photo/anime model with no notion of
/// flat-palette, dithered, hard-edged PS2 UI art and turns it to blocky
/// noise; and at least `xwindow` (and likely `xasc00`, the font) are drawn
/// as a fixed pixel-cell grid — the game's own code picks each glyph or
/// icon by a hardcoded pixel offset sized for the original resolution, so
/// *any* resize at all (even a safe, AI-free one) points those offsets at
/// the wrong part of the now-bigger image. Resizing this file family is
/// not just risky, it is wrong.
const UI_FILES: &[&str] =
    &["xddesk01", "xddwall0", "xddwall1", "xddwall2", "xwindow", "xcontrol", "xasc00", "xdttopen0", "xallow0"];

/// `piney-render`'s `TexKey::Ccs`'s stable identity, as a filename stem:
/// the file it came from, its texture object and its palette object —
/// disc-static, never a memory address.
fn key_name(file: &str, texture: u32, clut: u32) -> String {
    format!("{file}_{texture}_{clut}")
}

fn main() -> std::process::ExitCode {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        Some("extract") => extract(args),
        Some("pack") => pack(args),
        Some("run") => return run(args),
        _ => {
            eprintln!("{USAGE}");
            return std::process::ExitCode::from(2);
        }
    }
    std::process::ExitCode::SUCCESS
}

/// Decode every CCS texture `min` pixels a side and up to a PNG in
/// `out_dir`, plus a manifest of `name width height` lines. Returns
/// (extracted, skipped-as-too-small). `disc` is a `.iso` disc image — the
/// same one `piney-build`/the game itself reads `DATA/DATA.BIN` from, no
/// separate extraction needed.
fn extract_impl(disc: &Path, out_dir: &Path, min: u32) -> (u32, u32) {
    fs::create_dir_all(out_dir).expect("create OUT_DIR");
    let mut iso = Iso::open(disc).expect("open the disc image");
    let arc = Archive::read(&mut iso, &Origin::Data).expect("read DATA/DATA.BIN off the disc");
    let mut manifest = String::new();
    let (mut count, mut skipped) = (0u32, 0u32);
    for m in arc.members() {
        let Ok(bytes) = arc.inflate(m) else { continue };
        let Ok(c) = Ccs::parse(bytes) else { continue };
        let Ok((textures, cluts)) = texture::read(&c) else { continue };
        let stem = m.stem();
        if UI_FILES.contains(&stem.as_str()) {
            skipped += textures.len() as u32;
            continue;
        }
        for t in &textures {
            let (w, h) = (t.width(0), t.height(0));
            if w < min || h < min {
                skipped += 1;
                continue;
            }
            let Some(clut) = cluts.get(&t.clut) else { continue };
            let Ok(mut rgba) = t.rgba(clut, 0) else { continue };
            // The engine keeps rows bottom-up; flip to normal top-down
            // order so the PNG previews and upscales look right. pack
            // flips back.
            flip_rows(&mut rgba, w);
            let name = key_name(&stem, t.object, t.clut);
            let png = piney_data::png::encode(w, h, &rgba);
            fs::write(out_dir.join(format!("{name}.png")), png).expect("write texture PNG");
            manifest.push_str(&format!("{name} {w} {h}\n"));
            count += 1;
        }
    }
    fs::write(out_dir.join("manifest.txt"), manifest).expect("write manifest");
    (count, skipped)
}

fn extract(mut args: impl Iterator<Item = String>) {
    let disc = args.next().unwrap_or_else(|| usage_exit());
    let out_dir = args.next().unwrap_or_else(|| usage_exit());
    let mut min = DEFAULT_MIN;
    while let Some(a) = args.next() {
        if a == "--min" {
            min = args.next().and_then(|v| v.parse().ok()).unwrap_or_else(|| usage_exit());
        }
    }
    let (count, skipped) = extract_impl(Path::new(&disc), Path::new(&out_dir), min);
    println!("{count} textures extracted ({min}px and up), {skipped} skipped as smaller than that");
    println!();
    println!("Next: upscale every PNG in {out_dir} in place with realesrgan-ncnn-vulkan");
    println!("(keep the filenames exactly as they are), then:");
    println!("  piney-texpack pack {out_dir} <texpack dir>");
}

/// Read back `upscaled_dir`'s manifest and PNGs (as `extract_impl` wrote
/// them, now upscaled in place), rebuild each one's mip chain and write
/// `texpack_dir`'s `.tex` files. Returns (packed, missing).
fn pack_impl(upscaled_dir: &Path, texpack_dir: &Path) -> (u32, u32) {
    fs::create_dir_all(texpack_dir).expect("create TEXPACK_DIR");
    let manifest_path = upscaled_dir.join("manifest.txt");
    let manifest = fs::read_to_string(&manifest_path)
        .unwrap_or_else(|e| panic!("{}: {e} (run `extract` into this folder first)", manifest_path.display()));
    let (mut count, mut missing) = (0u32, 0u32);
    for line in manifest.lines() {
        let mut it = line.split_whitespace();
        let (Some(name), Some(ow), Some(oh)) = (it.next(), it.next(), it.next()) else { continue };
        let (ow, oh): (u32, u32) = (ow.parse().unwrap(), oh.parse().unwrap());
        let path = upscaled_dir.join(format!("{name}.png"));
        let Ok(bytes) = fs::read(&path) else {
            eprintln!("missing, skipped: {name}.png");
            missing += 1;
            continue;
        };
        let (w, h, rgba) = decode_png(&bytes).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        if w < ow || h < oh {
            eprintln!("{name}: upscaled ({w}x{h}) is smaller than the original ({ow}x{oh}), skipped");
            continue;
        }
        let mut mips = build_mip_chain(w, h, rgba);
        for (mw, _, m_rgba) in &mut mips {
            flip_rows(m_rgba, *mw);
        }
        write_tex_file(texpack_dir, name, &mips);
        count += 1;
    }
    (count, missing)
}

fn pack(mut args: impl Iterator<Item = String>) {
    let upscaled_dir = args.next().unwrap_or_else(|| usage_exit());
    let texpack_dir = args.next().unwrap_or_else(|| usage_exit());
    let (count, missing) = pack_impl(Path::new(&upscaled_dir), Path::new(&texpack_dir));
    println!("{count} textures packed into {texpack_dir}{}", if missing > 0 { format!(" ({missing} missing)") } else { String::new() });
}

/// `extract`, an in-place `realesrgan-ncnn-vulkan -i -o` batch upscale
/// (folder to folder, not in place — a scratch `upscaled` folder beside the
/// extracted one), then `pack`, all as one step: what `piney-launcher`'s
/// texture upscale option drives. Prints `say`/`done`/`failed` lines (see
/// [`say`]) for the same reader `piney-launcher` already has for its main
/// disc build.
fn run(mut args: impl Iterator<Item = String>) -> std::process::ExitCode {
    let disc = args.next().unwrap_or_else(|| usage_exit());
    let engine = args.next().unwrap_or_else(|| usage_exit());
    let model = args.next().unwrap_or_else(|| usage_exit());
    let scale = args.next().unwrap_or_else(|| usage_exit());
    let texpack_dir = args.next().unwrap_or_else(|| usage_exit());
    let mut min = DEFAULT_MIN;
    while let Some(a) = args.next() {
        if a == "--min" {
            min = args.next().and_then(|v| v.parse().ok()).unwrap_or_else(|| usage_exit());
        }
    }
    let scratch = std::env::temp_dir().join(format!("piney-texpack-{}", std::process::id()));
    let (extracted_dir, upscaled_dir) = (scratch.join("extracted"), scratch.join("upscaled"));
    let fail = |msg: String| -> std::process::ExitCode {
        println!("failed {}", msg.replace('\\', "\\\\").replace('\n', "\\n").replace('\r', "\\r"));
        std::process::ExitCode::FAILURE
    };

    say("Finding textures to upscale...");
    let (count, skipped) = extract_impl(Path::new(&disc), &extracted_dir, min);
    say(&format!("{count} textures found ({min}px and up), {skipped} skipped as too small"));
    fs::create_dir_all(&upscaled_dir).expect("create scratch upscaled dir");

    say(&format!("Upscaling {count} textures (this can take a while)..."));
    let status = Command::new(&engine)
        .args(["-i", extracted_dir.to_str().unwrap(), "-o", upscaled_dir.to_str().unwrap(), "-n", &model, "-s", &scale, "-f", "png"])
        .spawn();
    let mut child = match status {
        Ok(c) => c,
        Err(e) => {
            let _ = fs::remove_dir_all(&scratch);
            return fail(format!("could not run {engine}: {e}"));
        }
    };
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    let _ = fs::remove_dir_all(&scratch);
                    return fail(format!("{engine} exited with {status}"));
                }
                break;
            }
            Ok(None) => {
                let done = fs::read_dir(&upscaled_dir).map(|d| d.count()).unwrap_or(0);
                say(&format!("Upscaling: {done} / {count} textures"));
                std::thread::sleep(Duration::from_secs(1));
            }
            Err(e) => {
                let _ = fs::remove_dir_all(&scratch);
                return fail(format!("waiting on {engine}: {e}"));
            }
        }
    }
    fs::copy(extracted_dir.join("manifest.txt"), upscaled_dir.join("manifest.txt")).expect("carry the manifest over");

    say("Packing the upscaled textures...");
    let (packed, missing) = pack_impl(&upscaled_dir, Path::new(&texpack_dir));
    let _ = fs::remove_dir_all(&scratch);
    say(&format!("{packed} textures packed into {texpack_dir}{}", if missing > 0 { format!(" ({missing} missing)") } else { String::new() }));
    println!("done");
    std::process::ExitCode::SUCCESS
}

fn usage_exit() -> ! {
    panic!("{USAGE}");
}

/// A minimal PNG reader: just enough for realesrgan-ncnn-vulkan's own
/// output (8-bit RGB or RGBA, no interlacing), via the `png` crate.
fn decode_png(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    let decoder = png::Decoder::new(bytes);
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
    let rgba = match info.color_type {
        png::ColorType::Rgba => buf,
        png::ColorType::Rgb => {
            let (chunks, _) = buf.as_chunks::<3>();
            let mut out = Vec::with_capacity(chunks.len() * 4);
            for px in chunks {
                out.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
            out
        }
        other => return Err(format!("unsupported PNG colour type {other:?}")),
    };
    Ok((info.width, info.height, rgba))
}

/// A simple box-filter mip chain down to 1x1, so the texpack always has at
/// least as many levels as the engine could ever ask for.
fn build_mip_chain(w: u32, h: u32, rgba: Vec<u8>) -> Vec<(u32, u32, Vec<u8>)> {
    let mut mips = vec![(w, h, rgba)];
    loop {
        let &(pw, ph, ref prev) = mips.last().unwrap();
        if pw <= 1 && ph <= 1 {
            break;
        }
        let (nw, nh) = ((pw / 2).max(1), (ph / 2).max(1));
        let mut next = vec![0u8; (nw * nh * 4) as usize];
        for y in 0..nh {
            for x in 0..nw {
                let sample = |sx: u32, sy: u32, c: usize| -> u32 {
                    let (sx, sy) = (sx.min(pw - 1), sy.min(ph - 1));
                    u32::from(prev[((sy * pw + sx) * 4) as usize + c])
                };
                for c in 0..4 {
                    let (x0, y0) = (x * 2, y * 2);
                    let sum = sample(x0, y0, c) + sample(x0 + 1, y0, c) + sample(x0, y0 + 1, c) + sample(x0 + 1, y0 + 1, c);
                    next[((y * nw + x) * 4) as usize + c] = (sum / 4) as u8;
                }
            }
        }
        mips.push((nw, nh, next));
    }
    mips
}

/// The texpack's own file format: `b"PnTx"`, a mip count (u32 LE), then
/// each level's width, height (u32 LE each) and raw RGBA8 bytes in the
/// engine's stored (bottom-up) row order — no compression, so the renderer
/// needs no new decode dependency, just a read and a byte-slice.
fn write_tex_file(dir: &Path, name: &str, mips: &[(u32, u32, Vec<u8>)]) {
    let mut out = Vec::new();
    out.extend_from_slice(b"PnTx");
    out.extend_from_slice(&(mips.len() as u32).to_le_bytes());
    for (w, h, rgba) in mips {
        out.extend_from_slice(&w.to_le_bytes());
        out.extend_from_slice(&h.to_le_bytes());
        out.extend_from_slice(rgba);
    }
    fs::write(dir.join(format!("{name}.tex")), out).expect("write .tex file");
}
