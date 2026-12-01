/**
 * Files waiting to be sent with a prompt. Pictures show as square tiles: point
 * at one for its remove button and a magnifier, click it to see it whole.
 * Every other file is a chip with its name.
 */
import { useEffect, useState } from "react";
import { createPortal } from "react-dom";
import type { AttachmentSnapshot } from "@thingmaker/contracts";
import { t } from "../i18n";
import { api } from "../ipc";
import { DocumentWarnings } from "./DocumentWarnings";
import { imageSource } from "./InlineImage";
import { IconImage, IconSearch, IconX } from "./icons";

export function bytesLabel(n: number): string {
  return n < 1024 * 1024 ? `${(n / 1024).toFixed(0)} KiB` : `${(n / 1024 / 1024).toFixed(1)} MiB`;
}

/** Name, size and pixels, for the tile's tooltip and the preview's caption. */
export function attachmentDetails(file: AttachmentSnapshot): string {
  const pixels = file.width && file.height ? ` · ${file.width}×${file.height}` : "";
  return `${bytesLabel(file.bytes)}${pixels}`;
}

/** The stored picture as a `src`; null while it loads or when it cannot be shown (too large, gone). */
function useAttachmentImage(id: string): string | null {
  const [src, setSrc] = useState<string | null>(null);
  useEffect(() => {
    let cancelled = false;
    setSrc(null);
    api
      .attachmentPreview(id)
      .then((preview) => {
        if (!cancelled) setSrc(imageSource(preview.dataBase64, preview.mime));
      })
      .catch(() => {
        if (!cancelled) setSrc(null);
      });
    return () => {
      cancelled = true;
    };
  }, [id]);
  return src;
}

/** The picture whole, over everything; a click on it shows it at its own pixels. */
function AttachmentPreview({ file, src, onClose }: { file: AttachmentSnapshot; src: string; onClose: () => void }) {
  const [actualSize, setActualSize] = useState(false);

  // Escape closes it, the way every other overlay behaves; only while it is open.
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.stopPropagation();
      onClose();
    };
    document.addEventListener("keydown", onKey, true);
    return () => document.removeEventListener("keydown", onKey, true);
  }, [onClose]);

  return createPortal(
    <div aria-label={file.name} aria-modal="true" className="modal-backdrop" onClick={onClose} role="dialog">
      <div className={`image-lightbox${actualSize ? " image-lightbox-actual" : ""}`} onClick={(event) => event.stopPropagation()}>
        <div className="image-lightbox-scroll">
          <img alt={file.name} onClick={() => setActualSize((value) => !value)} src={src} />
        </div>
        <div className="row wrap">
          <span className="small">{file.name}</span>
          <span className="small muted">{attachmentDetails(file)}</span>
          <span className="small muted">{actualSize ? t("Actual size · click the picture to fit") : t("Click the picture to see it at actual size")}</span>
          <button autoFocus className="button button-small" onClick={onClose} type="button">
            {t("Close")}
          </button>
        </div>
      </div>
    </div>,
    document.body,
  );
}

/** A picture attached to the prompt, as a square tile. `warning` marks one the agent may not be able to see. */
export function AttachmentTile({ file, onRemove, warning }: { file: AttachmentSnapshot; onRemove: () => void; warning?: string | undefined }) {
  const src = useAttachmentImage(file.id);
  const [open, setOpen] = useState(false);
  const close = () => setOpen(false);

  return (
    <div className="attachment-tile" title={`${file.name} · ${attachmentDetails(file)}`}>
      {src ? (
        <button aria-label={t("Preview {name}", { name: file.name })} className="attachment-tile-open" onClick={() => setOpen(true)} type="button">
          <img alt="" draggable={false} src={src} />
          <span aria-hidden="true" className="attachment-tile-zoom">
            <span className="attachment-tile-zoom-badge">
              <IconSearch size={16} />
            </span>
          </span>
        </button>
      ) : (
        <span className="attachment-tile-open attachment-tile-placeholder">
          <IconImage size={20} />
          <span className="small">{file.name}</span>
        </span>
      )}
      {warning && (
        <span aria-label={warning} className="attachment-tile-warning" role="img" title={warning}>
          !
        </span>
      )}
      <button aria-label={t("remove attachment {name}", { name: file.name })} className="attachment-tile-remove" onClick={onRemove} type="button">
        <IconX size={12} />
      </button>
      {open && src && <AttachmentPreview file={file} onClose={close} src={src} />}
    </div>
  );
}

/** Tiles for the pictures. */
export function AttachmentTiles({ files, onRemove, warning }: { files: AttachmentSnapshot[]; onRemove: (id: string) => void; warning?: string | undefined }) {
  const images = files.filter((file) => file.kind === "image");
  if (images.length === 0) return null;
  return (
    <div className="attachment-tiles">
      {images.map((file) => (
        <AttachmentTile file={file} key={file.id} onRemove={() => onRemove(file.id)} warning={warning} />
      ))}
    </div>
  );
}

/** Tiles for the pictures, then a chip for every other file. */
export function AttachmentChips({ files, onRemove }: { files: AttachmentSnapshot[]; onRemove: (id: string) => void }) {
  const others = files.filter((file) => file.kind !== "image");
  if (files.length === 0) return null;
  return (
    <>
      <AttachmentTiles files={files} onRemove={onRemove} />
      {others.length > 0 && (
        <div className="attachment-strip">
          {others.map((file) => (
            <span className={`attachment-chip${file.kind === "document" ? " attachment-chip-document" : ""}`} key={file.id}>
              <span className="small">{file.name}</span>
              <DocumentWarnings attachment={file} />
              <button className="link small" aria-label={t("remove attachment {name}", { name: file.name })} type="button" onClick={() => onRemove(file.id)}>×</button>
            </span>
          ))}
        </div>
      )}
    </>
  );
}
