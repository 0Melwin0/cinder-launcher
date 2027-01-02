// Typed wrappers around the Rust commands (app/src-tauri/src/commands.rs).
import { invoke } from "@tauri-apps/api/core";

export type Loader = { type: "vanilla" | LoaderKind; version?: string };
export type LoaderKind = "fabric" | "quilt" | "forge" | "neoforge";
export interface LoaderVersion {
  version: string;
  stable: boolean;
  recommended: boolean;
}

export interface InstanceSummary {
  id: string;
  name: string;
  game_version: string;
  loader: string;
  category: string | null;
  favorite: boolean;
  icon: string | null;
  created_at: number;
  last_played: number | null;
  play_time_secs: number;
  mod_count: number;
}

export interface InstanceConfig {
  id: string;
  name: string;
  game_version: string;
  loader: Loader;
  icon: string | null;
  category: string | null;
  favorite: boolean;
  java: { path: string | null; min_memory_mb: number | null; max_memory_mb: number | null; jvm_args: string[] };
  resolution: [number, number] | null;
  launch: LaunchOverrides;
  created_at: number;
  last_played: number | null;
  play_time_secs: number;
  notes: string;
}

export interface InstanceDetails {
  config: InstanceConfig;
  dir: string;
  game_dir: string;
  mod_count: number;
  running: boolean;
  busy: boolean;
}

export type SortBy = "name" | "last_played" | "created" | "version";
export interface ListQuery {
  search?: string;
  favorites_only?: boolean;
  category?: string | null;
  sort?: SortBy;
}

export interface InstancePatch {
  name?: string;
  favorite?: boolean;
  /** "" clears */
  category?: string;
  /** "" clears */
  icon?: string;
  notes?: string;
  /** "" clears */
  java_path?: string;
  /** 0 clears */
  min_memory_mb?: number;
  /** 0 clears */
  max_memory_mb?: number;
  jvm_args?: string;
  /** [0,0] clears */
  resolution?: [number, number];
  launch?: LaunchOverrides;
}

export interface VersionView {
  id: string;
  kind: "release" | "snapshot" | "beta" | "alpha" | "other";
  release_time: string;
}

export interface TaskView {
  id: number;
  title: string;
  instance_id: string | null;
  state: "running" | "done" | "failed";
  error: string | null;
  total_files: number;
  finished_files: number;
  downloaded_files: number;
  failed_files: number;
  bytes: number;
  expected_bytes: number;
  speed_bps: number;
  elapsed_ms: number;
}

export interface Account {
  id: string;
  name: string;
  client_id: string;
  mc_token_expires_at: number;
  owns_game_entitlement: boolean;
  added_at: number;
}

export interface AccountsView {
  accounts: Account[];
  default_id: string | null;
  offline_allowed: boolean;
}

export interface DeviceCode {
  user_code: string;
  verification_uri: string;
  message: string;
  expires_in: number;
}

export interface Settings {
  max_concurrent_downloads: number;
  default_max_memory_mb: number;
  offline_name: string;
  tour_seen: boolean;
  check_updates: boolean;
  show_snapshots: boolean;
  library_view: "grid" | "list";
  background: string;
  background_opacity: number;
  background_blur: number;
  accent: string;
  tone: "warm" | "neutral" | "cool" | "black";
  density: "comfortable" | "compact";
  radius: number;
  font_scale: number;
  reduce_motion: boolean;
  java_path: string;
  default_min_memory_mb: number;
  jvm_args: string;
  pre_launch: string;
  post_exit: string;
  wrapper: string;
  env: string;
  fullscreen: boolean;
  game_width: number;
  game_height: number;
  on_launch: "keep" | "minimize" | "hide";
  open_logs_on_launch: boolean;
  speed_limit_kbps: number;
}

/** Per-instance launch settings; null = use the global setting. */
export interface LaunchOverrides {
  pre_launch: string | null;
  post_exit: string | null;
  wrapper: string | null;
  env: string | null;
  fullscreen: boolean | null;
}

export interface JavaView {
  path: string;
  version: string;
  major: number;
  arch: string;
  vendor: string;
  managed: boolean;
}

export interface JavaRelease {
  major: number;
  lts: boolean;
}

export interface AppInfo {
  version: string;
  data_dir: string;
  ready_ms: number | null;
  dev_offline: boolean;
}

/** A newer Cinder on GitHub. */
export interface UpdateInfo {
  version: string;
  notes: string;
}

export interface DataFolderStatus {
  path: string;
  /** null = fixed by an environment variable. */
  default_path: string | null;
  is_default: boolean;
  previous: string | null;
}

export interface DataFolderCheck {
  path: string;
  /** "existing" = already holds launcher data, used as it is. */
  kind: "new" | "existing";
  files: number;
  bytes: number;
  free: number | null;
}

export interface DataMove {
  bytes: number;
  total: number;
  files: number;
  total_files: number;
}

export type GameState =
  | { id: string; state: "preparing" }
  | { id: string; state: "running"; pid: number | null }
  | { id: string; state: "exited"; code: number | null; crashed: boolean; log_path: string | null }
  | { id: string; state: "failed"; error: string };

export interface LogLine {
  level: "debug" | "info" | "warn" | "error" | "plain";
  text: string;
}

// ---- local servers ----
export interface ServerRow extends InstanceSummary {
  port: number;
}
export type ServerPhase = "preparing" | "starting" | "running" | "stopping";
export interface ServerState {
  id: string;
  /** null: not running. */
  phase: ServerPhase | null;
  started_at: number | null;
  players: string[];
  port: number | null;
  error: string | null;
}
export interface ServerDetails {
  config: InstanceConfig;
  dir: string;
  eula: boolean;
  port: number;
  properties: Record<string, string>;
  world_folder: string;
  world: World | null;
  lan: string | null;
  /** The instance the Join button starts. */
  client: string | null;
  system_memory_mb: number;
  mod_count: number;
  /** The port for Bedrock players; null: they can't join. */
  bedrock_port: number | null;
}
export interface GeyserSupport {
  available: boolean;
  reason: string | null;
  /** Geyser has moved on to a newer Minecraft. */
  outdated: boolean;
}
export type BedrockEdition = "release" | "preview";
export interface BedrockInstall {
  edition: BedrockEdition;
  version: string;
}
export interface ModSide {
  filename: string;
  title: string;
  version: string;
  side: "server" | "client" | "unknown";
  reason: string;
}
export interface NewServer {
  name: string;
  game_version: string;
  loader: { type: "vanilla" } | { type: LoaderKind; version: string };
  memory_mb: number;
  port: number;
  eula: boolean;
  op_me: boolean;
  properties: Record<string, string>;
  from: { instance_id: string; mods: string[]; configs: boolean; world: string | null } | null;
}
export interface ServerPatch {
  name?: string;
  memory_mb?: number;
  jvm_args?: string;
  java_path?: string;
  client?: string;
  properties?: Record<string, string>;
}
export interface PlayersView {
  online: string[];
  whitelist: string[];
  ops: string[];
  banned: string[];
}
export type PlayerAction = "allow" | "disallow" | "op" | "deop" | "ban" | "pardon" | "kick";

export type LaunchAs = "default" | { account: string } | { offline: string };

// ---- content (Modrinth / CurseForge) ----------------------------------------
export type Provider = "modrinth" | "curseforge";
export type ContentKind = "mod" | "resourcepack" | "shaderpack" | "modpack";
export type ContentSort = "relevance" | "downloads" | "follows" | "updated" | "newest";
export interface SearchQuery {
  text: string;
  kind: ContentKind;
  game_version?: string | null;
  loader?: string | null;
  sort: ContentSort;
  categories?: string[];
  /** Leave out mods that only work on players' computers. */
  server?: boolean;
  offset: number;
  limit: number;
}
export interface SearchHit {
  provider: Provider;
  id: string;
  slug: string;
  title: string;
  description: string;
  author: string;
  icon_url: string | null;
  downloads: number;
  follows: number | null;
  updated: string;
  categories: string[];
  kind: ContentKind;
}
export interface ContentCategory {
  id: string;
  name: string;
  group: string;
}
export interface SearchPage {
  hits: SearchHit[];
  offset: number;
  total: number;
}
export interface Project {
  provider: Provider;
  id: string;
  slug: string;
  title: string;
  description: string;
  body: string;
  author: string;
  icon_url: string | null;
  downloads: number;
  categories: string[];
  kind: ContentKind;
  page_url: string;
  source_url: string | null;
  issues_url: string | null;
  license: string | null;
  game_versions: string[];
  loaders: string[];
}
export interface VersionFile {
  url: string | null;
  filename: string;
  size: number;
  sha1: string | null;
  primary: boolean;
}
export interface ProjectVersion {
  provider: Provider;
  project_id: string;
  id: string;
  name: string;
  version_number: string;
  channel: "release" | "beta" | "alpha";
  game_versions: string[];
  loaders: string[];
  published: string;
  files: VersionFile[];
  page_url: string;
}
export interface ContentSource {
  provider: Provider;
  project_id: string;
  version_id: string;
  version_number: string;
  title: string;
  icon_url: string | null;
}
export interface InstalledItem {
  kind: ContentKind;
  filename: string;
  enabled: boolean;
  size: number;
  sha1: string;
  title: string;
  version: string;
  mod_id: string | null;
  icon_url: string | null;
  source: ContentSource | null;
  client_only: boolean;
  /** What the file says about itself. */
  description: string;
  authors: string;
  homepage: string | null;
  warnings: string[];
}
export interface PlannedFile {
  kind: ContentKind;
  provider: Provider;
  project_id: string;
  title: string;
  icon_url: string | null;
  version: ProjectVersion;
  file: VersionFile;
  replaces: string | null;
  required_by: string | null;
}
export type Conflict =
  | { type: "missing"; title: string; required_by: string | null }
  | { type: "incompatible"; title: string; with: string }
  | { type: "manual_download"; title: string; filename: string; page_url: string; sha1: string | null };
export interface InstallPlan {
  files: PlannedFile[];
  already_installed: string[];
  conflicts: Conflict[];
}
export interface Suggestion {
  id: string;
  title: string;
  description: string;
  icon_url: string | null;
  downloads: number;
  page_url: string;
  /** Packs that have it. */
  packs: number;
  /** The installed mod it goes with best, and how many packs have both. */
  with: string;
  both: number;
}
export interface Suggestions {
  /** Popular packs compared; 0 when there are too few. */
  packs: number;
  /** Installed mods the packs know. */
  known: number;
  mods: Suggestion[];
}
export interface ContentUpdate {
  kind: ContentKind;
  filename: string;
  title: string;
  provider: Provider;
  project_id: string;
  current: string;
  latest: ProjectVersion;
}

// ---- modpacks -------------------------------------------------------------

export type PackFormat = "modrinth" | "curseforge" | "prism";
export interface PackLoader {
  kind: string;
  version: string;
}
export interface PackSource {
  provider: Provider;
  project_id: string;
  version_id: string;
  title: string;
  icon_url: string | null;
}
export interface ManualFile {
  title: string;
  filename: string;
  path: string;
  page_url: string;
}
/** A CurseForge file that needs an API key or a download by hand. */
export interface MissingFile {
  project_id: string;
  file_id: string;
  title: string;
  path: string | null;
  page_url: string;
}
export interface PackInfo {
  format: PackFormat;
  name: string;
  version: string;
  summary: string;
  author: string;
  game_version: string;
  loader: PackLoader | null;
  files: { path: string; size: number; sha1: string | null }[];
  manual: ManualFile[];
  unresolved: MissingFile[];
  skipped: string[];
  foreign_hosts: string[];
  override_count: number;
  memory_mb: number | null;
  jvm_args: string;
}
export interface PackPreview {
  path: string;
  info: PackInfo;
  source: PackSource | null;
  system_memory_mb: number;
}
export interface PackStatus {
  name: string;
  version: string;
  format: PackFormat;
  source: PackSource | null;
  files: number;
  configs: number;
  memory_mb: number | null;
  system_memory_mb: number;
  missing: MissingFile[];
}
export interface UpdatePlan {
  from_version: string;
  to_version: string;
  game_version: [string, string] | null;
  loader: [PackLoader | null, PackLoader | null] | null;
  added: string[];
  updated: string[];
  removed: string[];
  kept_changed: string[];
  configs_written: string[];
  configs_kept: string[];
  manual: ManualFile[];
  foreign_hosts: string[];
}
export interface UpdatePreview {
  path: string;
  source: PackSource | null;
  plan: UpdatePlan;
}
export interface ExportRequest {
  format: PackFormat;
  name: string;
  version: string;
  summary: string;
  author: string;
  include: string[];
}
export interface ExportReport {
  path: string;
  linked: number;
  bundled: string[];
  left_out: string[];
  size: number;
}

// ---- instance contents ----------------------------------------------------

export interface World {
  folder: string;
  name: string;
  last_played: number | null;
  game_mode: string | null;
  hardcore: boolean;
  cheats: boolean;
  version: string | null;
  size: number;
  icon: string | null;
  damaged: boolean;
}
export interface Backup {
  world: string;
  file: string;
  path: string;
  created: number;
  size: number;
}
export interface Screenshot {
  file: string;
  path: string;
  size: number;
  taken: number;
}
export interface Server {
  name: string;
  ip: string;
  icon: string | null;
  accept_textures: boolean | null;
}
export interface ServerStatus {
  online: number;
  max: number;
  version: string;
  motd: string;
  latency_ms: number;
  icon: string | null;
}
export type SkinVariant = "classic" | "slim";
export interface SavedSkin {
  id: string;
  name: string;
  variant: SkinVariant;
  added_at: number;
  last_worn: number | null;
  /** Where Mojang serves it from, once worn. */
  texture: string | null;
  /** Data URL. */
  image: string;
}
export interface Wardrobe {
  id: string;
  name: string;
  skins: { id: string; state: string; url: string; variant: SkinVariant; alias: string | null }[];
  capes: { id: string; state: string; url: string; alias: string | null }[];
}

/** CurseForge hasn't approved Cinder for its API yet. Until it does, everything that needs it is
 *  shown grayed out as "Coming soon". Set to true to bring it all back. */
export const CURSEFORGE_READY: boolean = false;

/** CurseForge's own application form for third-party apps (linked from docs.curseforge.com). */
export const CURSEFORGE_APPLY_URL = "https://forms.monday.com/forms/dce5ccb7afda9a1c21dab1a1aa1d84eb?r=use1";

export const api = {
  appReady: () => invoke<AppInfo>("app_ready"),
  appInfo: () => invoke<AppInfo>("app_info"),
  /** False for a copy built from source: only an installed Cinder updates itself. */
  updateSupported: () => invoke<boolean>("update_supported"),
  updateCheck: () => invoke<UpdateInfo | null>("update_check"),
  /** Closes Cinder and opens the new version; only returns (an error) when something is in the way. */
  updateInstall: () => invoke<void>("update_install"),
  listInstances: (query: ListQuery) => invoke<InstanceSummary[]>("list_instances", { query }),
  categories: () => invoke<string[]>("categories"),
  syncInstances: () => invoke<void>("sync_instances"),
  getInstance: (id: string) => invoke<InstanceDetails>("get_instance", { id }),
  createInstance: (name: string, version: string, loader: Loader) => invoke<string>("create_instance", { name, version, loader }),
  loaderVersions: (loader: LoaderKind, game: string) => invoke<LoaderVersion[]>("loader_versions", { loader, game }),
  updateInstance: (id: string, patch: InstancePatch) => invoke<InstanceConfig>("update_instance", { id, patch }),
  cloneInstance: (id: string, name: string) => invoke<string>("clone_instance", { id, name }),
  deleteInstance: (id: string) => invoke<void>("delete_instance", { id }),
  openInstanceFolder: (id: string) => invoke<void>("open_instance_folder", { id }),
  setInstanceIcon: (id: string, path: string) => invoke<void>("set_instance_icon", { id, path }),
  instanceIcon: (id: string) => invoke<string | null>("instance_icon", { id }),
  listVersions: (snapshots: boolean) => invoke<VersionView[]>("list_versions", { snapshots }),
  /** `join`: a server's host and port to connect to right away. */
  launch: (id: string, launchAs?: LaunchAs, join?: [string, number]) => invoke<void>("launch_instance", { id, launchAs, join }),
  bedrock: {
    installed: () => invoke<BedrockInstall[]>("bedrock_installed"),
    launch: (edition: BedrockEdition) => invoke<void>("bedrock_launch", { edition }),
    /** Connect to a server on this computer. */
    join: (port: number) => invoke<void>("bedrock_join", { port }),
  },
  host: {
    geyserSupport: (gameVersion: string, loader: string) => invoke<GeyserSupport>("geyser_support", { gameVersion, loader }),
    setBedrock: (id: string, on: boolean, port?: number) => invoke<void>("server_bedrock_set", { id, on, port }),
    all: () => invoke<ServerRow[]>("servers_all"),
    states: () => invoke<ServerState[]>("servers_states"),
    details: (id: string) => invoke<ServerDetails>("server_details", { id }),
    suggest: () => invoke<{ port: number; system_memory_mb: number }>("server_suggest"),
    modSides: (instanceId: string) => invoke<ModSide[]>("server_mod_sides", { instanceId }),
    create: (server: NewServer) => invoke<string>("server_create", { new: server }),
    update: (id: string, patch: ServerPatch) => invoke<void>("server_update", { id, patch }),
    acceptEula: (id: string) => invoke<void>("server_accept_eula", { id }),
    delete: (id: string) => invoke<void>("server_delete", { id }),
    open: (id: string, what: "properties" | "world" | "backups" | null = null) => invoke<void>("server_open", { id, what }),
    makeClient: (id: string) => invoke<string>("server_make_client", { id }),
    repair: (id: string) => invoke<void>("server_repair", { id }),
    /** null removes it. */
    setIcon: (id: string, path: string | null) => invoke<void>("server_set_icon", { id, path }),
    start: (id: string) => invoke<void>("server_start", { id }),
    command: (id: string, command: string) => invoke<void>("server_command", { id, command }),
    stop: (id: string) => invoke<void>("server_stop", { id }),
    kill: (id: string) => invoke<void>("server_kill", { id }),
    stopAllAndQuit: () => invoke<void>("servers_stop_and_quit"),
    players: (id: string) => invoke<PlayersView>("server_players", { id }),
    player: (id: string, action: PlayerAction, name: string) => invoke<void>("server_player", { id, action, name }),
    backups: (id: string) => invoke<Backup[]>("server_backups", { id }),
    backup: (id: string) => invoke<Backup>("server_backup", { id }),
    restore: (id: string, file: string) => invoke<Backup | null>("server_restore", { id, file }),
    deleteBackup: (id: string, file: string) => invoke<void>("server_backup_delete", { id, file }),
    newWorld: (id: string, seed: string) => invoke<Backup>("server_new_world", { id, seed }),
  },
  stop: (id: string) => invoke<boolean>("stop_instance", { id }),
  runningInstances: () => invoke<string[]>("running_instances"),
  gameLog: (id: string) => invoke<LogLine[]>("game_log", { id }),
  repair: (id: string) => invoke<void>("repair_instance", { id }),
  tasks: () => invoke<TaskView[]>("tasks_snapshot"),
  clearFinishedTasks: () => invoke<void>("clear_finished_tasks"),
  accounts: () => invoke<AccountsView>("accounts_list"),
  loginStart: () => invoke<DeviceCode>("account_login_start"),
  openUrl: (url: string) => invoke<void>("open_url", { url }),
  removeAccount: (id: string) => invoke<void>("account_remove", { id }),
  setDefaultAccount: (id: string) => invoke<void>("account_set_default", { id }),
  getSettings: () => invoke<Settings>("get_settings"),
  saveSettings: (settings: Settings) => invoke<Settings>("save_settings", { settings }),
  setBackground: (path: string) => invoke<Settings>("set_background", { path }),
  clearBackground: () => invoke<Settings>("clear_background"),
  backgroundSrc: () => invoke<string | null>("background_src"),
  javaList: () => invoke<JavaView[]>("java_list"),
  javaReleases: () => invoke<JavaRelease[]>("java_releases"),
  /** Resolves once installed; progress shows as a task. */
  javaInstall: (major: number) => invoke<string>("java_install", { major }),
  javaRemove: (path: string) => invoke<void>("java_remove", { path }),
  curseforgeStatus: () => invoke<{ has_key: boolean; from_env: boolean }>("curseforge_status"),
  setCurseforgeKey: (key: string) => invoke<void>("set_curseforge_key", { key }),
  contentCategories: (provider: Provider, kind: ContentKind) => invoke<ContentCategory[]>("content_categories", { provider, kind }),
  openDataFolder: () => invoke<void>("open_data_folder"),
  dataFolderStatus: () => invoke<DataFolderStatus>("data_folder_status"),
  dataFolderCheck: (path: string) => invoke<DataFolderCheck>("data_folder_check", { path }),
  /** Moves the data (or switches to a folder that has some), then restarts the app. */
  dataFolderChange: (path: string, existing: boolean) => invoke<void>("data_folder_change", { path, existing }),
  dataFolderDeleteOld: () => invoke<void>("data_folder_delete_old"),
  contentSearch: (provider: Provider, query: SearchQuery) => invoke<SearchPage>("content_search", { provider, query }),
  contentProject: (provider: Provider, id: string) => invoke<Project>("content_project", { provider, id }),
  /** Versions that fit an instance, or a Minecraft version and loader. */
  contentVersions: (provider: Provider, id: string, kind: ContentKind, fits: { instanceId?: string; gameVersion?: string; loader?: string } = {}) =>
    invoke<ProjectVersion[]>("content_versions", { provider, id, kind, ...fits }),
  contentList: (instanceId: string) => invoke<InstalledItem[]>("content_list", { instanceId }),
  contentSuggest: (instanceId: string) => invoke<Suggestions>("content_suggest", { instanceId }),
  contentPlan: (instanceId: string, provider: Provider, kind: ContentKind, project: string, version: string | null) =>
    invoke<InstallPlan>("content_plan", { instanceId, provider, kind, project, version }),
  contentInstall: (instanceId: string, provider: Provider, kind: ContentKind, project: string, version: string | null) =>
    invoke<string[]>("content_install", { instanceId, provider, kind, project, version }),
  contentSetEnabled: (instanceId: string, kind: ContentKind, filename: string, enabled: boolean) =>
    invoke<void>("content_set_enabled", { instanceId, kind, filename, enabled }),
  contentRemove: (instanceId: string, kind: ContentKind, filename: string) => invoke<void>("content_remove", { instanceId, kind, filename }),
  contentUpdates: (instanceId: string) => invoke<ContentUpdate[]>("content_updates", { instanceId }),
  contentApplyUpdates: (instanceId: string, filenames: string[]) => invoke<string[]>("content_apply_updates", { instanceId, filenames }),
  contentAddFiles: (instanceId: string, kind: ContentKind, paths: string[]) => invoke<number>("content_add_files", { instanceId, kind, paths }),
  openContentFolder: (instanceId: string, kind: ContentKind) => invoke<void>("open_content_folder", { instanceId, kind }),

  packGetMissing: (instanceId: string) => invoke<number>("pack_get_missing", { instanceId }),
  packDismissMissing: (instanceId: string) => invoke<void>("pack_dismiss_missing", { instanceId }),
  contentIcon: (instanceId: string, kind: ContentKind, filename: string) => invoke<string | null>("content_icon", { instanceId, kind, filename }),
  packReadFile: (path: string) => invoke<PackPreview>("pack_read_file", { path }),
  packFetch: (provider: Provider, projectId: string, versionId: string | null, title: string, iconUrl: string | null) =>
    invoke<PackPreview>("pack_fetch", { provider, projectId, versionId, title, iconUrl }),
  packInstall: (path: string, source: PackSource | null, name: string | null, memoryMb: number | null) =>
    invoke<string>("pack_install", { path, source, name, memoryMb }),
  packStatus: (instanceId: string) => invoke<PackStatus | null>("pack_status", { instanceId }),
  packVersions: (instanceId: string) => invoke<ProjectVersion[]>("pack_versions", { instanceId }),
  packPlanUpdate: (instanceId: string, versionId: string | null, path: string | null) =>
    invoke<UpdatePreview>("pack_plan_update", { instanceId, versionId, path }),
  packApplyUpdate: (instanceId: string, path: string, source: PackSource | null) =>
    invoke<UpdatePlan>("pack_apply_update", { instanceId, path, source }),
  gameEntries: (instanceId: string) => invoke<{ name: string; dir: boolean }[]>("instance_game_entries", { instanceId }),
  packExport: (instanceId: string, request: ExportRequest, dest: string) => invoke<ExportReport>("pack_export", { instanceId, request, dest }),

  worlds: (instanceId: string) => invoke<World[]>("worlds_list", { instanceId }),
  worldBackup: (instanceId: string, world: string) => invoke<Backup>("world_backup", { instanceId, world }),
  worldBackups: (instanceId: string, world: string | null) => invoke<Backup[]>("world_backups", { instanceId, world }),
  worldRestore: (instanceId: string, world: string, file: string) => invoke<Backup | null>("world_restore", { instanceId, world, file }),
  worldBackupDelete: (instanceId: string, world: string, file: string) => invoke<void>("world_backup_delete", { instanceId, world, file }),
  worldDelete: (instanceId: string, world: string) => invoke<string>("world_delete", { instanceId, world }),
  worldOpenFolder: (instanceId: string, world: string | null, backups = false) => invoke<void>("world_open_folder", { instanceId, world, backups }),
  screenshots: (instanceId: string) => invoke<Screenshot[]>("screenshots_list", { instanceId }),
  screenshotDelete: (instanceId: string, file: string) => invoke<void>("screenshot_delete", { instanceId, file }),
  screenshotOpen: (instanceId: string, file: string | null, reveal = false) => invoke<void>("screenshot_open", { instanceId, file, reveal }),
  servers: (instanceId: string) => invoke<Server[]>("servers_list", { instanceId }),
  saveServers: (instanceId: string, servers: Server[]) => invoke<void>("servers_save", { instanceId, servers }),
  pingServer: (address: string) => invoke<ServerStatus>("server_ping", { address }),
  wardrobe: (id: string) => invoke<Wardrobe>("account_wardrobe", { id }),
  /** Wear a skin from the library. */
  wearSkin: (id: string, skin: string) => invoke<Wardrobe>("account_wear_skin", { id, skin }),
  skins: () => invoke<SavedSkin[]>("skins_list"),
  addSkins: (paths: string[]) => invoke<string | null>("skins_add", { paths }),
  updateSkin: (skin: string, change: { name?: string; variant?: SkinVariant }) => invoke<void>("skins_update", { skin, ...change }),
  removeSkin: (skin: string) => invoke<void>("skins_remove", { skin }),
  /** A Mojang skin or cape picture as a data URL. */
  skinTexture: (url: string) => invoke<string>("skins_texture", { url }),
  resetSkin: (id: string) => invoke<Wardrobe>("account_reset_skin", { id }),
  setCape: (id: string, cape: string | null) => invoke<Wardrobe>("account_set_cape", { id, cape }),
};

/** Error text from a rejected command. */
export function errorText(e: unknown): string {
  if (typeof e === "string") return e;
  if (e instanceof Error) return e.message;
  return JSON.stringify(e);
}
