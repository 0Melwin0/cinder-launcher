// Builds a release: the signed installer and the latest.json that installed copies of Cinder
// read to find it. Publishes nothing; prints the command that does.
//
//   node scripts/release.mjs <notes file> [-- extra arguments for "tauri build"]
//
// The version comes from Cargo.toml. The signing key is read from ~/.tauri/cinder-updater.key
// (or CINDER_SIGNING_KEY); set TAURI_SIGNING_PRIVATE_KEY_PASSWORD if it has a password.
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

const REPO = "0Melwin0/cinder-launcher";
const root = path.resolve(import.meta.dirname, "..");
const fail = (why) => {
  console.error(why);
  process.exit(1);
};

const split = process.argv.indexOf("--");
const own = process.argv.slice(2, split < 0 ? undefined : split);
const extra = split < 0 ? [] : process.argv.slice(split + 1);
if (own.length !== 1) fail("Usage: node scripts/release.mjs <notes file> [-- extra arguments for tauri build]");
const notesFile = path.resolve(own[0]);
const notes = fs.readFileSync(notesFile, "utf8").trim();
const key = process.env.CINDER_SIGNING_KEY ?? path.join(os.homedir(), ".tauri", "cinder-updater.key");
if (!fs.existsSync(key)) fail(`No signing key at ${key}. Restore it from your backup; a new one can't update existing installs.`);

const debug = extra.includes("--debug");
const env = { ...process.env, TAURI_SIGNING_PRIVATE_KEY: key, TAURI_SIGNING_PRIVATE_KEY_PASSWORD: process.env.TAURI_SIGNING_PRIVATE_KEY_PASSWORD ?? "" };
if (!debug) {
  // Panic messages hold source paths, which would put the builder's user name in the program.
  const hide = [[path.join(os.homedir(), ".cargo"), "cargo"], [path.join(os.homedir(), ".rustup"), "rustup"], [root, "cinder"]];
  env.CARGO_ENCODED_RUSTFLAGS = hide.map(([from, to]) => `--remap-path-prefix=${from}=${to}`).join("\x1f");
}
const started = Date.now();
const tauri = path.join(root, "app", "node_modules", "@tauri-apps", "cli", "tauri.js");
const config = JSON.stringify({ bundle: { createUpdaterArtifacts: true } });
const built = spawnSync(process.execPath, [tauri, "build", "--config", config, ...extra], { cwd: path.join(root, "app"), env, stdio: "inherit" });
if (built.status !== 0) fail("The build failed.");

const target = path.join(root, "target", debug ? "debug" : "release");
const bundles = path.join(target, "bundle", "nsis");
const setup = fs
  .readdirSync(bundles)
  .filter((f) => f.endsWith("-setup.exe") && fs.statSync(path.join(bundles, f)).mtimeMs >= started)
  .map((f) => path.join(bundles, f));
if (setup.length !== 1 || !fs.existsSync(setup[0] + ".sig")) fail("Expected one new, signed installer.");
const version = /_(\d+\.\d+\.\d+[^_]*)_/.exec(path.basename(setup[0]))[1];

if (!debug) {
  const program = fs.readFileSync(path.join(target, "launcher-app.exe")).toString("latin1").toLowerCase();
  if (program.includes(`users\\${os.userInfo().username.toLowerCase()}`)) fail("The program contains a path with your user name.");
}

// GitHub turns spaces in file names into dots, so leave them out.
const out = path.join(target, "publish", version);
fs.rmSync(out, { recursive: true, force: true });
fs.mkdirSync(out, { recursive: true });
const name = `Cinder-Launcher-${version}-setup.exe`;
fs.copyFileSync(setup[0], path.join(out, name));
const latest = {
  version,
  notes,
  pub_date: new Date().toISOString(),
  platforms: {
    "windows-x86_64": {
      signature: fs.readFileSync(setup[0] + ".sig", "utf8").trim(),
      url: `https://github.com/${REPO}/releases/download/v${version}/${name}`,
    },
  },
};
fs.writeFileSync(path.join(out, "latest.json"), JSON.stringify(latest, null, 2));

console.log(`\nReady in ${out}\nSHA-256 ${createHash("sha256").update(fs.readFileSync(path.join(out, name))).digest("hex")}\n`);
console.log("Commit and push first, then publish (both files have to go up together):\n");
console.log(`gh release create v${version} "${path.join(out, name)}" "${path.join(out, "latest.json")}" -R ${REPO} --title "Cinder Launcher ${version}" --notes-file "${notesFile}" --latest`);
