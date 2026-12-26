# Upscaled textures (Piney Applez DX)

The game's textures are early-2000s PS2 art, mostly 32 to 256 pixels (some up to 1024). This optional
step redraws them larger, once, with an AI upscaler (Real-ESRGAN), and the renderer swaps them in while
the game still thinks it has its own.

## Using it

Two steps, with your disc's data extracted (see the main README's "Building from source"):

```sh
# 1. Extract every texture worth upscaling to PNG (skips anything under 32px by default)
piney-texpack extract DATA.BIN /path/to/extracted

# 2. Upscale every PNG in that folder IN PLACE, same filenames, with your own copy of
#    realesrgan-ncnn-vulkan (not bundled; get it from
#    https://github.com/xinntao/Real-ESRGAN/releases). For example, 2x with the general model:
for f in /path/to/extracted/*.png; do
  realesrgan-ncnn-vulkan -i "$f" -o "$f" -n realesrgan-x4plus -s 2
done

# 3. Pack the upscaled PNGs into a texpack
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

`piney-texpack extract` reads `DATA.BIN`'s CCS files with the same decoder the game itself uses
(`piney_data::texture`), decodes each unique texture's base level to RGBA, and writes one PNG per
texture plus a manifest. You upscale those PNGs yourself, in place, with whatever Real-ESRGAN build and
model/scale you like — this step needs a real GPU with Vulkan. `piney-texpack pack` reads the upscaled
PNGs back, builds the mip chain with a box filter, and writes `piney-render`'s own `.tex` format: a
magic, a mip count, and each level's width, height and raw RGBA8 — uncompressed, so the renderer needs
no new decode dependency, just a read and a byte-slice. At runtime, `piney-render`'s texture loader
(`crates/piney-render/src/texpack.rs`) checks `PINEY_TEXPACK` for a matching file before falling back to
the disc's own copy.

Credits: [Real-ESRGAN](https://github.com/xinntao/Real-ESRGAN) (BSD-3-Clause) and its ncnn-Vulkan build —
not bundled here; get your own copy from their releases page.
