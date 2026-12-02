/**
 * Which images the transcript shows, and where.
 *
 * Agents make and look at images in several ways, and none of them is an
 * image block on the wire: Claude Code reads a PNG by its absolute path,
 * Codex's image tool saves under `$CODEX_HOME/generated_images`, and either
 * names the file it wrote in its reply. So images are found by path, in
 * agent messages and in the tools that read, view or make files, and each
 * image is shown once, where it first appears. Shell commands are left out:
 * `ls`, `cp` and `sips` name images without showing them, and a command line
 * is not where anyone looks for the picture.
 */
import type { ToolPatch } from "@thingmaker/contracts";
import type { Card } from "./projection";

/**
 * An image the renderer can read: inside the workspace, one Codex generated,
 * or (`local`) one an agent named by absolute or `~/` path in its reply.
 */
export type ImageRef = { kind: "workspace"; relative: string } | { kind: "generated"; path: string } | { kind: "local"; path: string };

/** Whether a path outside the workspace may be shown: only when an agent's own reply names it. */
export type Reach = { outside?: boolean };

const EXTENSION = /\.(?:png|jpe?g|webp|gif)$/i;
// Absolute or home-relative paths (no spaces) that start a word — not the
// tail of `assets/icon.png` — then workspace-relative ones. The character
// before a path is matched, not looked behind for (see markdown.tsx).
const ABSOLUTE = /(^|[^\w.@+/~-])(?:file:\/\/)?(~?\/(?:[\w.@+-]+\/)*[\w.@+-]+\.(?:png|jpe?g|webp|gif))(?![\w/])/gi;
const RELATIVE = /(?:^|[\s"'`(\[*])((?:\.\/)?(?:[\w.@+-]+\/)*[\w.@+-]+\.(?:png|jpe?g|webp|gif))(?=$|[\s"'`)\],;:!?*])/gi;
// A folder named in prose: an absolute or `~/` path that ends in a slash or
// whose last part has no extension.
const FOLDER = /(?:^|[\s"'`(\[*])(~?\/(?:[\w.@+-]+\/)*[\w@+-]+\/?)(?![\w.@+/-])/g;

// Codex's image tool saves under its home's `generated_images`: `~/.codex`, or
// an extra account's home that ThingMaker keeps under `accounts/codex/<id>`.
const GENERATED = /\/(?:\.codex|accounts\/codex\/[^/]+)\/generated_images\//;

/**
 * The image an image tool reports it saved, read from its output rather than
 * scanned for in text: the path can hold spaces ("Application Support"),
 * which a path in prose cannot.
 */
export function savedImage(patch: ToolPatch, root: string): ImageRef | null {
  const output = patch.rawOutput;
  const saved = output && typeof output === "object" ? (output as { savedPath?: unknown }).savedPath : undefined;
  return typeof saved === "string" && saved ? imageRefFor(saved, root) : null;
}

export function keyOf(ref: ImageRef): string {
  return ref.kind === "workspace" ? `w:${ref.relative}` : ref.kind === "generated" ? `g:${ref.path}` : `l:${ref.path}`;
}

/** Reads one path as an image the renderer may show, or null. */
export function imageRefFor(path: string, root: string, reach: Reach = {}): ImageRef | null {
  const clean = path.trim().replace(/^file:\/\//, "");
  if (!EXTENSION.test(clean) || /^[a-z]+:\/\//i.test(clean)) return null;
  if (clean.startsWith("/") || clean.startsWith("~/")) {
    const base = root.replace(/\/+$/, "");
    if (base && clean.startsWith(`${base}/`)) return { kind: "workspace", relative: clean.slice(base.length + 1) };
    if (GENERATED.test(clean)) return { kind: "generated", path: clean };
    if (reach.outside && !clean.split("/").includes("..")) return { kind: "local", path: clean };
    return null;
  }
  const relative = clean.replace(/^\.\//, "");
  if (relative.split("/").includes("..")) return null;
  return { kind: "workspace", relative };
}

/** The folders a piece of text names, for file names it lists on their own. */
export function foldersIn(text: string): string[] {
  const out = new Set<string>();
  for (const match of text.matchAll(FOLDER)) {
    const path = match[1];
    if (!path || path === "/" || path === "~/" || path.split("/").includes("..")) continue;
    // `/usr` and the like are words more often than folders worth listing.
    if (path.startsWith("/") && path.replace(/\/$/, "").split("/").length < 3) continue;
    out.add(path.replace(/\/+$/, ""));
  }
  return [...out].slice(0, 3);
}

/**
 * Every image a piece of text names, in order, without repeats. With
 * `outside`, a bare file name is also looked for in each folder the text
 * names ("they're in ~/Exports/promo/: a.png, b.png"); a candidate that is
 * not there renders nothing.
 */
export function imageRefsIn(text: string, root: string, reach: Reach = {}): ImageRef[] {
  const found = new Map<string, ImageRef>();
  const add = (path: string | undefined) => {
    if (!path) return;
    const ref = imageRefFor(path, root, reach);
    if (ref && !found.has(keyOf(ref))) found.set(keyOf(ref), ref);
  };
  const folders = reach.outside ? foldersIn(text) : [];
  const absolute = [...text.matchAll(ABSOLUTE)].map((match) => ({ index: (match.index ?? 0) + (match[1]?.length ?? 0), path: match[2], relative: false }));
  // Relative matches inside an absolute one are the same file seen again.
  const covered = (index: number) => absolute.some((entry) => index >= entry.index && index < entry.index + (entry.path?.length ?? 0) + 8);
  const relative = [...text.matchAll(RELATIVE)].filter((match) => !covered(match.index ?? 0)).map((match) => ({ index: match.index ?? 0, path: match[1], relative: true }));
  for (const entry of [...absolute, ...relative].sort((a, b) => a.index - b.index)) {
    if (entry.relative && entry.path) for (const folder of folders) add(`${folder}/${entry.path.replace(/^\.\//, "")}`);
    add(entry.path);
  }
  return [...found.values()];
}

/** How much of a tool's input and output is read for paths. A file read or
 *  a test run returns megabytes; the paths worth showing are near the top. */
const SCAN_CHARS = 24_000;

/** The strings in a value, up to a budget, without serialising all of it. */
export function textOf(value: unknown, budget = SCAN_CHARS): string {
  const parts: string[] = [];
  let left = budget;
  const walk = (node: unknown, depth: number) => {
    if (left <= 0 || node === null || node === undefined || depth > 8) return;
    if (typeof node === "string") {
      const piece = node.length > left ? node.slice(0, left) : node;
      parts.push(piece);
      left -= piece.length;
    } else if (Array.isArray(node)) {
      for (const item of node) {
        if (left <= 0) break;
        walk(item, depth + 1);
      }
    } else if (typeof node === "object") {
      for (const item of Object.values(node as Record<string, unknown>)) {
        if (left <= 0) break;
        walk(item, depth + 1);
      }
    }
  };
  walk(value, 0);
  return parts.join("\n");
}

/**
 * Each card's images, found once. Cards, messages and tool patches are
 * replaced, never changed in place, when an update arrives, so the object is
 * the cache key: a transcript that streams rescans only what changed, not
 * every tool output it has ever held.
 */
const scanned = new WeakMap<object, ImageRef[]>();

function cached(key: object, scan: () => ImageRef[]): ImageRef[] {
  let refs = scanned.get(key);
  if (!refs) {
    refs = scan();
    scanned.set(key, refs);
  }
  return refs;
}

/** Whether a tool's paths are worth showing as pictures. */
function showsImages(patch: ToolPatch): boolean {
  return patch.toolKind !== "execute";
}

// A Markdown image, `![alt](path)` or `![alt](<path>)`, with an optional title.
const MARKDOWN_IMAGE = /!\[[^\]]*\]\(\s*<?([^)\s>]+)>?(?:\s+["'][^"']*["'])?\s*\)/g;

/**
 * The images a reply already draws itself: Markdown images with a
 * workspace-relative path, which the message renders inline (absolute and
 * remote ones it leaves out, so those still show under the card).
 */
export function embeddedImages(text: string, root: string): ImageRef[] {
  const out: ImageRef[] = [];
  for (const match of text.matchAll(MARKDOWN_IMAGE)) {
    const src = match[1] ?? "";
    if (!src || src.startsWith("/") || src.startsWith("~") || /^[a-z]+:/i.test(src)) continue;
    const ref = imageRefFor(src, root);
    if (ref) out.push(ref);
  }
  return out;
}

/**
 * The images to show under each card, by card key: each image at its first
 * appearance only, so a file the worker made, the orchestrator read and the
 * reply named is one picture, not three.
 */
export function assignImages(cards: Card[], tools: Map<string, ToolPatch>, root: string): Map<string, ImageRef[]> {
  const seen = new Set<string>();
  const out = new Map<string, ImageRef[]>();
  const take = (key: string, refs: ImageRef[]) => {
    const fresh = refs.filter((ref) => !seen.has(keyOf(ref)));
    for (const ref of fresh) seen.add(keyOf(ref));
    if (fresh.length > 0) out.set(key, fresh.slice(0, 8));
  };
  for (const card of cards) {
    if (card.kind === "message" && card.message.role === "agent") {
      const message = card.message;
      const text = textOf(message.blocks.map((block) => (block.type === "text" ? block.text : "")));
      // A picture the reply already draws inline is shown: it counts as seen
      // and is not drawn again under the card.
      for (const ref of embeddedImages(text, root)) seen.add(keyOf(ref));
      // A reply may point outside the workspace (an export folder); tool
      // output may not, since tools read and list far more than they show.
      take(card.key, cached(message, () => imageRefsIn(text, root, { outside: true })));
    } else if (card.kind === "tool") {
      const patch = tools.get(card.toolCallId);
      if (!patch || !showsImages(patch)) continue;
      take(card.key, cached(patch, () => {
        const saved = savedImage(patch, root);
        const named = imageRefsIn([textOf(patch.rawInput, 8_000), textOf(patch.rawOutput), textOf(patch.content)].join("\n"), root);
        if (!saved) return named;
        // The same file again, or the tail of its path after a space read as
        // a workspace path of its own.
        const path = saved.kind === "workspace" ? saved.relative : saved.path;
        return [saved, ...named.filter((ref) => keyOf(ref) !== keyOf(saved) && !(ref.kind === "workspace" && path.endsWith(ref.relative)))];
      }));
    }
  }
  return out;
}
