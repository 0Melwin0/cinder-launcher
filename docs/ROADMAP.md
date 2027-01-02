# Roadmap

Each milestone ends with tests passing and a benchmark recorded. Nothing is
marked done unless it works end to end.

## M0 — Foundation  ✅
- [x] Architecture and API research (`docs/ARCHITECTURE.md`)
- [x] Cargo workspace
- [x] Download engine: pooling, concurrency limit, streaming + hashing, atomic writes,
      resume, retries/backoff, 429 handling, mirrors, dedup, skip-if-valid, CAS store, progress
- [x] Mojang version manifest, version JSON, rule evaluation, library/native resolution, asset index
- [x] Vanilla install plan → download engine (`launcher-cli install <version>`)

## M1 — Launch vanilla  ✅
- [x] Java discovery (JAVA_HOME, PATH, vendor folders, official launcher runtimes) + parallel probing
- [x] Mojang managed runtimes (download, verify, repair; exec bits/symlinks on Unix)
- [x] Natives extraction (LWJGL 2 + 3, arch-filtered), classpath, argument templating (modern + legacy)
- [x] Legacy assets (virtual and map-to-resources layouts)
- [x] Offline session (vanilla-compatible UUID), token redaction, process supervision, log4j XML log decoding
- [x] Repair = re-run install plan before every launch (size check, ~0.1 s)
- Verified by real launches on Windows x64: 26.4.1 (Java 25), 1.8.9, 1.6.4, 1.5.2 (Java 8)
- Not yet verified on macOS / Linux (code paths exist; needs a machine)
- Registry-based Java discovery on Windows not done (folder scan covers default installer locations)

## M2 — Accounts  ✅
- [x] Azure app registration + Mojang approval (22 December 2026); the app ID is built in
- [x] First real sign-in confirmed (23 December 2026)
- [x] Device-code flow, Xbox/XSTS/Minecraft token chain, refresh with token rotation, profile/ownership
- [x] Readable errors for XSTS codes, declined/expired codes, revoked refresh tokens, unapproved app
- [x] OS keyring storage (chunked for the Windows 2.5 KB limit), multiple accounts, default account
- [x] Launch with a signed-in account; `offline_allowed()` gate for the UI
- Verified: whole chain against mock servers; keyring round-trip on Windows Credential Manager;
  request format against the real Microsoft endpoint (rejects an unregistered client ID as expected).
  Not yet verified end to end with a real account (needs the approved client ID).
- Not done: Xbox `xuid` (optional telemetry field, needs a second XSTS call)

## M3 — Instances + UI shell ✅
- [x] `launcher-instance` (create/clone/rename/delete, per-instance Java/JVM/RAM/resolution)
- [x] SQLite index, 500-instance benchmark (cold open + list 41 ms, search 0.16 ms)
- [x] Tauri 2 + Svelte app: Home, Library (grid/list, search, favourites, categories), instance page
  (overview, settings, live logs), Downloads, Accounts, Settings; Discover says honestly that it arrives in M5
- [x] Importable background (MP4/WebM video, GIF or image) with visibility and blur sliders
- Verified: release build starts and shows its window in 0.53–0.87 s, about 42 MB of memory. Launching
  modded instances is refused with a clear message until M4.

## M4 — Mod loaders ✅
- [x] Fabric, Quilt (meta APIs, profile merge)
- [x] Forge, NeoForge (installer processors; Forge's old `versionInfo` installers too)
- [x] Version lists with recommendations; loader choice in the new-instance dialog; repair re-runs the installer
- Verified with real launches (offline, stopped after 40–60 s), all reaching the main menu:
  Fabric 0.20.1, Quilt 0.31.0-beta.9, NeoForge 26.4.1.3-beta and Forge 68.0.1 on 26.4.1;
  Forge 14.23.5.2859 on 1.12.2; Forge 11.15.1.2318 on 1.8.9 (old installer format).
  First install: Fabric/Quilt 0.3 s, NeoForge 3.3 s, Forge 14 s (its installer downloads
  and remaps game files). Later launches skip the loader step: 0.1 s.
- Not covered: NeoForge for 1.20.1 (published under a different artifact, `net.neoforged:forge`)
  and Forge before 1.8 (older installers and library hosts).

## M5 — Content ✅
- [x] Modrinth client (search, project, versions, lookup by hash, batch update check)
- [ ] Turn CurseForge on: it's shown as "Coming soon" until they approve an API key (`CURSEFORGE_READY` in `app/src/lib/api.ts`)
- [x] CurseForge client (the user's own API key, kept in the system keyring; files without a download URL become a manual-download step, never worked around)
- [x] Discover page (mods, resource packs, shaders; filtered to the target instance), project details, version picker
- [x] Install with required dependencies (recursive), already-installed detection, replaces older versions
- [x] Instance Content tab: enable/disable, remove, add files, update check and update all
- [x] Hand-added files identified on Modrinth by SHA-1 and adopted for updates
- [x] Warnings: mods for another loader, the same mod twice, declared incompatibilities

Verified: live Modrinth installs (Iris pulling in Sodium, Fabric API, a shader pack),
update of an outdated Fabric API found by hash, all from the CLI and the app. CurseForge
is tested against a mock server only, because no key is built in.

## M5.5 — Customisation ✅
- [x] Tabbed settings that save as you change them
- [x] Themes: accent colour (presets or any colour), background tone, roundness, interface size, density, reduced motion
- [x] Instance icons: 22 glyphs on 12 colours, initials, or an image
- [x] Discover: filter mods and modpacks by Minecraft version and mod loader (starts from the chosen instance; a filtered modpack installs its newest matching version)
- [x] Discover: category filters for each provider and content type; sort by followers (Modrinth) or rating (CurseForge)
- [x] Java: global Java (falls back to the managed runtime when too old), default minimum memory, global JVM arguments with a G1 preset
- [x] Launching: pre-launch / wrapper / post-exit commands with `INST_*` variables, environment variables, fullscreen, default window size, minimise or hide the launcher while playing, jump to logs on start
- [x] Per-instance overrides for every launch option
- [x] Download speed limit shared by all transfers, applied immediately

Verified in the app on scratch data (theme changes apply live and persist, category
filtering against live Modrinth, glyph icons). A test runs a real process through a
wrapper with an environment variable; a speed-limit test checks the limiter. Pre-launch
and post-exit commands were not run in a full game launch.

## M6 — Modpacks ✅ (except importing other launchers' folders)
- [x] Install `.mrpack` and CurseForge zips as a new instance, from a file or from Discover's Modpacks tab
- [x] Update a pack with a preview of what changes; config files and mods the player edited are kept, mods they added are never touched, disabled files stay disabled
- [x] Updates download into a staging folder first, so a failed download leaves the instance as it was
- [x] Import Prism Launcher / MultiMC exports: versions, game folder, memory, Java arguments, notes, icon, and where each mod came from (launch commands are left out on purpose)
- [x] A pack's recommended memory is shown, editable and applied at import, and shown again in the instance's settings
- [x] CurseForge packs import without an API key: the mods that need one are listed and can be fetched later with one click
- [x] Mods on neither site show the name, picture, authors, description and website from their own file, marked "Local file"
- [x] Export an instance as `.mrpack` or CurseForge zip: known files are linked, others bundled; the player picks which folders to include
- [x] Safety: paths outside the instance are refused, downloads from hosts other than Modrinth/GitHub/GitLab are flagged, CurseForge files that can't be downloaded by apps are listed with their pages
- [ ] Import straight from installed Prism/MultiMC/CurseForge/vanilla launcher folders

## M6.5 — Instance contents ✅
- [x] Worlds: list with name, mode, version, size and icon; zip backups; restore (the current world is backed up first); delete to the trash; open folders
- [x] Data folder can be moved to another place from Settings → About, with the old copy kept until deleted
- [x] Download, update and remove any Java version (Eclipse Temurin) from Settings → Java; pick one per instance from a list
- [x] Updates itself from GitHub releases: signed, asks first, waits for games, servers and downloads
- [x] First-run tour of the sidebar: shown once, can be skipped, replay from Settings → About
- [x] Screenshots: gallery with a viewer; open, show in folder, delete to the trash
- [x] Servers: edit the multiplayer list (unknown fields in `servers.dat` are kept), live status ping
- [x] Skins and capes for signed-in accounts: upload (64×64 PNG, classic or slim arms), switch arms, reset, choose or hide a cape
- [x] Skins tab: try skins and capes on in 3D (plain WebGL, no 3D library), and a library in `<data>/skins` that keeps every skin an account is seen wearing. Used on a real account.

Verified live: Fabulously Optimized 15.0.0-beta.6 installed from Modrinth (50 files in
1.9 s), then updated to 15.0.0 after editing a config, disabling a mod and adding one:
the edit, the disabled state and the added mod survived, and a second update found
nothing to do. The instance was exported as `.mrpack` and reinstalled identically
(minus the disabled mod, left out on purpose). A real server answered the status ping.
One 106-mod NeoForge pack was imported from all three formats in the app. Its CurseForge
version came in without the 97 mods that need a key.

Not verified live: looking up a CurseForge pack's mods (needs a working CurseForge key;
covered by tests against a mock server). Known limits: when a pack update renames a mod the
player had disabled, the new file arrives enabled. Servers reached only through a DNS SRV
record show as offline in the status ping.

## M6.7 — Local servers ✅
- [x] Create a vanilla, Fabric, Quilt, Forge or NeoForge server, or one from an instance with its mods, settings and a copy of a world
- [x] Client-only mods are sorted out by their own files and by Modrinth; the player sees why and can change it
- [x] A server takes the instance's or pack's icon and shows it in the game's server list; can be changed
- [x] Start, stop (saves the world), force stop, live console with commands
- [x] Mods, updates and Discover work on servers as on instances; Discover leaves client-only mods out (Modrinth)
- [x] Settings, whitelist, operators, bans and kicks without editing files
- [x] World backups while the server runs, restore, new world with a seed
- [x] Join button: starts a matching instance and connects; makes one if needed
- [x] Closing the app with servers running asks first, then saves and stops them
- [ ] Paper and plugins, scheduled restarts, built-in tunnelling

Verified live in the app: Fabric 1.21.1 made from an instance, vanilla 1.12.2 and 26.4.1,
Quilt 1.20.1, NeoForge 1.21.1, Forge 1.12.2 and 1.20.1. Each was started, pinged, backed up
while running and stopped. The real game joined 1.21.1 and 26.4.1 through the Join button.

A signed-in account joined its own server. A 75-mod Forge 1.20.1 pack was turned into a
server, which started and stopped cleanly.

Not verified live: visitors from outside the home. Known limits: a server that outlives a crash of Cinder has to be ended by
hand; CurseForge doesn't say which mods are client-only.

## M7 — Advanced
- [ ] Backups, crash-log analysis, log viewer, Java diagnostics, themes, plugin API, launch hooks
- [x] "Goes well with your mods": mods that share popular Modrinth packs with the ones in an instance (`launcher-mods/src/together.rs`)
