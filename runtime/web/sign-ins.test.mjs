import assert from "node:assert/strict";
import { createCipheriv, createHash } from "node:crypto";
import { mkdtemp, readFile, rm, stat } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import test from "node:test";
import { randomBytes } from "node:crypto";
import { chromiumKey, parseSites, readChromiumCookies, readFirefoxCookies, signInStore, unseal, wanted } from "./sign-ins.mjs";

const NOW = 1_800_000_000;
// Chromium counts microseconds from 1601.
const chromiumTime = seconds => (BigInt(seconds) + 11644473600n) * 1000000n;

function encrypt(key, value, host) {
  const cipher = createCipheriv("aes-128-cbc", key, Buffer.alloc(16, 0x20));
  const plain = Buffer.concat([createHash("sha256").update(host).digest(), Buffer.from(value)]);
  return Buffer.concat([Buffer.from("v10"), cipher.update(plain), cipher.final()]);
}

test("reads a Chromium profile's cookies with its Keychain password, keeping only the chosen sites", () => {
  const key = chromiumKey("peanuts");
  const db = new DatabaseSync(":memory:");
  db.exec(`CREATE TABLE meta (key TEXT, value TEXT); INSERT INTO meta VALUES ('version', '24');
    CREATE TABLE cookies (host_key TEXT, name TEXT, value TEXT, encrypted_value BLOB, path TEXT, expires_utc INTEGER,
      is_secure INTEGER, is_httponly INTEGER, samesite INTEGER, has_expires INTEGER, is_persistent INTEGER);`);
  const add = db.prepare("INSERT INTO cookies VALUES (?, ?, '', ?, '/', ?, ?, 1, ?, ?, ?)");
  add.run(".github.com", "user_session", encrypt(key, "abc123", ".github.com"), chromiumTime(NOW + 3600), 1, 1, 1, 1);
  add.run("github.com", "tz", encrypt(key, "Europe/Madrid", "github.com"), 0, 1, 0, 0, 0);
  add.run(".github.com", "old", encrypt(key, "gone", ".github.com"), chromiumTime(NOW - 10), 1, 2, 1, 1);
  add.run(".google.com", "SID", encrypt(key, "g", ".google.com"), chromiumTime(NOW + 3600), 0, 0, 1, 1);

  const github = readChromiumCookies(db, key, ["github.com"], NOW);
  assert.deepEqual(github, [
    { domain: ".github.com", name: "user_session", value: "abc123", path: "/", expires: NOW + 3600, secure: true, httpOnly: true, sameSite: "Lax" },
    { domain: "github.com", name: "tz", value: "Europe/Madrid", path: "/", expires: -1, secure: true, httpOnly: true, sameSite: "None" },
  ]);
  // SameSite=None without Secure would be refused by Chromium, so it imports as Lax.
  const all = readChromiumCookies(db, key, [], NOW);
  assert.equal(all.length, 3);
  assert.equal(all.find(item => item.name === "SID").sameSite, "Lax");
  assert.deepEqual(readChromiumCookies(db, chromiumKey("wrong"), [], NOW), []);
});

test("reads Firefox cookies, leaving container tabs out", () => {
  const db = new DatabaseSync(":memory:");
  db.exec(`CREATE TABLE moz_cookies (originAttributes TEXT, name TEXT, value TEXT, host TEXT, path TEXT, expiry INTEGER,
    isSecure INTEGER, isHttpOnly INTEGER, sameSite INTEGER);`);
  const add = db.prepare("INSERT INTO moz_cookies VALUES (?, ?, ?, ?, '/', ?, 1, 0, ?)");
  add.run("", "session", "s1", ".notion.so", (NOW + 60) * 1000, 2);
  add.run("^userContextId=2", "session", "work", ".notion.so", NOW + 60, 1);
  add.run("", "old", "x", ".notion.so", NOW - 1, 1);
  assert.deepEqual(readFirefoxCookies(db, [], NOW), [
    { domain: ".notion.so", name: "session", value: "s1", path: "/", expires: NOW + 60, secure: true, httpOnly: false, sameSite: "Strict" },
  ]);
});

test("a chosen site keeps its own cookies and the parent domain's", () => {
  assert.deepEqual(parseSites("https://www.GitHub.com/login, notion.so\naccounts.google.com nonsense:// "), ["github.com", "notion.so", "accounts.google.com"]);
  assert.ok(wanted(".google.com", ["accounts.google.com"]));
  assert.ok(wanted("api.github.com", ["github.com"]));
  assert.ok(!wanted(".evilgithub.com", ["github.com"]));
  assert.ok(wanted("anything.example", []));
});

test("sessions sharing the store never undo each other's sign-ins", async () => {
  const folder = await mkdtemp(join(tmpdir(), "sign-ins-test-"));
  const browser = cookies => ({ storageState: async () => ({ cookies, origins: [] }) });
  const cookie = (name, value, domain = ".example.com") => ({ domain, name, value, path: "/", expires: -1, secure: true, httpOnly: true, sameSite: "Lax" });
  try {
    const key = randomBytes(32);
    const a = signInStore(folder, () => key), b = signInStore(folder, () => key);
    assert.equal(await a.sites(), 0);
    await a.add([cookie("imported", "1", ".github.com")]);
    // Windows has no POSIX permission bits (files always report 0o666), so the owner-only check only means something elsewhere.
    if (process.platform !== "win32") assert.equal((await stat(join(folder, "sign-ins.json"))).mode & 0o777, 0o600);

    const startA = await a.load();
    const startB = await b.load();
    assert.equal(startA.cookies.length, 1);
    // B signs in somewhere; A, which still has the old state, saves afterwards.
    await b.save(browser([...startB.cookies, cookie("login", "b")]));
    await a.save(browser(startA.cookies));
    const stored = async () => unseal(key, await readFile(join(folder, "sign-ins.json"), "utf8"));
    let saved = (await stored()).cookies.map(item => item.name).sort();
    assert.deepEqual(saved, ["imported", "login"]);
    assert.equal(await a.sites(), 2);

    // A signs out of what it had: that goes, B's sign-in stays.
    await a.save(browser([]));
    saved = (await stored()).cookies.map(item => item.name);
    assert.deepEqual(saved, ["login"]);

    // On disk it is ciphertext: no cookie name or value, and another key reads nothing.
    const raw = await readFile(join(folder, "sign-ins.json"), "utf8");
    assert.doesNotMatch(raw, /login|example\.com/);
    assert.equal(await signInStore(folder, () => randomBytes(32)).sites(), 0);
    assert.throws(() => unseal(randomBytes(32), raw));

    await b.forget();
    assert.equal(await a.sites(), 0);
    // No folder or no key yet: nothing is saved.
    assert.equal(signInStore(undefined, () => key).enabled, false);
    assert.equal(signInStore(folder).enabled, false);
    await assert.rejects(signInStore(folder).add([cookie("x", "1")]), /Keychain/);
  } finally { await rm(folder, { recursive: true, force: true }); }
});
