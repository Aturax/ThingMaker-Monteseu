/**
 * A workspace image referenced from the transcript (agent Markdown, tool
 * output). Bytes are read natively, sniffed and dimension-checked before they
 * reach the page; the path shown is the workspace-relative one. Missing or
 * non-image paths render nothing rather than a broken image.
 */
import { useEffect, useState } from "react";
import { LOCAL_IMAGE_PREFIX, asConfigOptions, isLocalImageModel, type WorkspaceImage } from "@thingmaker/contracts";
import { t } from "../i18n";
import { api } from "../ipc";
import { useStore } from "../store";
import type { RemoteFull } from "../toolImages";
import { PaintPicture } from "./PaintPicture";

const cache = new Map<string, Promise<WorkspaceImage | null>>();

export function loadWorkspaceImage(workspaceId: string, relative: string, generated?: string, local?: string): Promise<WorkspaceImage | null> {
  const key = local ? `local|${local}` : generated ? `generated|${generated}` : `${workspaceId}|${relative}`;
  let pending = cache.get(key);
  if (!pending) {
    pending = (local ? api.localImage(local) : generated ? api.generatedImage(generated) : api.workspaceImage(workspaceId, relative)).catch(() => null);
    cache.set(key, pending);
    // Images may be regenerated at the same path; forget the entry soon.
    setTimeout(() => cache.delete(key), 15_000);
  }
  return pending;
}

/**
 * Markdown image hook: workspace-relative paths render inline, remote and
 * absolute ones are left out. With `editIn`, a reply's pictures in that
 * session get an edit pencil when it is an image session.
 */
export function workspaceImageRenderer(workspaceId: string, editIn?: string) {
  return (src: string, alt: string) => {
    if (!src || /^[a-z]+:\/\//i.test(src) || src.startsWith("/") || src.startsWith("data:")) return null;
    return <InlineImage alt={alt} relative={src.replace(/^\.\//, "")} workspaceId={workspaceId} {...(editIn ? { editIn } : {})} />;
  };
}

/**
 * Whether a session's image model can edit a picture: `null` when the session
 * is not on an image model at all, else why not, or "" when it can. The model
 * is the session's current one (its menu), else the one it opened on.
 */
export function useImageEditing(sessionId: string): string | null {
  const session = useStore((s) => s.sessions[sessionId]);
  const catalog = useStore((s) => s.providerModels.local);
  const loadModels = useStore((s) => s.loadProviderModels);
  const current = asConfigOptions(session?.projection.configOptions ?? session?.snapshot.configOptions).find((option) => option.configId === "model")?.currentValue;
  const opened = session?.localSetup?.model;
  const model = typeof current === "string" && current && isLocalImageModel(opened) ? `${LOCAL_IMAGE_PREFIX}${current.replace(LOCAL_IMAGE_PREFIX, "")}` : opened;
  const image = isLocalImageModel(model);
  useEffect(() => {
    if (image && !catalog) void loadModels("local");
  }, [image, catalog, loadModels]);
  if (!image) return null;
  const entry = catalog?.find((candidate) => candidate.id === model);
  if (!entry) return t("This image model is not installed here.");
  return entry.inputImage ? "" : t("{model} can only make new pictures. To edit this one, switch the session to FLUX.2 [klein].", { model: entry.name });
}

/** Opens a reply's picture to paint the area the next message should change. */
function BrushPicture({ sessionId, src, image, relative }: { sessionId: string; src: string; image: WorkspaceImage; relative: string }) {
  const why = useImageEditing(sessionId);
  const [open, setOpen] = useState(false);
  if (why === null) return null;
  return (
    <>
      <button
        aria-label={t("Paint on {path}", { path: relative })}
        className="icon-button inline-image-edit"
        disabled={why !== ""}
        onClick={() => setOpen(true)}
        title={why || t("Paint the part to change: your next message changes only that")}
        type="button"
      >
        {/* A mask: a frame with a painted area marked out inside it. */}
        <svg aria-hidden="true" fill="none" height="14" stroke="currentColor" strokeLinecap="round" strokeLinejoin="round" strokeWidth="1.8" viewBox="0 0 24 24" width="14">
          <rect height="18" rx="3" width="18" x="3" y="3" />
          <circle cx="12" cy="12" fill="currentColor" fillOpacity="0.35" r="5" strokeDasharray="2.5 2.5" />
        </svg>
      </button>
      {open && <PaintPicture absolutePath={image.absolutePath} height={image.height} onClose={() => setOpen(false)} relative={relative} sessionId={sessionId} src={src} width={image.width} />}
    </>
  );
}

/** Attaches a reply's picture to the next message, so that message edits it. */
function EditPicture({ sessionId, absolutePath, relative }: { sessionId: string; absolutePath: string; relative: string }) {
  const why = useImageEditing(sessionId);
  const addAttachments = useStore((s) => s.addAttachments);
  const focusComposer = useStore((s) => s.focusComposer);
  const setError = useStore((s) => s.setError);
  const [busy, setBusy] = useState(false);
  if (why === null) return null;
  const edit = async () => {
    setBusy(true);
    try {
      addAttachments(sessionId, await api.attachmentAddPaths([absolutePath]));
      focusComposer();
    } catch (error) {
      setError(String((error as { message?: string })?.message ?? error));
    } finally {
      setBusy(false);
    }
  };
  const disabled = busy || why !== "";
  return (
    <button
      aria-label={t("Edit {path}", { path: relative })}
      className="icon-button inline-image-edit"
      disabled={disabled}
      onClick={() => void edit()}
      title={why || t("Edit this picture: your next message changes it")}
      type="button"
    >
      <svg aria-hidden="true" fill="none" height="14" stroke="currentColor" strokeLinecap="round" strokeLinejoin="round" strokeWidth="1.8" viewBox="0 0 24 24" width="14">
        <path d="M4 20h4L19 9a2.8 2.8 0 0 0-4-4L4 16v4Z" />
        <path d="m13.5 6.5 4 4" />
      </svg>
    </button>
  );
}

/**
 * Builds a usable `src` from an ACP image block's `data`, which arrives either
 * as bare base64 or as a complete data URL depending on what produced it.
 * Prefixing a value that is already a data URL is what turned attached images
 * into broken-image icons in the transcript.
 */
export function imageSource(data: string, mimeType: string | null | undefined): string {
  const trimmed = data.trim();
  if (/^data:/i.test(trimmed)) return trimmed;
  // Base64 may arrive wrapped; whitespace is not valid inside a data URL.
  return `data:${mimeType ?? "image/png"};base64,${trimmed.replace(/\s+/g, "")}`;
}

const originals = new Map<string, Promise<string>>();

/** The original of a thumbnail, fetched once per page. */
function loadOriginal(id: string): Promise<string> {
  let pending = originals.get(id);
  if (!pending) {
    pending = api.remoteImage(id).then((image) => imageSource(image.data, image.mimeType));
    pending.catch(() => originals.delete(id));
    originals.set(id, pending);
  }
  return pending;
}

/**
 * A picture the phone got as a thumbnail: shown small in the transcript, and
 * fetched whole from the computer only when tapped.
 */
function ThumbnailImage({ data, full }: { data: string; full: RemoteFull }) {
  const [open, setOpen] = useState(false);
  const [original, setOriginal] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [actualSize, setActualSize] = useState(false);
  const size = full.bytes ? `${Math.max(1, Math.round(full.bytes / 1024))} KiB` : "";

  const show = () => {
    setOpen(true);
    setError(null);
    loadOriginal(full.id).then(setOriginal, (failure: unknown) => setError((failure as { message?: string })?.message ?? t("The picture could not be loaded.")));
  };

  return (
    <>
      <button className="inline-image-button remote-thumb" onClick={show} title={t("Tap to load the full picture")} type="button">
        {data ? <img alt={t("attached image")} className="image" src={imageSource(data, "image/jpeg")} /> : <span className="chip small">{t("picture")}</span>}
        <span className="remote-thumb-label small muted">{size ? t("Preview · tap for full size ({size})", { size }) : t("Preview · tap for full size")}</span>
      </button>
      {open && (
        <div aria-modal="true" className="modal-backdrop" onClick={() => setOpen(false)} role="dialog">
          <div className={`image-lightbox${actualSize ? " image-lightbox-actual" : ""}`} onClick={(e) => e.stopPropagation()}>
            {original ? (
              <div className="image-lightbox-scroll">
                <img alt={t("attached image")} onClick={() => setActualSize((value) => !value)} src={original} />
              </div>
            ) : error ? (
              <p className="muted">{error}</p>
            ) : (
              <>
                {data && <img alt={t("attached image")} className="image-lightbox-preview" src={imageSource(data, "image/jpeg")} />}
                <p className="small muted">{t("Loading the full picture…")}</p>
              </>
            )}
            <div className="row wrap">
              {original && <span className="small muted">{actualSize ? t("Actual size · tap the picture to fit") : t("Tap the picture to see it at actual size")}</span>}
              <button className="button button-small" onClick={() => setOpen(false)} type="button">
                {t("Close")}
              </button>
            </div>
          </div>
        </div>
      )}
    </>
  );
}

/** An image content block, with a labelled fallback instead of a broken icon. */
export function BlockImage({ data, mimeType, uri, workspaceId, full }: { data: string | null | undefined; mimeType: string | null | undefined; uri: string | null | undefined; workspaceId: string; full?: RemoteFull | undefined }) {
  const [broken, setBroken] = useState(false);
  const openUrl = useStore((s) => s.openUrl);

  // A thumbnail from the computer: the original comes on a tap.
  if (full && !broken) return <ThumbnailImage data={data ?? ""} full={full} />;
  // A workspace-relative uri is a file we can read ourselves.
  if (!data && uri && !/^[a-z]+:\/\//i.test(uri) && !uri.startsWith("/")) {
    return <InlineImage relative={uri.replace(/^\.\//, "")} workspaceId={workspaceId} />;
  }
  if (!data || broken) {
    return (
      <span className="chip small" title={broken ? t("the image data in this message could not be decoded") : undefined}>
        {broken ? t("image could not be displayed") : uri ? t("image {uri}", { uri }) : t("image (inline)")}
        {uri && /^file:\/\//i.test(uri) && (
          <button className="link small" onClick={() => void openUrl(uri)} type="button">
            {t("open")}
          </button>
        )}
      </span>
    );
  }
  return <img alt={t("attached image")} className="image" onError={() => setBroken(true)} src={imageSource(data, mimeType)} />;
}

/**
 * `generated` is an absolute path under Codex's `generated_images`, read
 * through its own command; `local` is an absolute or `~/` path an agent's
 * reply named; otherwise `relative` is inside the workspace.
 */
export function InlineImage({ workspaceId, relative, alt, generated, local, editIn }: { workspaceId: string; relative: string; alt?: string; generated?: string; local?: string; editIn?: string }) {
  const openUrl = useStore((s) => s.openUrl);
  const [image, setImage] = useState<WorkspaceImage | null | undefined>(undefined);
  const [large, setLarge] = useState(false);
  const [about, setAbout] = useState(false);

  useEffect(() => {
    let cancelled = false;
    loadWorkspaceImage(workspaceId, relative, generated, local).then((result) => {
      if (!cancelled) setImage(result);
    });
    return () => {
      cancelled = true;
    };
  }, [workspaceId, relative, generated, local]);

  // Escape closes the opened image, the way every other overlay behaves. The
  // listener is only attached while it is open, so it cannot swallow Escape
  // from the composer or a menu.
  useEffect(() => {
    if (!large) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.stopPropagation();
      setLarge(false);
    };
    document.addEventListener("keydown", onKey, true);
    return () => document.removeEventListener("keydown", onKey, true);
  }, [large]);

  // A local path is a guess (a file name looked for in a folder the reply
  // named), so it shows nothing until it is known to be there.
  if (image === undefined) return local ? null : <span className="chip small muted">{t("loading {path}…", { path: relative })}</span>;
  if (image === null) return null;
  const src = `data:${image.mime};base64,${image.dataBase64}`;
  return (
    <>
      <figure className="inline-image">
        <span className="inline-image-frame">
          <button className="inline-image-button" onClick={() => setLarge(true)} title={t("Open larger")} type="button">
            <img alt={alt ?? relative} src={src} />
          </button>
          {/* The picture's details stay out of the way until asked for. */}
          <button aria-expanded={about} aria-label={t("About {path}", { path: relative })} className={`inline-image-about ${about ? "on" : ""}`} onClick={() => setAbout(!about)} title={t("About this picture")} type="button">
            ?
          </button>
        </span>
        <span className="inline-image-tools">
          {editIn && <BrushPicture image={image} relative={relative} sessionId={editIn} src={src} />}
          {editIn && <EditPicture absolutePath={image.absolutePath} relative={relative} sessionId={editIn} />}
        </span>
        {about && <figcaption className="small muted">
          <span className="mono" title={image.absolutePath}>{relative}</span> · {image.width}×{image.height} · {(image.bytes / 1024).toFixed(0)} KiB
          {image.credentials?.generator ? (
            <span title={t("Generator recorded in the file's Content Credentials (C2PA manifest), read as recorded and not signature-verified")}>
              {" "}· {image.credentials.generator}
              {image.credentials.generatorVersion ? ` ${image.credentials.generatorVersion}` : ""}
            </span>
          ) : null}
        </figcaption>}
      </figure>
      {large && (
        <div aria-modal="true" className="modal-backdrop" onClick={() => setLarge(false)} role="dialog">
          <div className="image-lightbox" onClick={(e) => e.stopPropagation()}>
            <img alt={alt ?? relative} src={src} />
            <div className="row wrap">
              <span className="mono small">{relative}</span>
              <span className="small muted">
                {image.width}×{image.height} · {image.mime}
                {image.credentials?.generator ? ` · ${t("Content Credentials: {generator}", { generator: `${image.credentials.generator}${image.credentials.generatorVersion ? ` ${image.credentials.generatorVersion}` : ""}${image.credentials.claimGenerator ? ` (${image.credentials.claimGenerator})` : ""}` })}` : ""}
              </span>
              <button className="button button-small" onClick={() => void openUrl(`file://${image.absolutePath}`)} type="button">
                {t("Open externally")}
              </button>
              <button className="button button-small" onClick={() => setLarge(false)} type="button">
                {t("Close")}
              </button>
            </div>
          </div>
        </div>
      )}
    </>
  );
}

const IMAGE_PATH = /(?:^|[\s"'`(\[])((?:[\w.@-]+\/)*[\w.@-]+\.(?:png|jpe?g|webp|gif))(?=$|[\s"'`)\],;:])/gi;

/** Workspace-relative image paths mentioned in a piece of text. */
export function imagePathsIn(text: string): string[] {
  const out = new Set<string>();
  for (const match of text.matchAll(IMAGE_PATH)) {
    const path = match[1];
    if (!path || path.startsWith("http://") || path.startsWith("https://") || path.startsWith("/")) continue;
    out.add(path.replace(/^\.\//, ""));
  }
  return [...out];
}
