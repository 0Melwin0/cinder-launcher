<p align="center">
  <img src="docs/art/banner.png" alt="Cinder Launcher" width="100%" />
</p>

<p align="center">
  <b>A fast, small Minecraft launcher.</b><br/>
  Instances like Prism, mods and modpacks like CurseForge, a library like Steam,
  in a 17 MB app that opens in half a second.
</p>

---

<p align="center">
  <img src="docs/art/screenshot-discover.png" alt="Discover: mods from Modrinth filtered to the chosen instance" width="49%" />
  <img src="docs/art/screenshot-home.png" alt="Home: the last played instance, ready to play" width="49%" />
</p>

## Download

Get the Windows installer from the [latest release](https://github.com/0Melwin0/cinder-launcher/releases/latest).
It isn't code-signed yet, so Windows may say "Windows protected your PC": choose
**More info → Run anyway**. You need a Microsoft account that owns Minecraft: Java Edition.
From 0.1.1 on, Cinder tells you when a new version is out and installs it when you say so.

## What it is

Cinder Launcher is a desktop launcher for Minecraft: Java Edition, written in Rust with a
Tauri + Svelte interface. It does what the big launchers do, without running a web
browser in the background:

- **Instances.** Any release or snapshot, each in its own folder with
  its own mods, worlds and settings. Search, sort, favourite, copy and repair them.
  500 instances list in 0.16 ms.
- **Mod loaders.** Fabric, Quilt, Forge and NeoForge install in one click. Old Forge
  installers like the one for 1.8.9 work too.
- **Mods, resource packs and shaders.** Search Modrinth from the Discover
  page, filtered to the instance you picked or by version, loader and category, sorted by
  downloads or followers. CurseForge is coming soon. Install with every required dependency.
  Update everything with one button, including jars you added by hand.
- **Modpacks.** Install Modrinth packs from Discover or a file, or import a Prism Launcher
  export, with the memory the pack recommends. CurseForge packs import too, but for now
  you add their mods by hand. Updates
  show what will change first and keep the configs you edited and the mods you added.
  Export any instance as a pack.
- **Your own servers.** Run Minecraft servers on your computer: vanilla or modded, from
  scratch or from one of your instances, with client-only mods left out. Live console,
  player lists, world backups while people play, and a button to join.
- **Bedrock too.** Starts Minecraft for Windows if you have it. One switch lets Bedrock
  players (phones, consoles, Windows) join your server, through [Geyser](https://geysermc.org).
  It needs the newest Minecraft on a vanilla, Fabric or NeoForge server.
- **What's inside.** Each instance has tabs for its worlds (with one-click zip backups
  and restore), screenshots and server list (with live status). A Skins tab shows
  skins and capes on a 3D character before you wear them, and keeps your old skins.
- **Yours to shape.** Pick any accent colour, a background tone (charcoal, graphite,
  slate or black), corner roundness, interface size and spacing, or put a video behind
  it all. Give instances an icon from a set of glyphs or your own image. Settings are
  split into tabs and save as you change them.
- **Launch the way you like.** Global Java and JVM arguments, pre-launch, wrapper and
  post-exit commands, environment variables, fullscreen and window size, a download
  speed limit, and what the launcher window does while you play. Each instance can
  override any of them.
- **Speed.** A 589 MB game installs at line rate (22.6 s on a 26 MiB/s connection).
  Checking every file takes 0.34 s. Repairing touches only the broken files.
- **Small and honest.** About 42 MB of memory and a 27 MB program (7 MB to download). Mod files stay plain
  files in plain folders, and nothing is hidden in a database.
- **Microsoft accounts.** Sign-in is built in, with tokens kept in the system keyring and
  never written to a file. Cinder's app ID is built in and approved by Mojang, so
  there is nothing to set up. Forks need their own; see
  [docs/AUTH_SETUP.md](docs/AUTH_SETUP.md).

The name, the mark and the colours are explained in [docs/BRAND.md](docs/BRAND.md).
For design decisions and API research see [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md),
and for what is done and what's next see [docs/ROADMAP.md](docs/ROADMAP.md).

## Building

You need Rust (stable), Node.js 20+ and, on Windows, the WebView2 runtime (built into
Windows 11).

```powershell
cd app
npm install
npx tauri dev                      # run the app with hot reload
npx tauri build --no-bundle        # release build: target\release\launcher-app.exe
```

`node scripts/release.mjs notes.md` builds a signed release (it needs the signing key).

Everything also works from the command line (`launcher-cli`, run as `cinder`):

```powershell
cargo run --release -p launcher-cli -- --help
```

## Progress

M0 (foundation) and M1 (launching vanilla) are done: download engine, version
install/verify/repair, Java runtimes, and launching any vanilla version. Microsoft
sign-in (M2) is implemented and tested against mock servers, and Mojang has approved
Cinder's app ID, which is built in. The CLI can also launch in offline mode for
development.

M3 adds instances and the desktop app.
The UI is in `app/src`, the Tauri commands in `app/src-tauri`. Settings → Background
imports a video, GIF or image to show behind the launcher, with sliders for how visible
and how blurred it is.

M4 adds mod loaders: Fabric, Quilt, Forge and NeoForge, chosen when creating an instance
or from the CLI:

```powershell
cargo run --release -p launcher-cli -- --data .launcher-data loaders neoforge 26.4.1
cargo run --release -p launcher-cli -- --data .launcher-data launch 26.4.1 --loader fabric --offline Dev
```

M5 adds content: Discover searches Modrinth (CurseForge is built, but off until they approve Cinder) for
mods, resource packs and shaders that fit the chosen instance, and installs them with
their required dependencies. Each instance has a Content tab to enable, disable, remove
and update what's installed:

```powershell
cargo run --release -p launcher-cli -- mods search sodium --game 26.4.1 --loader fabric
cargo run --release -p launcher-cli -- mods add iris --game-dir <instance>\minecraft --game 26.4.1 --loader fabric
cargo run --release -p launcher-cli -- mods update --game-dir <instance>\minecraft --game 26.4.1 --loader fabric --apply
```

After M5 came a round of customisation: themes, tabbed settings, instance glyph icons,
Discover category filters, and launch options. Launch commands get the same `INST_*`
variables as Prism Launcher, so existing scripts keep working.

M6 adds modpacks, and the instance gets Worlds, Screenshots and Servers tabs:

```powershell
cargo run --release -p launcher-cli -- pack install fabulously-optimized --provider modrinth --dir <folder>
cargo run --release -p launcher-cli -- pack update --dir <folder>
cargo run --release -p launcher-cli -- pack export --dir <folder> --out mine.mrpack --name Mine --game 26.3 --loader fabric:0.20.1 --include config
cargo run --release -p launcher-cli -- saves worlds --game-dir <folder>\minecraft
```

The Servers tab hosts real servers: vanilla, Fabric, Quilt, Forge and NeoForge. Starting one
needs your own acceptance of the [Minecraft EULA](https://aka.ms/MinecraftEULA), asked for
each server.

```powershell
cargo test --workspace
cargo run --release -p launcher-cli -- --data .launcher-data versions
cargo run --release -p launcher-cli -- --data .launcher-data install latest-release
cargo run --release -p launcher-cli -- --data .launcher-data java list
cargo run --release -p launcher-cli -- --data .launcher-data launch latest-release --offline DevPlayer
```

## Measured (2026-12-20, Windows 11, release build, 32 connections)

| Scenario (Minecraft 26.4.1: 75 libraries, 5,404 assets, 589 MiB) | Time |
|---|---|
| Fresh install | 22.6 s (≈26 MiB/s, line-rate bound) |
| Repair: 1 corrupted asset + 1 deleted client jar | 1.8 s, only the 2 files re-fetched |
| Full SHA-1 re-verify, nothing to do | 0.34 s |
| Size-only re-verify (`--fast-verify`) | 0.12 s |
| Launch preparation, everything installed (verify + Java check + natives + args) | 0.33–0.39 s |
| 26.4.1 from process start to fully loaded (sound engine, atlases) | ≈8 s (the game itself) |
| Java discovery | 0.18 s |
| Desktop app: process start to window shown (release) | 0.53–0.87 s, ≈42 MB memory, 17 MB exe |
| 500 instances: cold index open + list / search | 41 ms / 0.16 ms |
| Loader first install (26.4.1): Fabric / Quilt / NeoForge / Forge | 0.3 s / 0.3 s / 3.3 s / 14 s |
| Loader on later launches (already installed) | 0.1 s |
| Install Iris + Sodium (dependency) from Modrinth, search to files on disk | 0.96 s |

## Licence

Cinder Launcher is available under either the [MIT](LICENSE-MIT) or the
[Apache 2.0](LICENSE-APACHE) licence, at your choice.

Cinder Launcher is not an official Minecraft product and is not approved by or
associated with Mojang or Microsoft.
