# Architecture

Working name: **launcher** (rename freely; crate prefixes are `launcher-*`).

## 1. Technology decision

| Option | Startup / RAM | UI quality | Cross-platform | Verdict |
|---|---|---|---|---|
| Electron (CurseForge app) | slow, 300 MB+ idle | excellent | yes | Rejected: the bloat we want to beat |
| Qt/C++ (Prism) | fast, ~80 MB | dated look without heavy work | yes | Rejected: slow to build polished UI, C++ safety cost |
| Pure-Rust native UI (egui, iced, Slint) | fastest, ~30–60 MB | iced/Slint improving; rich text, web-like content (mod descriptions are HTML/Markdown) is weak | yes | Rejected for v1: discover pages are web content |
| **Rust core + Tauri 2 (system WebView)** | fast, ~60–120 MB, 5–10 MB installer | modern, animatable, renders mod descriptions natively | Win/macOS/Linux | **Chosen** |

Rationale: all heavy work (I/O, hashing, networking, parsing) lives in Rust; the
WebView only renders. WebView2 ships with Windows 11, so no runtime bundle. The
UI is a thin client of the core, so a native front end can replace it later
without touching the core (the core never depends on Tauri).

Frontend: **Svelte 5 + Vite + TypeScript** (compiles to small vanilla JS, no
virtual DOM, fine-grained reactivity = minimal re-render). Virtualised lists for
the library and search results.

Storage: **SQLite** (via `rusqlite`, bundled, WAL mode) as an *index/cache*
of instance metadata, provider metadata and download history. Source of truth
for each instance stays an `instance.json` in its folder, so users can copy
folders around and the index is rebuildable.

Async runtime: **tokio**. HTTP: **reqwest** with rustls (no OpenSSL on Windows/Linux).

## 2. Crate layout (Cargo workspace)

```
crates/
  launcher-download   download engine: pool, concurrency, retries, verification, CAS store   [implemented]
  launcher-mc         Mojang manifests, version JSON, rules, libraries, assets, install plan [implemented]
  launcher-cli        headless driver used for validation and benchmarks                 [implemented]
  launcher-java       Java runtime discovery + Mojang runtime download                   [implemented]
  launcher-auth       Microsoft -> Xbox -> XSTS -> Minecraft auth, keyring token storage [implemented]
  launcher-server     dedicated servers: settings, player lists, console, EULA         [implemented]
  launcher-instance   instance model, isolation, clone, SQLite index                     [implemented]
  launcher-loaders    Fabric / Quilt / Forge / NeoForge installers                       [implemented]
  launcher-providers  Modrinth + CurseForge clients, unified search model                [implemented]
  launcher-mods       installed content, install plans with dependencies, updates, suggestions from popular packs       [implemented; modpacks M6]
  launcher-launch     natives, classpath, arguments, legacy assets, process + log capture [implemented]
app/                  Tauri 2 shell + Svelte UI                                          [implemented]
```

Dependency direction is strictly downward: `app -> (mods, launch, auth, instance) -> (mc, providers, java) -> download`.
No crate depends on the UI.

## 3. Download engine (`launcher-download`)

* One shared `reqwest::Client` (connection pool, HTTP/2 where offered, keep-alive).
* Global concurrency limit (semaphore), configurable; default 32.
* Streams the body to `<file>.part` while hashing incrementally (SHA-1 or SHA-256),
  then `rename` into place atomically. A crash never leaves a half file at the final path.
* Resume: if a `.part` exists, re-hash it and send `Range`; a `206` appends, a `200` restarts.
* Retries with exponential backoff + jitter on network errors, 5xx and 429
  (honours `Retry-After`). 4xx other than 408/429 fail immediately.
* Mirrors: each job has an ordered URL list; the next URL is tried when one fails for good.
* Skips work when the target already exists with the right hash (cheap size check first).
* Deduplication: jobs with the same destination in one batch run once;
  concurrent batches wait on in-flight downloads of the same destination.
* Content-addressed store (`CasStore`): `store/sha1/ab/abcdef…`. Mods and other
  per-instance files are fetched once into the store and hard-linked into instances
  (copy fallback across volumes). Libraries and assets use one shared global
  directory in the vanilla layout, so they are naturally shared across instances.
* Progress: lock-free atomic counters (bytes, files, failures) plus an event
  stream the UI samples at ~10 Hz instead of receiving per-chunk messages.

## 4. Data layout on disk

```
<data>/                      default %APPDATA%/launcher, ~/.local/share/launcher, ~/Library/Application Support/launcher
  meta/                      cached manifests (version_manifest_v2.json, version JSONs, loader meta)
  libraries/                 shared Maven-layout libraries (vanilla layout)
  assets/indexes, objects/   shared assets (vanilla layout)
  versions/<id>/<id>.jar     client jars
  runtimes/<component>/      managed Java runtimes
  store/sha1/..              content-addressed store for mods/resourcepacks
  instances/<name>/instance.json, content.json, minecraft/
  launcher.db                SQLite index (rebuildable)
```

## 5. External APIs and their constraints

| Service | Endpoint | Requirements / limits |
|---|---|---|
| Mojang metadata | `piston-meta.mojang.com/mc/game/version_manifest_v2.json` | public; each version entry has SHA-1 of its JSON |
| Mojang libraries / jars | `libraries.minecraft.net`, `piston-data.mojang.com` | public, SHA-1 on every artifact |
| Mojang assets | `resources.download.minecraft.net/<hh>/<hash>` | public, content-addressed by SHA-1 |
| Mojang Java runtimes | `launchermeta.mojang.com/v1/products/java-runtime/2ec0cc96c44e5a76b9c8b7c39df7210883d12871/all.json` | public, per-file SHA-1 |
| Microsoft auth | `login.microsoftonline.com/consumers/oauth2/v2.0/devicecode` → `user.auth.xboxlive.com` → `xsts.auth.xboxlive.com` → `api.minecraftservices.com/authentication/login_with_xbox` | needs an **Azure app registration (client ID)**; new apps must be **approved by Mojang** for Minecraft API access before login works |
| Modrinth | `api.modrinth.com/v2` | no key; **unique User-Agent required** (`project/version (contact)`); 300 req/min per IP, `X-Ratelimit-*` headers |
| CurseForge | `api.curseforge.com/v1` (Minecraft gameId 432) | **API key required** (third-party apps must apply and be approved; an unapproved console key gets HTTP 403). The key also goes to `*.forgecdn.net` downloads, announced as required from July 2026, and to no other host; key may not be shipped in public source; files with `allowModDistribution=false` have no download URL and must be downloaded by the user from the CurseForge site |
| Fabric | `meta.fabricmc.net/v2` | public |
| Quilt | `meta.quiltmc.org/v3` | public |
| Forge | `maven.minecraftforge.net` | installer JAR with processors that must be run with Java |
| NeoForge | `maven.neoforged.net` | same installer model as Forge |

### Licensing / legal
* Never redistribute Minecraft files: always download from Mojang.
* Offline mode is only offered after at least one Microsoft account that owns the
  game has been added (same policy as Prism Launcher).
* Auth tokens are stored in the OS keyring (Windows Credential Manager, macOS Keychain,
  Secret Service), never in plain JSON.
* Respect CurseForge's distribution flag and attribution terms; respect Modrinth's UA rule.

## 6. Performance budget (targets, measured by `launcher-cli bench`)

| Metric | Target |
|---|---|
| Cold start to interactive UI | < 400 ms |
| Library with 500 instances rendered | < 50 ms (index from SQLite, virtualised list) |
| Idle RAM (whole app) | < 120 MB |
| Re-verify already-installed vanilla version | < 1 s |
| Fresh vanilla install (~4k assets) | network-bound; CPU < 1 core |

## 7. Decisions log

* **ADR-1** Rust core + Tauri 2 + Svelte (see §1).
* **ADR-2** Instance folder JSON is the source of truth; SQLite is an index.
* **ADR-3** Libraries/assets in a shared vanilla layout; mods via CAS + hard links.
* **ADR-4** UI receives sampled progress snapshots, never per-chunk events.
* **ADR-5** rustls everywhere to avoid platform TLS differences.
* **ADR-6** Every launch re-runs the install plan with size-only verification (~0.1 s), so a
  deleted or truncated file is repaired automatically; full hash verification is an explicit "repair".
* **ADR-7** Mojang's logging config is always passed (it carries the Log4Shell fix for old
  versions); its XML console output is decoded back into plain lines by `launcher-launch::logs`.
* **ADR-9** Device-code sign-in instead of an embedded browser or localhost redirect: no
  WebView auth surface, works on every platform, and the user signs in on Microsoft's own page.
  Secrets only in the OS keyring; `accounts.json` is safe to back up or share.
* **ADR-8** Natives are extracted flattened into `natives/<version>/`, skipping other CPU
  architectures, and existing same-size files are left in place so a second running copy does
  not fail on locked DLLs.

### ADR-10: Backgrounds are copied in and served over the asset protocol
An imported background (MP4/WebM/GIF/image, up to 512 MB) is copied to `<data>/backgrounds/`
under a fresh name, and older ones are deleted. The webview loads it through Tauri's asset
protocol. The scope starts empty, and only that one file is allowed when the UI asks for it.
Base64 data URLs would push hundreds of MB through IPC, and a wide scope would expose the disk.
`save_settings` accepts only a bare file name, so the UI cannot point it at another path.
Video is paused while the window is hidden or the background's visibility is 0, so it costs
nothing in the background.

### ADR-11: Loaders install as inheriting profiles, like the official launcher
Every loader ends up as `versions/<id>/<id>.json` with `inheritsFrom: <game>`.
`launcher-mc` installs the parent, then merges:
- Libraries: the child's come first, and a parent library with the same
  `group:artifact[:classifier]` is dropped, so the loader's version wins.
- Arguments: the parent's followed by the child's.
- Everything else: the child's value, otherwise the parent's.

The vanilla jar is hard-linked as `versions/<id>/<id>.jar`, because NeoForge and Forge
expect the game jar under the loader's name. A link costs no disk space.

Fabric and Quilt profiles come straight from their meta servers. Forge and NeoForge
installers are unpacked by us (never run as a whole), the way their own installer works:
- Extract `version.json` and the bundled `maven/` files.
- Download the processor libraries.
- Run the client-side processors with the game's own Java runtime.
- Skip a processor when its declared outputs already have the expected SHA-1.

The profile is written last, so its presence means the install finished. A marker in
`meta/loaders/` maps (loader, game, build) to the profile id, so later launches need no
network. Repair ignores the marker and runs everything again.

Quilt's version list includes builds that don't support the requested game version. The
recommended build is therefore checked against the profile endpoint, and the newest build
that has a profile is used instead when it fails.

### ADR-12: Content lives as plain files; `content.json` only remembers origins
The `mods/`, `resourcepacks/` and `shaderpacks/` folders are the truth: users drop files
in by hand, other tools edit them, and nothing breaks. `content.json` next to
`instance.json` remembers what a file cannot say about itself (provider, project and
version ids, title, icon, declared dependencies) plus a cache of SHA-1 and jar metadata
keyed by size and modification time, so listing hundreds of mods hashes only new ones.
If a file's hash changes, its remembered origin is dropped.

Disabling renames to `<file>.disabled`, the convention other launchers use, so instances
stay portable. Installing plans first (required dependencies, recursively; incompatible
projects; files only the website may serve), downloads everything through the shared
engine with SHA-1 checks, and only then removes replaced versions, so a failed update
leaves the old file in place.

Updates for files of unknown origin are found by asking Modrinth about their SHA-1 in one
batch request; matches are adopted into `content.json`. CurseForge needs a user key: none
is shipped (their terms forbid it in public source), it's checked before saving and kept
in the OS keyring, and files whose authors disallow third-party downloads are shown as a
manual step with a link to the website, never fetched another way. Remote descriptions
are reduced to plain text and never rendered as HTML.

### ADR-13: Appearance is CSS variables; launch options layer global → instance

Every colour, radius and surface in the interface comes from CSS variables set on
`<html>` by `lib/theme.ts`, so a theme change is one function call and needs no reload.
Accent tints use `color-mix()` instead of fixed RGBA values. Interface size uses the
webview's zoom rather than a root font size, because component sizes are in pixels.

Launch options are global settings with per-instance overrides. In an instance,
`null` means "use the global value" and an empty string switches a global command off
for that instance; environment variables merge, with the instance winning on a clash.
Pre-launch and post-exit commands run through the system shell (`cmd /S /C` on Windows,
`sh -c` elsewhere) in the game folder, with Prism-compatible `INST_*` variables, and their
output goes into the instance log. A failing pre-launch command cancels the launch. The
download speed limit is a token bucket shared by every transfer in the engine, so it
holds across parallel downloads and changes take effect mid-transfer.

### ADR-14: A pack lock decides what an update may touch

Installing a pack writes `pack.json` next to the instance: the pack's source and version,
and the SHA-1 of every file it downloaded and every config file it copied in. An update
compares three things for each path: the old lock, the new pack and the disk. A file the
pack installed is removed or replaced only if its hash on disk still matches the lock, so
anything the player edited stays; a file the pack never installed is never touched.
Config files the player edited keep their old lock entry, so they still count as the
player's at the next update. Disabled files (`.disabled`) keep that state when the pack
replaces them in place.

New files are downloaded into `.pack-update/` inside the instance; only when every
download has succeeded are old files swapped out. A failed install deletes the
half-made instance. Pack paths are checked before anything is written: absolute paths,
`..` and drive letters are refused, both in the index and in the zip's override folders.

Worlds, servers and screenshots stay in the game's own files. `servers.dat` is read and
written with a small NBT reader/writer that keeps every field it doesn't know, so the
game's own data survives an edit. World backups are plain zips in the instance's
`backups/` folder, and a restore backs up the current world first.

### ADR-15: Moving the data folder

`location.json` in the platform's default folder names the data folder once the user
picks another (`launcher_mc::location`; the CLI follows it too, `LAUNCHER_DATA_DIR` and
`--data` win over it). A move copies the launcher's own files, checks sizes, points Java
paths that were inside the old folder at the new one, writes `location.json` and restarts.
The instance index is not copied: it holds absolute paths and is rebuilt from the instance
folders. Any failure removes the half copy and changes nothing. The old copy stays until
the user deletes it in Settings.

If the chosen folder is missing at start (an unplugged drive), the user is asked before
falling back to the default: an empty library must not look like lost worlds.

### ADR-16: Imported packs and files nobody lists

All pack formats are read into one `PackInfo`, so installing, updating and showing them is
the same code. Prism's `.index/*.pw.toml` files are not copied; they become our own records
of where each file came from. Launch commands in an export are never carried over: a
downloaded pack must not be able to run programs on the player's computer.

What a pack should have but doesn't (CurseForge files without an API key, or whose authors
only allow the website) is kept in `pack.json` and shown until it's there. Updating is
refused while files can't be looked up, because the pack would seem to have dropped them.

After an import, files are looked up by hash on Modrinth and, with a key, CurseForge. For
the rest the jar itself is the source: name, authors, description, website and picture.
`content.json` is read and written under a lock per instance, since listing (which hashes)
and recording happen at the same time.

### ADR-17: A server is stored as an instance

Servers live in `<data>/servers` with the same `instance.json`, `minecraft/` folder and
index code as instances, in an index of their own. Everything that manages mods works on
them unchanged, and they never show up in the library. `server.json` holds what is ours
(the instance to join with, the process id); everything else stays in the server's own
files, changed in place so unknown settings and comments survive.

Vanilla jars and Fabric/Quilt libraries are shared between servers. Forge and NeoForge
servers are installed by their own installer into the server's folder, because their start
arguments use paths relative to it.

The console is the only control channel: no RCON port or password. Its lines tell us when
the server is ready, who is playing and when a save is finished. While a server runs, player
lists change through commands, because it keeps them in memory and would overwrite the files.
A live backup turns saving off, flushes, waits for "Saved the game", copies, and turns saving
back on.

A server must not run unattended without its console, so closing the window is held back until
the servers have stopped. If Cinder itself dies, the next start recognises the leftover
process by its id and says so; it doesn't end it, since that would lose unsaved progress.

`eula.txt` is only written after the player ticks the box for that server. New servers get an
explicit `white-list` value, because Minecraft 26.x turns the whitelist on when it isn't set.

### ADR-18: Maven Central stands in for loader sites

Loader sites also host common libraries, and one site not answering for one file would stop an
install. When a library's checksum is known, Maven Central is a second address for it: any
source will do, since the file is checked. If the first address hasn't started to answer after
5 seconds the second is tried; later rounds give both the full time, so slow sites still work.

Loader installs run one at a time. Installer tools write to shared folders, and creating an
instance and pressing Play right away asks for the same install twice.

### ADR-19: Bedrock Edition and Bedrock players

Bedrock is a Microsoft Store app: the Store installs, updates and licenses it. Cinder asks Windows
whether it's installed and starts it, and does nothing about versions or ownership.

"Let Bedrock players join" on a server installs Geyser and Floodgate from Modrinth. Their server
mods exist for Fabric and NeoForge, and for the newest Minecraft only, so a vanilla server becomes
a Fabric one and other servers get told why not. Both are updated before every start, because
Bedrock updates itself everywhere and an old Geyser turns new versions away. Chat signing is
turned off, since Bedrock players can't chat with it; turning the switch off brings it back.

Geyser can keep Java running after the server has stopped. The game locks the world until it's
written, so when that lock has been gone for 10 seconds Cinder ends the process.

### ADR-20: Cinder updates itself from its GitHub releases

No update server: the newest release carries `latest.json`, which names the version, its notes and
its installer. An installed Cinder reads it at start and every 6 hours (Settings → About turns that
off), shows a notice, and installs only when asked. The request says nothing about the player.

GitHub only delivers; it isn't trusted. Installers are signed with a key that is not in the
repository, and the public half is in `tauri.conf.json`. The signature also covers the version
number, so an old installer can't be passed off as a new one. Losing the key means installed copies
can't be updated any more, so it needs a backup. Forks need their own key and endpoint.

An update waits while a game, a server or a download runs. Copies built from source don't update
themselves: the installer would put a second Cinder next to them.

`scripts/release.mjs` builds the signed installer and `latest.json`, and prints the publish command.
Both files go up with the release in one step, so nobody can find a release without its installer.
