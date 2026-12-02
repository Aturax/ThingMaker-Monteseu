/**
 * Painting over a picture to say where an edit goes. The brush draws in
 * bright pink on a copy; "Use" attaches the original and the painted copy,
 * in that order, to the next message. The image agent reads the pair as a
 * painted edit: the model sees the paint, and its result is put back inside
 * the painted area only (see `images::painted` in the supervisor).
 */
import { useEffect, useRef, useState, type PointerEvent as ReactPointerEvent } from "react";
import { t } from "../i18n";
import { api } from "../ipc";
import { useStore } from "../store";

/** The brush colour: strong enough that the painted area stands out from any picture. */
export const PAINT = "rgba(255, 31, 180, 0.8)";

type Stroke = { size: number; points: Array<[number, number]> };

function draw(canvas: HTMLCanvasElement, image: HTMLImageElement, strokes: Stroke[]) {
  const context = canvas.getContext("2d");
  if (!context) return;
  context.clearRect(0, 0, canvas.width, canvas.height);
  context.drawImage(image, 0, 0, canvas.width, canvas.height);
  context.strokeStyle = PAINT;
  context.fillStyle = PAINT;
  context.lineCap = "round";
  context.lineJoin = "round";
  for (const stroke of strokes) {
    const [first, ...rest] = stroke.points;
    if (!first) continue;
    context.lineWidth = stroke.size;
    if (rest.length === 0) {
      context.beginPath();
      context.arc(first[0], first[1], stroke.size / 2, 0, Math.PI * 2);
      context.fill();
      continue;
    }
    context.beginPath();
    context.moveTo(first[0], first[1]);
    for (const [x, y] of rest) context.lineTo(x, y);
    context.stroke();
  }
}

export function PaintPicture({ src, width, height, absolutePath, relative, sessionId, onClose }: { src: string; width: number; height: number; absolutePath: string; relative: string; sessionId: string; onClose: () => void }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const image = useRef<HTMLImageElement | null>(null);
  const [strokes, setStrokes] = useState<Stroke[]>([]);
  const painting = useRef(false);
  const [size, setSize] = useState(Math.round(Math.max(width, height) / 16));
  const [busy, setBusy] = useState(false);
  const [cursor, setCursor] = useState<{ x: number; y: number; diameter: number } | null>(null);
  const addAttachments = useStore((s) => s.addAttachments);
  const focusComposer = useStore((s) => s.focusComposer);
  const setError = useStore((s) => s.setError);

  useEffect(() => {
    const picture = new Image();
    picture.onload = () => {
      image.current = picture;
      if (canvas.current) draw(canvas.current, picture, strokes);
    };
    picture.src = src;
    // Loaded once; strokes are drawn by the effect below.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [src]);
  useEffect(() => {
    if (canvas.current && image.current) draw(canvas.current, image.current, strokes);
  }, [strokes]);
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.stopPropagation();
      onClose();
    };
    document.addEventListener("keydown", onKey, true);
    return () => document.removeEventListener("keydown", onKey, true);
  }, [onClose]);

  /** A pointer's place in the picture's own pixels. */
  const at = (event: ReactPointerEvent<HTMLCanvasElement>): [number, number] => {
    const box = event.currentTarget.getBoundingClientRect();
    const x = box.width ? ((event.clientX - box.left) / box.width) * width : 0;
    const y = box.height ? ((event.clientY - box.top) / box.height) * height : 0;
    return [Math.round(x), Math.round(y)];
  };
  // The pointer is read at once: React clears the event's target after the
  // handler, before a state update's function runs.
  const down = (event: ReactPointerEvent<HTMLCanvasElement>) => {
    painting.current = true;
    event.currentTarget.setPointerCapture?.(event.pointerId);
    const point = at(event);
    setStrokes((all) => [...all, { size, points: [point] }]);
  };
  const move = (event: ReactPointerEvent<HTMLCanvasElement>) => {
    setCursor(follow(event));
    if (!painting.current) return;
    const point = at(event);
    setStrokes((all) => {
      const last = all.at(-1);
      return last ? [...all.slice(0, -1), { ...last, points: [...last.points, point] }] : all;
    });
  };
  const up = () => {
    painting.current = false;
  };
  const leave = () => {
    painting.current = false;
    setCursor(null);
  };
  /** Where the brush circle goes, and how big it is on screen. */
  const follow = (event: ReactPointerEvent<HTMLCanvasElement>) => {
    const box = event.currentTarget.getBoundingClientRect();
    const parent = event.currentTarget.parentElement?.getBoundingClientRect();
    return { x: event.clientX - (parent?.left ?? 0), y: event.clientY - (parent?.top ?? 0), diameter: box.width ? (size * box.width) / width : size };
  };

  const use = async () => {
    const painted = canvas.current?.toDataURL("image/png");
    if (!painted) return;
    setBusy(true);
    try {
      const name = relative.split("/").pop()?.replace(/\.[^.]+$/, "") ?? "picture";
      // The original first, then the painted copy: the order the agent reads them in.
      const original = await api.attachmentAddPaths([absolutePath]);
      const copy = await api.attachmentAddBytes(`${name}-painted.png`, painted.slice(painted.indexOf(",") + 1));
      addAttachments(sessionId, [...original, copy]);
      focusComposer();
      onClose();
    } catch (error) {
      setError(String((error as { message?: string })?.message ?? error));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div aria-modal="true" className="modal-backdrop" onClick={onClose} role="dialog" aria-label={t("Paint where to change {path}", { path: relative })}>
      <div className="paint-picture" onClick={(event) => event.stopPropagation()}>
        <p className="small muted">{t("Paint over the part to change, then say what to put there in your next message. The rest of the picture stays as it is.")}</p>
        <div className="paint-stage">
          <canvas
            aria-label={t("Picture to paint on")}
            className="paint-canvas"
            height={height}
            onPointerCancel={leave}
            onPointerDown={down}
            onPointerLeave={leave}
            onPointerMove={move}
            onPointerUp={up}
            ref={canvas}
            width={width}
          />
          {/* The brush as big as it paints, under the pointer. */}
          {cursor && <span aria-hidden="true" className="paint-cursor" style={{ left: cursor.x, top: cursor.y, width: cursor.diameter, height: cursor.diameter }} />}
        </div>
        <div className="row wrap">
          <label className="small">
            {t("Brush")}{" "}
            <input aria-label={t("Brush size")} max={Math.round(Math.max(width, height) / 4)} min={4} onChange={(event) => setSize(Number(event.target.value))} type="range" value={size} />
          </label>
          <button className="button button-small" disabled={strokes.length === 0} onClick={() => setStrokes((all) => all.slice(0, -1))} type="button">
            {t("Undo")}
          </button>
          <button className="button button-small" disabled={strokes.length === 0} onClick={() => setStrokes([])} type="button">
            {t("Clear")}
          </button>
          <span className="composer-spacer" />
          <button className="button button-small" onClick={onClose} type="button">
            {t("Cancel")}
          </button>
          <button className="button button-primary button-small" disabled={strokes.length === 0 || busy} onClick={() => void use()} type="button">
            {t("Use the painted area")}
          </button>
        </div>
      </div>
    </div>
  );
}
