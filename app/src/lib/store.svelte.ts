// App-wide reactive state. Pages read from here; backend events update it.
import { listen } from "@tauri-apps/api/event";
import { api, errorText, type AccountsView, type AppInfo, type BedrockInstall, type GameState, type InstanceSummary, type LaunchAs, type ServerRow, type ServerState, type Settings, type TaskView, type UpdateInfo } from "./api";

export type Route =
  | { name: "home" }
  | { name: "library" }
  | { name: "instance"; id: string; tab?: "overview" | "content" | "worlds" | "screenshots" | "servers" | "settings" | "logs" }
  | { name: "servers" }
  | { name: "server"; id: string }
  | { name: "discover"; instanceId?: string }
  | { name: "skins" }
  | { name: "downloads" }
  | { name: "accounts" }
  | { name: "settings" };

export interface Toast {
  id: number;
  kind: "info" | "error" | "success";
  text: string;
}

export const app = $state({
  route: { name: "home" } as Route,
  info: null as AppInfo | null,
  settings: null as Settings | null,
  accounts: { accounts: [], default_id: null, offline_allowed: false } as AccountsView,
  /** All instances, most recently played first (Home, sidebar counts). */
  recent: [] as InstanceSummary[],
  /** Local servers. */
  servers: [] as ServerRow[],
  /** What each server is doing; missing = never started. */
  serverStates: {} as Record<string, ServerState>,
  /** Bedrock Edition on this computer; null: not looked yet. */
  bedrock: null as BedrockInstall[] | null,
  /** A newer Cinder is out; null: none found. */
  update: null as UpdateInfo | null,
  updateOpen: false,
  /** The window was closed while servers run. */
  quitOpen: false,
  /** Bumped whenever instances change; pages re-query on change. */
  instancesVersion: 0,
  tasks: [] as TaskView[],
  games: {} as Record<string, GameState>,
  toasts: [] as Toast[],
  newInstanceOpen: false,
  tourOpen: false,
});

let toastId = 0;
export function toast(text: string, kind: Toast["kind"] = "info", ms = 4500) {
  const id = ++toastId;
  app.toasts.push({ id, kind, text });
  setTimeout(() => {
    const i = app.toasts.findIndex((t) => t.id === id);
    if (i >= 0) app.toasts.splice(i, 1);
  }, ms);
}

export function go(route: Route) {
  app.route = route;
}

export async function refreshInstances() {
  [app.recent, app.servers] = await Promise.all([api.listInstances({ sort: "last_played" }), api.host.all()]);
  app.instancesVersion++;
}

export async function refreshAccounts() {
  app.accounts = await api.accounts();
}

// ---- downloads: poll only while something runs (ADR-4) ----------------------
let pollTimer: ReturnType<typeof setTimeout> | null = null;
async function pollTasks() {
  pollTimer = null;
  try {
    app.tasks = await api.tasks();
  } catch {
    /* backend busy; next tick */
  }
  if (app.tasks.some((t) => t.state === "running")) {
    pollTimer = setTimeout(pollTasks, 250);
  }
}
export function kickTasks() {
  if (!pollTimer) pollTimer = setTimeout(pollTasks, 0);
}

export const runningCount = () => app.tasks.filter((t) => t.state === "running").length;

export function gameState(id: string): GameState["state"] | "idle" {
  const s = app.games[id];
  if (!s || s.state === "exited" || s.state === "failed") return "idle";
  return s.state;
}

export const serverPhase = (id: string) => app.serverStates[id]?.phase ?? null;

export async function play(inst: { id: string; name: string }, launchAs?: LaunchAs, join?: [string, number]) {
  if (gameState(inst.id) !== "idle") return;
  app.games[inst.id] = { id: inst.id, state: "preparing" };
  try {
    await api.launch(inst.id, launchAs, join);
  } catch (e) {
    app.games[inst.id] = { id: inst.id, state: "failed", error: errorText(e) };
    toast(errorText(e), "error");
  }
}

export async function stopGame(id: string) {
  await api.stop(id);
}

const findBedrock = () => api.bedrock.installed().then((b) => (app.bedrock = b)).catch(() => {});

/** Look for a new Cinder at start and every 6 hours. Failing is fine: Settings → About says why. */
async function watchForUpdates() {
  if (!(await api.updateSupported())) return;
  const look = async () => {
    if (!app.settings?.check_updates || app.update) return;
    app.update = await api.updateCheck().catch(() => null);
  };
  look();
  setInterval(look, 6 * 60 * 60 * 1000);
}

export async function init() {
  const [info, settings] = await Promise.all([api.appInfo(), api.getSettings()]);
  app.info = info;
  app.settings = settings;

  await listen("instances-changed", () => refreshInstances());
  await listen("accounts-changed", () => refreshAccounts());
  await listen("tasks-changed", () => kickTasks());
  await listen<GameState>("game-state", (e) => {
    const s = e.payload;
    const wasRunning = app.games[s.id]?.state === "running";
    app.games[s.id] = s;
    if (s.state === "running" && !wasRunning && app.settings?.open_logs_on_launch) go({ name: "instance", id: s.id, tab: "logs" });
    const name = app.recent.find((i) => i.id === s.id)?.name ?? "Game";
    if (s.state === "failed") toast(`${name}: ${s.error}`, "error", 9000);
    if (s.state === "exited" && s.crashed) toast(`${name} crashed (exit code ${s.code}). Check the Logs tab.`, "error", 9000);
  });

  await listen<ServerState>("server-state", (e) => {
    app.serverStates[e.payload.id] = e.payload;
    if (e.payload.error) toast(`${app.servers.find((s) => s.id === e.payload.id)?.name ?? "Server"}: ${e.payload.error}`, "error", 9000);
  });
  await listen("close-blocked", () => (app.quitOpen = true));

  await Promise.all([refreshInstances(), refreshAccounts()]);
  for (const s of await api.host.states()) app.serverStates[s.id] = s;
  for (const id of await api.runningInstances()) app.games[id] = { id, state: "running", pid: null };
  kickTasks();
  // Pick up instances added or edited outside the app.
  window.addEventListener("focus", () => {
    api.syncInstances();
    findBedrock();
  });
  findBedrock();
  watchForUpdates();
}
