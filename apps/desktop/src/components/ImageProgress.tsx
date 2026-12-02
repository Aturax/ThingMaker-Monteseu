/**
 * A local image model's progress, drawn as a bar: in the transcript, a
 * picture's tool call carries it in `_meta` (see `LOCAL_IMAGE_PROGRESS_META`),
 * and the Providers card's test picture streams it. Loading the model cannot
 * be measured, so the bar moves without a share until the first step.
 */
import { LOCAL_IMAGE_PROGRESS_META, imageProgressFraction, type LocalImageProgress, type ToolPatch } from "@thingmaker/contracts";
import { t } from "../i18n";

/** The progress a tool call carries, when it is a picture being made. */
export function imageProgressOf(patch: ToolPatch | null | undefined): LocalImageProgress | null {
  const meta = patch?.meta;
  if (!meta || typeof meta !== "object") return null;
  const progress = (meta as Record<string, unknown>)[LOCAL_IMAGE_PROGRESS_META];
  return progress && typeof progress === "object" && typeof (progress as LocalImageProgress).stage === "string" ? (progress as LocalImageProgress) : null;
}

/** "Picture 1 of 2 · Step 3 of 9 · about 20 s left". */
export function imageProgressLabel(progress: LocalImageProgress): string {
  const parts: string[] = [];
  if (progress.pictures > 1 && progress.stage !== "waiting" && progress.stage !== "done") {
    parts.push(t("Picture {n} of {total}", { n: progress.picture, total: progress.pictures }));
  }
  switch (progress.stage) {
    case "waiting":
      parts.push(t("Waiting for another picture to finish"));
      break;
    case "loading":
      parts.push(progress.model ? t("Loading {model}", { model: progress.model }) : t("Loading the model"));
      break;
    case "drawing":
      if (progress.steps > 0) {
        // The step being drawn: `step` counts the ones finished.
        parts.push(t("Step {n} of {total}", { n: Math.min(progress.step + 1, progress.steps), total: progress.steps }));
        if (progress.secondsLeft != null) parts.push(t("about {seconds} s left", { seconds: progress.secondsLeft }));
      } else parts.push(t("Drawing"));
      break;
    case "saving":
      parts.push(t("Saving"));
      break;
    case "done":
      parts.push(t("Made in {seconds} s", { seconds: progress.seconds }));
      break;
    case "failed":
      parts.push(t("Stopped"));
      break;
  }
  return parts.join(" · ");
}

export function ImageProgressBar({ progress }: { progress: LocalImageProgress }) {
  const fraction = imageProgressFraction(progress);
  const label = imageProgressLabel(progress);
  return (
    <span className="image-progress-bar">
      <span
        aria-label={label}
        aria-valuemax={100}
        aria-valuemin={0}
        {...(fraction === null ? {} : { "aria-valuenow": Math.round(fraction * 100) })}
        className="local-progress"
        role="progressbar"
      >
        {fraction === null ? <span className="local-progress-busy" /> : <span style={{ width: `${Math.max(2, Math.round(fraction * 100))}%` }} />}
      </span>
      <span className="small muted">{label}</span>
    </span>
  );
}

/**
 * A picture's tool call in the transcript: what is being made, and how far
 * it has come. One still "in progress" after its turn ended (`live` false)
 * was cut short: the image agent stopped before it could say so.
 */
export function ImageProgressCard({ patch, progress, live = true }: { patch: ToolPatch; progress: LocalImageProgress; live?: boolean }) {
  const settled = patch.status === "completed" || patch.status === "failed";
  const failed = patch.status === "failed" || progress.stage === "failed" || (!live && !settled && progress.stage !== "done");
  const done = !failed && (patch.status === "completed" || progress.stage === "done");
  const content = Array.isArray(patch.content) ? (patch.content as Array<{ content?: { text?: unknown } }>) : [];
  const said = content.map((entry) => entry.content?.text).find((text): text is string => typeof text === "string");
  const size = progress.width && progress.height ? `${progress.width}×${progress.height}` : null;
  const facts = [progress.model, size].filter(Boolean).join(" · ");
  const seeds = progress.seeds?.length ? (progress.seeds.length === 1 ? t("seed {seed}", { seed: progress.seeds[0]! }) : t("seeds {seeds}", { seeds: progress.seeds.join(", ") })) : null;
  if (done) {
    return (
      <div className="image-progress image-progress-done small muted" role="status">
        {progress.pictures > 1 ? t("{count} pictures made in {seconds} s", { count: progress.pictures, seconds: progress.seconds }) : t("Picture made in {seconds} s", { seconds: progress.seconds })}
        {facts && ` · ${facts}`}
        {seeds && ` · ${seeds}`}
      </div>
    );
  }
  return (
    <section aria-label={t("Making a picture")} className={`image-progress ${failed ? "image-progress-failed" : ""}`}>
      <div className="image-progress-head">
        {!failed && <span aria-hidden="true" className="spinner spinner-xs" />}
        <strong>{progress.pictures > 1 ? t("Making {count} pictures", { count: progress.pictures }) : t("Making a picture")}</strong>
        {facts && <span className="small muted">{facts}</span>}
      </div>
      {failed ? <p className="small local-warn">{said && said !== "Stopped" ? said : t("Stopped before the picture was finished.")}</p> : <ImageProgressBar progress={progress} />}
    </section>
  );
}
