// Sign-ins for the shared Web tab. One store in the app's data folder serves
// every session, so a site signed into once (in the Web tab, or imported from
// an installed browser) is still signed in the next time. Research reads and
// searches never use it: they run in their own empty browser.
import { execFile } from "node:child_process";
import { createCipheriv, createDecipheriv, pbkdf2Sync, randomBytes } from "node:crypto";
import { copyFile, mkdir, mkdtemp, readFile, readdir, rename, rm, stat, writeFile } from "node:fs/promises";
import { homedir, tmpdir } from "node:os";
import { basename, join } from "node:path";
import { promisify } from "node:util";

const run = promisify(execFile);

/** Chromium browsers on macOS: where each keeps its profiles, and the Keychain item that unlocks its cookies. */
const CHROMIUM_MAC = [
  { id: "chrome", name: "Google Chrome", dir: "Google/Chrome", service: "Chrome Safe Storage", account: "Chrome" },
  { id: "arc", name: "Arc", dir: "Arc/User Data", service: "Arc Safe Storage", account: "Arc" },
  { id: "brave", name: "Brave", dir: "BraveSoftware/Brave-Browser", service: "Brave Safe Storage", account: "Brave" },
  { id: "edge", name: "Microsoft Edge", dir: "Microsoft Edge", service: "Microsoft Edge Safe Storage", account: "Microsoft Edge" },
  { id: "vivaldi", name: "Vivaldi", dir: "Vivaldi", service: "Vivaldi Safe Storage", account: "Vivaldi" },
  { id: "chromium", name: "Chromium", dir: "Chromium", service: "Chromium Safe Storage", account: "Chromium" },
];

function macSupport() { return join(homedir(), "Library", "Application Support"); }
function firefoxProfiles() {
  if (process.platform === "darwin") return join(macSupport(), "Firefox", "Profiles");
  if (process.platform === "win32") return join(process.env.APPDATA || join(homedir(), "AppData", "Roaming"), "Mozilla", "Firefox", "Profiles");
  return join(homedir(), ".mozilla", "firefox");
}

async function exists(path) { try { await stat(path); return true; } catch { return false; } }

/** Chromium keeps cookies in the profile folder, or in its Network folder on newer builds. */
async function chromiumCookies(profile) {
  for (const path of [join(profile, "Cookies"), join(profile, "Network", "Cookies")]) if (await exists(path)) return path;
  return null;
}

/** The browsers and profiles on this computer that have cookies to import. */
export async function signInSources() {
  const sources = [];
  if (process.platform === "darwin") {
    for (const browser of CHROMIUM_MAC) {
      const root = join(macSupport(), browser.dir);
      let names = {};
      try { names = JSON.parse(await readFile(join(root, "Local State"), "utf8")).profile?.info_cache || {}; } catch {}
      let folders = [];
      try { folders = (await readdir(root)).filter(name => name === "Default" || /^Profile \d+$/.test(name)); } catch { continue; }
      for (const folder of folders) {
        if (!await chromiumCookies(join(root, folder))) continue;
        const label = names[folder]?.name;
        sources.push({ id: browser.id + ":" + folder, label: browser.name + (label ? " · " + label : folders.length > 1 ? " · " + folder : "") });
      }
    }
  }
  try {
    const root = firefoxProfiles();
    for (const folder of await readdir(root)) {
      if (!await exists(join(root, folder, "cookies.sqlite"))) continue;
      sources.push({ id: "firefox:" + folder, label: "Firefox · " + folder.replace(/^[^.]*\./, "") });
    }
  } catch {}
  return sources;
}

/** Opens a private copy of a browser's database, so a browser that is running is never disturbed. */
async function withCopy(file, work) {
  const folder = await mkdtemp(join(tmpdir(), "thingmaker-sign-ins-"));
  try {
    const copy = join(folder, basename(file));
    await copyFile(file, copy);
    for (const suffix of ["-wal", "-shm", "-journal"]) await copyFile(file + suffix, copy + suffix).catch(() => {});
    const { DatabaseSync } = await import("node:sqlite");
    const db = new DatabaseSync(copy);
    try { return work(db); } finally { db.close(); }
  } finally { await rm(folder, { recursive: true, force: true }); }
}

/** Keeps a cookie when its site is one of the chosen ones, or a parent domain one of them needs. */
export function wanted(host, sites) {
  if (!sites.length) return true;
  const h = host.replace(/^\./, "").toLowerCase();
  return sites.some(site => h === site || h.endsWith("." + site) || site.endsWith("." + h));
}

export function parseSites(text) {
  return [...new Set(String(text || "").split(/[\s,]+/).map(item => {
    const value = item.trim().toLowerCase();
    if (!value) return "";
    try { return new URL(/^[a-z]+:\/\//.test(value) ? value : "https://" + value).hostname.replace(/^www\./, ""); } catch { return ""; }
  }).filter(Boolean))];
}

const SAME_SITE = { 0: "None", 1: "Lax", 2: "Strict" };
function cookie({ domain, name, value, path, expires, secure, httpOnly, sameSite }) {
  const site = SAME_SITE[sameSite] || "Lax";
  // Chromium refuses SameSite=None without Secure.
  return { domain, name, value, path: path || "/", expires, secure, httpOnly, sameSite: site === "None" && !secure ? "Lax" : site };
}

/** Chromium on macOS: AES-128-CBC under a key derived from the browser's Keychain password. */
export function chromiumDecrypt(encrypted, key, hashPrefix) {
  if (!encrypted?.length || encrypted.subarray(0, 3).toString() !== "v10") return null;
  const decipher = createDecipheriv("aes-128-cbc", key, Buffer.alloc(16, 0x20));
  const plain = Buffer.concat([decipher.update(encrypted.subarray(3)), decipher.final()]);
  // From database version 24 the value starts with a SHA-256 of the cookie's domain.
  return (hashPrefix ? plain.subarray(32) : plain).toString("utf8");
}
export function chromiumKey(password) { return pbkdf2Sync(password, "saltysalt", 1003, 16, "sha1"); }

// Chromium counts microseconds from 1601; cookies count seconds from 1970.
const CHROMIUM_EPOCH = 11644473600n;
export function readChromiumCookies(db, key, sites, now = Date.now() / 1000) {
  db.exec("PRAGMA query_only = 1");
  const version = Number(db.prepare("SELECT value FROM meta WHERE key = 'version'").get()?.value || 0);
  const columns = new Set(db.prepare("PRAGMA table_info(cookies)").all().map(column => column.name));
  const statement = db.prepare("SELECT * FROM cookies");
  statement.setReadBigInts(true);
  const cookies = [];
  for (const row of statement.all()) {
    if (!wanted(row.host_key, sites)) continue;
    let value = row.value;
    if (!value) {
      try { value = chromiumDecrypt(Buffer.from(row.encrypted_value), key, version >= 24); } catch { value = null; }
    }
    if (value === null || value === undefined) continue;
    const persistent = columns.has("has_expires") ? row.has_expires : columns.has("is_persistent") ? row.is_persistent : 1n;
    const expires = persistent && row.expires_utc ? Number(row.expires_utc / 1000000n - CHROMIUM_EPOCH) : -1;
    if (expires !== -1 && expires < now) continue;
    cookies.push(cookie({ domain: row.host_key, name: row.name, value, path: row.path, expires,
      secure: !!row.is_secure, httpOnly: !!row.is_httponly, sameSite: Number(row.samesite) }));
  }
  return cookies;
}

export function readFirefoxCookies(db, sites, now = Date.now() / 1000) {
  db.exec("PRAGMA query_only = 1");
  const cookies = [];
  // Container tabs keep their own cookies; only the normal ones are the person's usual sign-ins.
  for (const row of db.prepare("SELECT * FROM moz_cookies WHERE originAttributes = ''").all()) {
    if (!wanted(row.host, sites)) continue;
    // Newer Firefox counts expiry in milliseconds.
    const expires = row.expiry > 1e11 ? Math.floor(row.expiry / 1000) : row.expiry;
    if (expires < now) continue;
    cookies.push(cookie({ domain: row.host, name: row.name, value: row.value, path: row.path, expires,
      secure: !!row.isSecure, httpOnly: !!row.isHttpOnly, sameSite: row.sameSite }));
  }
  return cookies;
}

/** macOS asks the person before letting ThingMaker read the browser's Keychain item. */
async function keychainPassword(browser) {
  try {
    const { stdout } = await run("/usr/bin/security", ["find-generic-password", "-w", "-s", browser.service, "-a", browser.account], { timeout: 50000 });
    return stdout.trim();
  } catch (error) {
    if (error.killed) throw Error("macOS asked for Keychain access and nobody answered. Try again and choose Allow.");
    if (error.code === 44) throw Error(`${browser.name} has no Keychain entry for its cookies.`);
    throw Error(`ThingMaker could not unlock ${browser.name}'s cookies. Try again and choose Allow when macOS asks.`);
  }
}

/** Reads the cookies of one source from signInSources, keeping only the chosen sites (all when none). */
export async function importCookies(sourceId, sites) {
  const [browserId, folder] = String(sourceId).split(/:(.*)/s);
  if (!folder || folder.includes("/") || folder.includes("\\") || folder === "..") throw Error("Choose a browser to import from.");
  if (browserId === "firefox") {
    const file = join(firefoxProfiles(), folder, "cookies.sqlite");
    if (!await exists(file)) throw Error("That Firefox profile has no cookies.");
    return withCopy(file, db => readFirefoxCookies(db, sites));
  }
  const browser = process.platform === "darwin" && CHROMIUM_MAC.find(item => item.id === browserId);
  if (!browser) throw Error("Importing from this browser is not available on this computer.");
  const file = await chromiumCookies(join(macSupport(), browser.dir, folder));
  if (!file) throw Error(`That ${browser.name} profile has no cookies.`);
  const key = chromiumKey(await keychainPassword(browser));
  return withCopy(file, db => readChromiumCookies(db, key, sites));
}

/** Adds cookies to a browser context; one a browser refuses is skipped, not the rest. */
export async function addCookies(context, cookies) {
  try { await context.addCookies(cookies); }
  catch { for (const item of cookies) await context.addCookies([item]).catch(() => {}); }
}

const cookieKey = item => item.domain + "\t" + item.path + "\t" + item.name;
const live = (item, now) => item.expires === -1 || item.expires > now;

/** AES-256-GCM, so the file reads as nothing without the key and any tampering is refused. */
export function seal(key, value) {
  const iv = randomBytes(12);
  const cipher = createCipheriv("aes-256-gcm", key, iv);
  const data = Buffer.concat([cipher.update(JSON.stringify(value), "utf8"), cipher.final()]);
  return JSON.stringify({ v: 1, iv: iv.toString("base64"), tag: cipher.getAuthTag().toString("base64"), data: data.toString("base64") });
}
export function unseal(key, text) {
  const sealed = JSON.parse(text);
  if (sealed.v !== 1) throw Error("Unknown sign-ins format");
  const decipher = createDecipheriv("aes-256-gcm", key, Buffer.from(sealed.iv, "base64"));
  decipher.setAuthTag(Buffer.from(sealed.tag, "base64"));
  return JSON.parse(Buffer.concat([decipher.update(Buffer.from(sealed.data, "base64")), decipher.final()]).toString("utf8"));
}

/**
 * The saved sign-ins, encrypted with a key the desktop keeps in the system
 * keychain (`key()` gives it once it has arrived; without it nothing is
 * saved). Several sessions share the file, each with its own browser, so a
 * save writes only what this browser changed since it last read or wrote:
 * one session never undoes a sign-in another one just made.
 */
export function signInStore(directory, key = () => undefined) {
  const file = directory ? join(directory, "sign-ins.json") : null;
  let seen = { cookies: new Map(), origins: new Map() };
  const usable = () => !!file && key()?.length === 32;
  async function read() {
    try {
      const state = unseal(key(), await readFile(file, "utf8"));
      return { cookies: Array.isArray(state.cookies) ? state.cookies : [], origins: Array.isArray(state.origins) ? state.origins : [] };
    } catch { return { cookies: [], origins: [] }; }
  }
  async function write(state) {
    await mkdir(directory, { recursive: true, mode: 0o700 });
    const temporary = file + "." + process.pid + ".tmp";
    await writeFile(temporary, seal(key(), state), { mode: 0o600 });
    await rename(temporary, file);
  }
  function remember(state) {
    seen = {
      cookies: new Map(state.cookies.map(item => [cookieKey(item), JSON.stringify(item)])),
      origins: new Map(state.origins.map(item => [item.origin, JSON.stringify(item)])),
    };
  }
  function merge(saved, mine, before, keyOf) {
    const merged = new Map(saved.map(item => [keyOf(item), item]));
    const current = new Map(mine.map(item => [keyOf(item), item]));
    let changed = false;
    for (const [key, item] of current) {
      const text = JSON.stringify(item);
      if (before.get(key) !== text && JSON.stringify(merged.get(key)) !== text) { merged.set(key, item); changed = true; }
    }
    // Gone here (signed out, cleared): drop it, unless another session changed it since.
    for (const [key, text] of before) {
      if (!current.has(key) && merged.has(key) && JSON.stringify(merged.get(key)) === text) { merged.delete(key); changed = true; }
    }
    return { items: [...merged.values()], changed };
  }
  return {
    get enabled() { return usable(); },
    /** What a new browser starts with, as Playwright storage state. */
    async load() {
      if (!usable()) return undefined;
      const now = Date.now() / 1000;
      const state = await read();
      state.cookies = state.cookies.filter(item => live(item, now));
      remember(state);
      return state;
    },
    async save(context) {
      if (!usable() || !context) return;
      const mine = await context.storageState();
      const saved = await read();
      const now = Date.now() / 1000;
      const cookies = merge(saved.cookies, mine.cookies, seen.cookies, cookieKey);
      const origins = merge(saved.origins, mine.origins, seen.origins, item => item.origin);
      remember(mine);
      if (!cookies.changed && !origins.changed) return;
      await write({ cookies: cookies.items.filter(item => live(item, now)), origins: origins.items });
    },
    async add(cookies) {
      if (!usable()) throw Error("Saved sign-ins need Keychain access. Reopen the session and choose Allow.");
      const saved = await read();
      const merged = new Map(saved.cookies.map(item => [cookieKey(item), item]));
      for (const item of cookies) merged.set(cookieKey(item), item);
      await write({ cookies: [...merged.values()], origins: saved.origins });
    },
    async forget() {
      seen = { cookies: new Map(), origins: new Map() };
      if (file) await rm(file, { force: true });
    },
    /** How many sites have a saved sign-in, counting a site's subdomains once. */
    async sites() {
      if (!usable()) return 0;
      const now = Date.now() / 1000;
      const { cookies } = await read();
      return new Set(cookies.filter(item => live(item, now)).map(item => item.domain.replace(/^\./, "").split(".").slice(-2).join("."))).size;
    },
  };
}
