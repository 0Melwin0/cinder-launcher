# Cinder Launcher: name and look

![Cinder Launcher](art/banner.png)

## Why "Cinder"

A cinder is a small piece of coal that keeps glowing after the flames have gone down. It
is small and hot, and it goes on giving heat for a long time, which is what this launcher
tries to be:

- **Small.** A 17 MB program that uses about 42 MB of memory, instead of a 300 MB web
  browser running in the background.
- **Hot.** The window opens in about half a second. Installs run as fast as your
  connection allows. A modded instance that is already installed is ready to launch in a
  tenth of a second.
- **Lasting.** Your instances are plain folders. Mods are plain files. The database is
  only an index and can be rebuilt from them. Nothing you build is locked inside the
  launcher.

The name also points back to Minecraft. Every world has fire, lava and coal, and every
long-running save has a furnace burning somewhere.

## The mark

![Mark](art/logo-mark.png)

The mark is a block of charcoal, glowing from inside:

- **The block** is the game, drawn as one isometric cube.
- **The cracks** are the glow coming through: the speed inside a plain-looking shell.
- **The flame** on top is launching: the moment the game starts.
- **The square sparks** are pixels, because in this world even the embers are blocks.

The app icon puts the mark on a dark rounded tile with a faint ember edge, so it reads on
both light and dark taskbars.

## Colours

| Role | Colour | Used for |
|---|---|---|
| Ember (accent) | `#FF7A33` | Primary buttons, active tabs, progress, highlights |
| Flame | `#FFB347` | Sparks, warm highlights |
| Hot core | `#FFD36B` | Centre of the flame, the brightest glow |
| Burn | `#C2410C` | Edges of the glowing face, deep accents |
| Charcoal 0 | `#100D0C` | Window background |
| Charcoal 1 | `#171311` | Cards, sidebar |
| Charcoal 2 | `#1F1916` | Inputs, hovered rows |
| Charcoal 3 | `#2A221E` | Raised controls |
| Ash (text) | `#F4ECE7` / `#AE9F97` / `#716560` | Primary, secondary, faint text |

The greys are slightly warm (with a little red in them) instead of blue-grey, so the
whole window looks like it sits near a fire. Text on ember buttons is a dark brown
(`#2A0E02`), not black, for the same reason.

## Files

All artwork is drawn as SVG by hand, so it can be edited as text, and rendered to PNG:

| File | What |
|---|---|
| `art/logo-mark.svg` | The mark on a transparent background (also the sidebar logo) |
| `art/app-icon.svg`, `.png` | The app icon (1024 × 1024); `npx tauri icon` builds every platform size from the PNG |
| `art/banner.svg`, `.png` | The 1280 × 640 banner for the README and social previews |

## Note on names

"Minecraft" is a trademark of Mojang/Microsoft. Cinder Launcher is not affiliated with
them, and keeps "Minecraft" out of its own name, as Mojang's brand guidelines ask.
