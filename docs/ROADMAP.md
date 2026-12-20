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

## M2 — Accounts  ✅ (code) / ⏳ (live sign-in waits on Mojang approval)
- [ ] Azure app registration + Mojang approval — **owner action**, see `docs/AUTH_SETUP.md`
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
- [x] Discover: category filters for each provider and content type; sort by followers (Modrinth) or rating (CurseForge)
- [x] Java: global Java (falls back to the managed runtime when too old), default minimum memory, global JVM arguments with a G1 preset
- [x] Launching: pre-launch / wrapper / post-exit commands with `INST_*` variables, environment variables, fullscreen, default window size, minimise or hide the launcher while playing, jump to logs on start
- [x] Per-instance overrides for every launch option
- [x] Download speed limit shared by all transfers, applied immediately

Verified in the app on scratch data (theme changes apply live and persist, category
filtering against live Modrinth, glyph icons). A test runs a real process through a
wrapper with an environment variable; a speed-limit test checks the limiter. Pre-launch
and post-exit commands were not run in a full game launch.

## M6 — Modpacks
- [ ] `.mrpack` import/export, CurseForge zip import/export
- [ ] Modpack update with diff preview, config preservation
- [ ] Import from Prism/MultiMC/CurseForge/vanilla launcher folders

## M7 — Advanced
- [ ] Backups, crash-log analysis, log viewer, Java diagnostics, themes, plugin API, launch hooks
