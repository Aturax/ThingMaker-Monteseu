import type { ToolPatch } from "@thingmaker/contracts";
import { t } from "./i18n";

/**
 * What the computer puts on a picture it sent the phone as a thumbnail: the
 * id to ask for the original by, and the original's size and type.
 */
export type RemoteFull = { id: string; bytes?: number; mimeType?: string };

/** Reads the `thingmakerFull` mark off a block, if it is a well-formed one. */
export function remoteFull(value: unknown): RemoteFull | undefined {
  if (!value || typeof value !== "object") return undefined;
  const full = value as Record<string, unknown>;
  if (typeof full.id !== "string" || !full.id) return undefined;
  return { id: full.id, ...(typeof full.bytes === "number" ? { bytes: full.bytes } : {}), ...(typeof full.mimeType === "string" ? { mimeType: full.mimeType } : {}) };
}

/** `full`: on the phone, the picture is a thumbnail and this fetches the original. */
export type ToolImage = { data?: string; mimeType?: string; uri?: string; full?: RemoteFull };

/** Separate image bytes from diagnostic text, including nested ACP/MCP results. */
export function toolImages(value: unknown): { detail: unknown; images: ToolImage[] } {
  const images: ToolImage[] = [];
  const walk = (node: unknown): unknown => {
    if (typeof node === "string" && /^[\s]*[\[{]/.test(node)) {
      // Some providers put the entire MCP result inside a text block.
      try {
        const before = images.length;
        const detail = walk(JSON.parse(node));
        if (images.length > before) return detail;
      } catch { /* Ordinary tool text remains verbatim. */ }
      return node;
    }
    if (Array.isArray(node)) return node.map(walk);
    if (!node || typeof node !== "object") return node;
    const record = node as Record<string, unknown>;
    const source = record.source && typeof record.source === "object" ? record.source as Record<string, unknown> : undefined;
    const resource = record.resource && typeof record.resource === "object" ? record.resource as Record<string, unknown> : undefined;
    const mime = record.mimeType ?? record.mime_type ?? source?.media_type ?? resource?.mimeType;
    const data = record.data ?? source?.data ?? resource?.blob;
    const uri = record.uri ?? resource?.uri;
    const url = typeof record.image_url === "string" ? record.image_url : (record.image_url as { url?: unknown } | undefined)?.url;
    if (record.type === "image" || record.type === "image_url" || (record.type === "resource" && typeof mime === "string" && mime.startsWith("image/"))) {
      const full = remoteFull(record.thingmakerFull);
      images.push({
        ...(full ? { full } : {}),
        ...(typeof data === "string" ? { data } : typeof url === "string" && /^data:image\//i.test(url) ? { data: url } : {}),
        ...(typeof mime === "string" ? { mimeType: mime } : {}),
        ...(typeof uri === "string" ? { uri } : {}),
      });
      return t("[image shown below]");
    }
    return Object.fromEntries(Object.entries(record).map(([key, child]) => [key, walk(child)]));
  };
  return { detail: walk(value), images };
}

const PICTURE = /\.(?:png|jpe?g|webp|gif)$/i;
// The input fields tools name the file they read or view in.
const PATH_FIELDS = ["path", "file_path", "filePath", "image_path", "imagePath", "image", "file"];

/**
 * The pictures a tool says it looked at, for a tool whose result does not
 * carry the picture itself: Codex's View image reports only `{ path }` (and
 * the same path in `locations`), and the image goes to the model alone. The
 * paths are as the tool wrote them: absolute, `~/`, or workspace-relative.
 * Shell commands are left out: they name pictures without showing them.
 */
export function viewedPictures(patch: ToolPatch): string[] {
  if (patch.toolKind === "execute") return [];
  const found = new Set<string>();
  const add = (value: unknown) => {
    if (typeof value !== "string") return;
    const path = value.trim().replace(/^file:\/\//, "");
    if (PICTURE.test(path) && !/^[a-z]+:\/\//i.test(path) && !path.split("/").includes("..")) found.add(path);
  };
  const input = patch.rawInput;
  if (input && typeof input === "object" && !Array.isArray(input)) for (const field of PATH_FIELDS) add((input as Record<string, unknown>)[field]);
  if (Array.isArray(patch.locations)) for (const location of patch.locations) add(location && typeof location === "object" ? (location as { path?: unknown }).path : undefined);
  return [...found].slice(0, 4);
}
