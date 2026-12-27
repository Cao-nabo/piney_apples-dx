# Upscaled textures (Piney Applez DX)

The game's textures are early-2000s PS2 art, mostly 32 to 256 pixels (some up to 1024). This optional
step redraws them larger, once, with an AI upscaler (Real-ESRGAN), and the renderer swaps them in while
the game still thinks it has its own.

Two of the disc's own textures at 4x, both cropped to the same spot on the original (256 x 256) and the
upscale it was made from (1024 x 1024):

| before | after (4x) |
| --- | --- |
| ![A face texture, blurred by its own low resolution](../images/dx/texture-upscale-eye-before.png) | ![The same texture upscaled 4x, the eye, brow and lashes defined](../images/dx/texture-upscale-eye-after.png) |
| ![A character portrait texture, soft and indistinct](../images/dx/texture-upscale-portrait-before.png) | ![The same portrait upscaled 4x, the hair strands, collar and canvas-like background texture all defined](../images/dx/texture-upscale-portrait-after.png) |

## Using it

In the launcher's **Settings**, **Display**: turn on **Upscale textures with AI (Real-ESRGAN)**, pick
how many times larger (2x to 4x) with **Texture upscale factor**, then either press **Upscale now** (if
Infection's disc is already built — no full rebuild needed) or just build or rebuild the game normally.
Real-ESRGAN itself is downloaded once, automatically, the first time you turn the switch on (Linux only
for now; Windows and macOS need the manual steps below until it is bundled for them too). Nothing on
your disc or in the game's own files is touched — a texpack lives entirely in the port's own folder, and
turning the switch back off is enough to undo it.

![The switch, the upscale factor and Upscale now, in Settings > Display](../images/dx/texture-upscale-settings.png)

### By hand, or on Windows and macOS for now

The same two tools the launcher drives, run yourself, with your own copy of `realesrgan-ncnn-vulkan`
(get it from [Real-ESRGAN's releases](https://github.com/xinntao/Real-ESRGAN/releases)):

```sh
# Does extract, upscale and pack in one step, reading straight from the disc image:
piney-texpack run /path/to/infection.iso /path/to/realesrgan-ncnn-vulkan realesrgan-x4plus 2 /path/to/texpack

# Or the three steps apart, if you want to upscale the PNGs yourself in between:
piney-texpack extract /path/to/infection.iso /path/to/extracted
for f in /path/to/extracted/*.png; do
  realesrgan-ncnn-vulkan -i "$f" -o "$f" -n realesrgan-x4plus -s 2
done
piney-texpack pack /path/to/extracted /path/to/texpack
```

Then point the game at it:

```sh
PINEY_TEXPACK=/path/to/texpack ./piney-game
```

## What it does and does not do

- It never touches the disc files or the game's own texture memory. A texpack is a folder of
  `<file>_<texture>_<clut>.tex` files; delete it, or unset `PINEY_TEXPACK`, and the game is as it was.
- A texture is found by its stable identity (the CCS file it came from, its texture object and its
  palette object — the same identity `piney-render`'s `TexKey::Ccs` already uses internally), not a
  memory address, so it survives rebuilds.
- Textures smaller than 32 pixels a side are skipped by default (`--min` changes this) — there is little
  real detail in art that small for an upscaler to work with.
- It invents plausible detail; it does not recover real detail. Try more than one Real-ESRGAN model if
  the result looks too smoothed or too grainy for your taste.
- `piney-texpack pack` always builds a full mip chain down to 1x1 from whatever size you upscaled to,
  regardless of the original texture's own mip count, so the renderer never runs out of levels to ask
  for.

## How it works

`piney-texpack extract` reads the disc image's CCS files with the same decoder the game itself uses
(`piney_data::texture`), decodes each unique texture's base level to RGBA, and writes one PNG per
texture plus a manifest. You upscale those PNGs yourself, in place, with whatever Real-ESRGAN build and
model/scale you like — this step needs a real GPU with Vulkan. `piney-texpack pack` reads the upscaled
PNGs back, builds the mip chain with a box filter, and writes `piney-render`'s own `.tex` format: a
magic, a mip count, and each level's width, height and raw RGBA8 — uncompressed, so the renderer needs
no new decode dependency, just a read and a byte-slice. At runtime, `piney-render`'s texture loader
(`crates/piney-render/src/texpack.rs`) checks `PINEY_TEXPACK` for a matching file before falling back to
the disc's own copy.

Credits: [Real-ESRGAN](https://github.com/xinntao/Real-ESRGAN) (BSD-3-Clause) and its ncnn-Vulkan build,
downloaded for you on Linux; on Windows and macOS, or to run it by hand, get your own copy from their
releases page.
