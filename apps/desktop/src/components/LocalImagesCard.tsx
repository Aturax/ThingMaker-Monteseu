/**
 * Local Image Generation in the Providers panel: the image engine ThingMaker
 * installs in its own folder, the image models it offers, their downloads,
 * and a test picture. Apart from Local Models: neither needs Ollama, and
 * Ollama does not need it. Each installed model is a Local Models choice
 * (`@image/<id>`) for a session or a team's Local Artist.
 */
import { useCallback, useEffect, useRef, useState } from "react";
import type { LocalImageModel, LocalImageProgress, LocalImagesStatus, LocalImagesTry } from "@thingmaker/contracts";
import { api } from "../ipc";
import { useStore } from "../store";
import { bytes, fitLabel } from "../localModels";
import { InlineImage } from "./InlineImage";
import { ImageProgressBar } from "./ImageProgress";
import { ProviderLogo } from "./ProviderLogo";
import { t } from "../i18n";

/** The engine install this view started: its step and last log line, or why it failed. */
type Setup = { step: string; line?: string; error?: string };
type Download = { completed?: number; total?: number; error?: string };
type Trying = { prompt: string; busy: boolean; progress?: LocalImageProgress; result?: LocalImagesTry; error?: string };

/** The test picture's description. Kept in English: image models follow it best. */
const TRY_PROMPT = "A lighthouse on a cliff at sunset, watercolor";
/** How often to look again at an install or download this view did not start. */
const POLL_MS = 2000;

const errorText = (error: unknown) => String((error as { message?: string })?.message ?? error);

function percent(completed: number | undefined, total: number | undefined): number | null {
  return total && completed !== undefined ? Math.min(100, Math.round((completed / total) * 100)) : null;
}

export function LocalImagesCard() {
  const loadProviderModels = useStore((s) => s.loadProviderModels);
  const setView = useStore((s) => s.setView);
  const [status, setStatus] = useState<LocalImagesStatus | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [setup, setSetup] = useState<Setup | null>(null);
  const [downloads, setDownloads] = useState<Record<string, Download>>({});
  const [trying, setTrying] = useState<Record<string, Trying>>({});

  const refresh = useCallback(async () => {
    try {
      const next = await api.localImagesStatus();
      if (next) setStatus(next);
    } catch (error) {
      setProblem(errorText(error));
    }
  }, []);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  // Pickers list installed image models among Local Models.
  const changed = useCallback(async () => {
    await refresh();
    void loadProviderModels("local", true);
  }, [refresh, loadProviderModels]);

  // An install or a download started by an earlier view streams to that
  // view: this one looks again every couple of seconds until it ends.
  const elsewhere = Boolean(status && ((status.engine.installing && !setup) || status.models.some((model) => model.downloading && !downloads[model.id])));
  const wasElsewhere = useRef(false);
  useEffect(() => {
    if (wasElsewhere.current && !elsewhere) void loadProviderModels("local", true);
    wasElsewhere.current = elsewhere;
    if (!elsewhere) return;
    const timer = window.setInterval(() => void refresh(), POLL_MS);
    return () => window.clearInterval(timer);
  }, [elsewhere, refresh, loadProviderModels]);

  const install = async () => {
    setProblem(null);
    setSetup({ step: t("Starting…") });
    try {
      await api.localImagesInstall((event) => {
        if (event.kind === "step") setSetup((now) => ({ step: event.message, ...(now?.line ? { line: now.line } : {}) }));
        else if (event.kind === "log") setSetup((now) => ({ step: now?.step ?? "", line: event.line }));
        else if (event.kind === "failed") {
          setSetup({ step: "", error: event.message });
          void refresh();
        } else {
          setSetup(null);
          void (event.kind === "done" ? changed() : refresh());
        }
      });
    } catch (error) {
      setSetup({ step: "", error: errorText(error) });
    }
  };

  const cancelInstall = async () => {
    try {
      await api.localImagesInstallCancel();
      // An install this view started says so on its own channel.
      if (!setup) await refresh();
    } catch (error) {
      setProblem(errorText(error));
    }
  };

  const download = async (id: string) => {
    if (downloads[id] && !downloads[id].error) return;
    setDownloads((all) => ({ ...all, [id]: {} }));
    const forget = () =>
      setDownloads((all) => {
        const { [id]: _gone, ...rest } = all;
        return rest;
      });
    try {
      await api.localImagesPull(id, (event) => {
        if (event.kind === "progress") setDownloads((all) => ({ ...all, [id]: { completed: event.completed, total: event.total } }));
        else if (event.kind === "failed") {
          setDownloads((all) => ({ ...all, [id]: { error: event.message } }));
          void refresh();
        } else {
          forget();
          void (event.kind === "done" ? changed() : refresh());
        }
      });
    } catch (error) {
      setDownloads((all) => ({ ...all, [id]: { error: errorText(error) } }));
    }
  };

  const cancelDownload = async (id: string) => {
    try {
      await api.localImagesPullCancel(id);
      if (!downloads[id]) await refresh();
    } catch (error) {
      setProblem(errorText(error));
    }
  };

  const remove = async (model: LocalImageModel) => {
    const confirmed = await api.confirmDialog({
      title: t("Delete {model}?", { model: model.name }),
      message: t("Its files are deleted from this computer. Sessions and helpers that use it will need another model."),
      okLabel: t("Delete"),
      cancelLabel: t("Keep it"),
      warning: true,
    });
    if (!confirmed) return;
    try {
      await api.localImagesDelete(model.id);
      setTrying(({ [model.id]: _gone, ...rest }) => rest);
      await changed();
    } catch (error) {
      setProblem(errorText(error));
    }
  };

  const toggleTry = (id: string) =>
    setTrying((all) => {
      if (all[id]) {
        const { [id]: _gone, ...rest } = all;
        return rest;
      }
      return { ...all, [id]: { prompt: TRY_PROMPT, busy: false } };
    });

  const generate = async (id: string) => {
    const prompt = trying[id]?.prompt.trim();
    if (!prompt || trying[id]?.busy) return;
    setTrying((all) => ({ ...all, [id]: { prompt: all[id]?.prompt ?? prompt, busy: true } }));
    try {
      const result = await api.localImagesTry(id, prompt, (progress) => setTrying((all) => (all[id]?.busy ? { ...all, [id]: { ...all[id], progress } } : all)));
      setTrying((all) => ({ ...all, [id]: { prompt: all[id]?.prompt ?? prompt, busy: false, result } }));
    } catch (error) {
      setTrying((all) => ({ ...all, [id]: { prompt: all[id]?.prompt ?? prompt, busy: false, error: errorText(error) } }));
    }
  };

  const supported = status?.supported ?? true;
  const engine = status?.engine;
  const installing = setup ? !setup.error : Boolean(engine?.installing);
  const installedModels = status?.models.filter((model) => model.installed).length ?? 0;
  const state = !status
    ? problem
      ? { tone: "warn", text: t("Not checked yet") }
      : { tone: "", text: t("Checking…") }
    : !supported
      ? { tone: "off", text: t("Not available here") }
      : installing
        ? { tone: "busy", text: t("Installing…") }
        : !engine?.installed
          ? { tone: "off", text: t("Not installed") }
          : installedModels === 0
            ? { tone: "warn", text: t("No models yet") }
            : { tone: "ok", text: t("Ready") };

  return (
    <li className="provider-row local-models">
      <details className="local-foldout">
        <summary className="provider-row-main">
          <ProviderLogo provider="local" size={38} />
          <div className="provider-who">
            <div className="provider-name-line">
              <strong>{t("Local Image Generation")}</strong>
              <span className={`provider-status ${state.tone}`}>
                <i />
                {state.text}
              </span>
              <span className="chip small chip-private">{t("free · private")}</span>
            </div>
            <div className="provider-sub">
              <span>{t("Makes pictures on this computer, free and private. Nothing is sent anywhere.")}</span>
            </div>
          </div>
          <span aria-hidden="true" className="local-foldout-arrow">›</span>
        </summary>
        <div className="local-foldout-content">
          {problem && <p className="small local-warn">{problem}</p>}
          {status && !status.supported && <p className="small muted local-line">{status.problem ?? t("This computer cannot run image models.")}</p>}

          {status?.supported && engine && (
            <div className="local-body">
              {!engine.installed || installing ? (
                <div className="local-get">
                  <div className="local-get-text">
                    <strong>{t("Install the image engine")}</strong>
                    <span className="small muted">{t("MFLUX, in its own Python environment inside ThingMaker's folder. About 1 GB; nothing else on this Mac changes.")}</span>
                    {installing && (
                      <>
                        <span className="small">{setup?.step || t("Installing…")}</span>
                        <span className="local-progress">
                          <span className="local-progress-busy" />
                        </span>
                        {setup?.line && <span className="small muted mono local-log">{setup.line}</span>}
                      </>
                    )}
                    {setup?.error && <span className="small local-warn">{setup.error}</span>}
                  </div>
                  {installing ? (
                    <button className="button button-small" onClick={() => void cancelInstall()} type="button">
                      {t("Cancel")}
                    </button>
                  ) : (
                    <button className="button button-primary button-small" onClick={() => void install()} type="button">
                      {setup?.error ? t("Try again") : t("Install")}
                    </button>
                  )}
                </div>
              ) : (
                <p className="small muted local-line">{engine.version ? t("The image engine is ready · MFLUX {version}", { version: engine.version }) : t("The image engine is ready")}</p>
              )}

              <div className="local-section">
                <span className="local-cap">{status.freeBytes ? t("Image models · {size} free here", { size: bytes(status.freeBytes) }) : t("Image models")}</span>
                {!engine.installed && <p className="small muted local-line">{t("Install the engine first, then download a model.")}</p>}
                {status.models.map((model) => {
                  const own = downloads[model.id];
                  const downloading = own ? !own.error : model.downloading;
                  const progress = own ? percent(own.completed, own.total) : percent(model.partialBytes, model.sizeBytes);
                  const test = trying[model.id];
                  return (
                    <div className="local-image" key={model.id}>
                      <div className="local-get">
                        <div className="local-get-text">
                          <strong>{model.name}</strong>
                          <span className="small muted">
                            {model.purpose} · {model.installed ? bytes(model.sizeBytes) : t("about {size}", { size: bytes(model.sizeBytes) })} · {model.license}
                          </span>
                          {(!model.commercial || model.references) && (
                            <span className="row wrap">
                              {!model.commercial && (
                                <span className="chip small chip-warn" title={t("Its license does not allow commercial use of the pictures.")}>
                                  {t("Non-commercial")}
                                </span>
                              )}
                              {model.references && <span className="small muted">{t("Takes reference images")}</span>}
                            </span>
                          )}
                          {downloading && (
                            <span className="local-progress">
                              <span style={{ width: `${progress ?? 4}%` }} />
                            </span>
                          )}
                          {own?.error && <span className="small local-warn">{own.error}</span>}
                        </div>
                        {!model.installed && fitLabel(model.fit) && <span className={`local-fit local-fit-${model.fit}`}>{model.fit === "too_big" ? t("Too big here") : fitLabel(model.fit)}</span>}
                        {model.installed ? (
                          <span className="row">
                            <button aria-expanded={Boolean(test)} className="button button-small" disabled={test?.busy} onClick={() => toggleTry(model.id)} type="button">
                              {t("Try it")}
                            </button>
                            <button className="button button-small" disabled={test?.busy} onClick={() => void remove(model)} type="button">
                              {t("Delete")}
                            </button>
                          </span>
                        ) : downloading ? (
                          <button className="button button-small" onClick={() => void cancelDownload(model.id)} type="button">
                            {progress !== null ? `${progress}% · ${t("Cancel")}` : t("Cancel")}
                          </button>
                        ) : (
                          <button className="button button-primary button-small" disabled={!engine.installed || installing || model.fit === "too_big"} onClick={() => void download(model.id)} type="button">
                            {model.partialBytes > 0 ? t("Resume") : t("Download")}
                          </button>
                        )}
                      </div>
                      {model.installed && test && (
                        <div className="local-try">
                          <form
                            className="local-other"
                            onSubmit={(event) => {
                              event.preventDefault();
                              void generate(model.id);
                            }}
                          >
                            <input
                              aria-label={t("What to draw with {model}", { model: model.name })}
                              className="input"
                              disabled={test.busy}
                              onChange={(event) => setTrying((all) => ({ ...all, [model.id]: { ...test, prompt: event.target.value } }))}
                              value={test.prompt}
                            />
                            <button className="button button-primary button-small" disabled={test.busy || !test.prompt.trim()} type="submit">
                              {t("Generate")}
                            </button>
                          </form>
                          {test.busy && (test.progress ? <ImageProgressBar progress={test.progress} /> : <p className="small muted local-line">{t("Making the picture… (this takes about a minute)")}</p>)}
                          {test.error && <p className="small local-warn">{test.error}</p>}
                          {test.result && (
                            <>
                              <InlineImage alt={test.prompt} local={test.result.path} relative={test.result.path.split(/[\\/]/).pop() ?? test.result.path} workspaceId="" />
                              <span className="small muted">{t("{seconds} s · {width}×{height}", { seconds: Math.round(test.result.seconds), width: test.result.width, height: test.result.height })}</span>
                            </>
                          )}
                        </div>
                      )}
                    </div>
                  );
                })}
                {installedModels > 0 && (
                  <div className="local-get">
                    <div className="local-get-text">
                      <span className="small">{t("Add a Local Artist to a team: Teams → Add a helper → Local Artist.")}</span>
                      <span className="small muted">{t("Or start a session on one: in the model menu, pick Local Models, then Image.")}</span>
                      <span className="small muted">{t("Claude Code and Codex sessions can also make pictures themselves with the Local images connection. It is on by default; leave it out of a session under Skills and connections.")}</span>
                    </div>
                    <button className="button button-small" onClick={() => setView({ kind: "teams" })} type="button">
                      {t("Open Teams")}
                    </button>
                  </div>
                )}
                <span className="small muted">{t("The list is part of ThingMaker; nothing is looked up online. A session saves its pictures in {folder}.", { folder: status.outputDir })}</span>
              </div>
            </div>
          )}
        </div>
      </details>
    </li>
  );
}
