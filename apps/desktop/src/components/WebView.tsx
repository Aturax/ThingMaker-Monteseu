import { useEffect, useRef, useState } from "react";
import type { SessionHandle, WebAction, WebFrame } from "@thingmaker/contracts";
import { api } from "../ipc";
import { t } from "../i18n";

/** The desktops whose installer carries the web runtime. */
export function supportsWeb() {
  return /Windows|Win32|Win64|Macintosh|MacIntel/i.test(navigator.platform + " " + navigator.userAgent);
}

/** The scrollbar's width and the gap before it. */
const SCROLLBAR_ROOM = 14;

/**
 * A scrollbar for what scrolls in the middle of the page (a dialog, or the
 * page itself). The page is a picture, so this one is drawn here: dragging or
 * clicking it asks the page to scroll to that point.
 */
function PageScrollbar({ scroll, onScrollTo }: { scroll: WebFrame["scroll"]; onScrollTo: (fraction: number) => void }) {
  const track = useRef<HTMLDivElement>(null);
  const grab = useRef(0);
  const [dragging, setDragging] = useState<number | null>(null);
  if (!scroll || scroll.height <= scroll.view + 1) return <div aria-hidden="true" className="web-scrollbar" />;
  const thumb = Math.max(scroll.view / scroll.height, 0.06);
  const position = dragging ?? scroll.top / (scroll.height - scroll.view);
  const fractionAt = (clientY: number) => {
    const rect = track.current!.getBoundingClientRect();
    const room = rect.height * (1 - thumb);
    return room > 0 ? Math.min(Math.max((clientY - rect.top - grab.current) / room, 0), 1) : 0;
  };
  const move = (fraction: number) => { setDragging(fraction); onScrollTo(fraction); };
  return <div aria-label={t("Scroll the page")} aria-orientation="vertical" aria-valuemax={100} aria-valuemin={0} aria-valuenow={Math.round(position * 100)}
    className="web-scrollbar" ref={track} role="scrollbar"
    onLostPointerCapture={() => setDragging(null)}
    onPointerDown={event => {
      const rect = event.currentTarget.getBoundingClientRect();
      const top = rect.top + position * rect.height * (1 - thumb);
      const height = thumb * rect.height;
      // Dragging the thumb keeps it under the pointer; clicking the track centres it there.
      grab.current = event.clientY >= top && event.clientY <= top + height ? event.clientY - top : height / 2;
      event.currentTarget.setPointerCapture?.(event.pointerId);
      move(fractionAt(event.clientY));
    }}
    onPointerMove={event => { if (dragging !== null) move(fractionAt(event.clientY)); }}
    onPointerUp={() => setDragging(null)}>
    <div className="web-scrollbar-thumb" style={{ top: `${position * (1 - thumb) * 100}%`, height: `${thumb * 100}%` }} />
  </div>;
}

/** The page fills the panel: as wide as it is, and as tall as the window leaves room for. */
function usePageSize(node: HTMLElement | null, onSize: (width: number, height: number) => void) {
  const report = useRef(onSize);
  report.current = onSize;
  useEffect(() => {
    if (!node) return;
    let timer: ReturnType<typeof setTimeout>;
    const measure = () => {
      clearTimeout(timer);
      timer = setTimeout(() => {
        // The scrollbar beside the page keeps its column.
        const width = node.clientWidth - SCROLLBAR_ROOM;
        if (!width) return;
        // Room for the address bar above and the Options line below.
        const height = window.innerHeight - node.getBoundingClientRect().top - 96;
        report.current(width, height);
      }, 250);
    };
    const observer = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(measure);
    observer?.observe(node);
    window.addEventListener("resize", measure);
    measure();
    return () => { clearTimeout(timer); observer?.disconnect(); window.removeEventListener("resize", measure); };
  }, [node]);
}

type SignInState = NonNullable<WebFrame["signIns"]>;

/** Sign-ins every session's Web tab starts with: what is saved, importing more from a browser, and forgetting them. */
function SignIns({ state, request }: { state: SignInState | undefined; request: (action: WebAction) => Promise<boolean> }) {
  const [source, setSource] = useState("");
  const [sites, setSites] = useState("");
  const [busy, setBusy] = useState(false);
  const [confirming, setConfirming] = useState(false);
  if (!state) return <p className="small muted" role="status">{t("Connecting…")}</p>;
  if (!state.available) return <p className="small muted">{t("Saved sign-ins need Keychain access. Reopen the session and choose Allow.")}</p>;
  const chosen = state.sources.some((item) => item.id === source) ? source : state.sources[0]?.id ?? "";
  const run = async (action: WebAction) => {
    setBusy(true);
    try { await request(action); } finally { setBusy(false); }
  };
  return <div className="web-sign-ins">
    <strong>{t("Sign-ins")}</strong>
    <p className="small muted">{state.sites > 0
      ? t("Saved for {count} sites. Every session's Web tab starts signed in to them.", { count: state.sites })
      : t("Sign in to a site here once and every session's Web tab stays signed in.")}</p>
    {state.sources.length > 0 ? <>
      <label className="small" htmlFor="web-sign-in-source">{t("Import sign-ins from")}</label>
      <select className="select" id="web-sign-in-source" onChange={(event) => setSource(event.target.value)} value={chosen}>
        {state.sources.map((item) => <option key={item.id} value={item.id}>{item.label}</option>)}
      </select>
      <input aria-label={t("Only these sites")} onChange={(event) => setSites(event.target.value)} placeholder={t("Only these sites, like github.com notion.so (blank for all)")} value={sites} />
      <p className="small muted">{t("Agents using the Web tab can then act as you on those sites.")}</p>
      <button className="button small" disabled={busy || !chosen} onClick={() => void run({ kind: "importSignIns", source: chosen, sites })} type="button">
        {busy ? t("Importing… choose Allow if macOS asks") : t("Import sign-ins")}
      </button>
    </> : <p className="small muted">{t("No browser with sign-ins to import was found.")}</p>}
    {state.imported !== undefined && <p className="small" role="status">{t("Imported {count} cookies.", { count: state.imported })}</p>}
    {state.sites > 0 && (confirming ? <div className="web-sign-ins-confirm">
      <span className="small">{t("Forget every saved sign-in? The Web tab starts over.")}</span>
      <button className="button small" disabled={busy} onClick={() => { setConfirming(false); void run({ kind: "forgetSignIns" }); }} type="button">{t("Forget")}</button>
      <button className="button small" onClick={() => setConfirming(false)} type="button">{t("Cancel")}</button>
    </div> : <button className="button small" onClick={() => setConfirming(true)} type="button">{t("Forget saved sign-ins")}</button>)}
  </div>;
}

export function WebView({ handle, standalone = false }: { handle: SessionHandle; standalone?: boolean }) {
  const [frame, setFrame] = useState<WebFrame | null>(null);
  const [error, setError] = useState("");
  const [storeError, setStoreError] = useState("");
  const [code, setCode] = useState("");
  const [relay, setRelay] = useState("");
  const [tabs, setTabs] = useState<WebFrame["lentTabs"]>();
  const [url, setUrl] = useState("");
  const [editing, setEditing] = useState(false);
  const [signIns, setSignIns] = useState<SignInState>();
  const [root, setRoot] = useState<HTMLElement | null>(null);
  const alive = useRef(false);
  const pending = useRef(0);
  const sequence = useRef(0);
  const size = useRef({ width: 0, height: 0 });
  const latest = useRef<WebFrame | null>(null);
  latest.current = frame;
  // Scrolling adds up while a request is out, then goes as one: no wheel tick is lost.
  const wheel = useRef({ dy: 0, x: 0, y: 0 });
  const scrollTarget = useRef<number | null>(null);
  const scrolling = useRef(false);
  const [image, setImage] = useState<HTMLImageElement | null>(null);

  async function request(action: WebAction) {
    const id = ++sequence.current;
    pending.current++;
    try {
      const next = await api.webControl(handle, action);
      if (alive.current && id === sequence.current) {
        setFrame(next);
        if (next.pairingCode) { setCode(next.pairingCode); setRelay(next.relayAddress || ""); }
        if (next.lentTabs) setTabs(next.lentTabs);
        if (next.signIns) setSignIns(next.signIns);
        if (action.kind === "attachBrowse" || action.kind === "unshare") setTabs(undefined);
        if (next.chrome === "connected" || action.kind === "unshare") setCode("");
        if (action.kind !== "frame") setError("");
      }
      return true;
    } catch (cause) {
      if (alive.current && id === sequence.current) setError((cause as Error).message);
      return false;
    } finally { pending.current--; }
  }
  useEffect(() => {
    setCode(""); setTabs(undefined); setSignIns(undefined);
    size.current = { width: 0, height: 0 };
    let stopped = false;
    alive.current = true;
    let timer: ReturnType<typeof setTimeout>;
    async function refresh() {
      let ok = true;
      if (!document.hidden && !pending.current) ok = await request({ kind: "frame" });
      if (!stopped) timer = setTimeout(() => void refresh(), ok ? 700 : 5000);
    }
    void refresh();
    return () => { stopped = true; alive.current = false; clearTimeout(timer); };
  }, [handle.id, handle.attachmentGeneration]);

  const browsing = !!frame?.enabled && !frame.chrome;
  usePageSize(browsing ? root : null, (width, height) => {
    const wanted = { width: Math.round(width), height: Math.round(Math.max(height, 360)) };
    if (Math.abs(wanted.width - size.current.width) < 8 && Math.abs(wanted.height - size.current.height) < 8) return;
    size.current = wanted;
    void request({ kind: "viewport", ...wanted });
  });

  const pageWidth = frame?.width || 960;
  const pageHeight = frame?.height || 720;
  function point(event: { clientX: number; clientY: number; currentTarget: EventTarget | null }) {
    const rect = (event.currentTarget as HTMLElement).getBoundingClientRect();
    return { x: (event.clientX - rect.left) * pageWidth / rect.width, y: (event.clientY - rect.top) * pageHeight / rect.height };
  }
  async function flushScroll() {
    if (scrolling.current) return;
    scrolling.current = true;
    try {
      while (latest.current && (wheel.current.dy || scrollTarget.current !== null)) {
        const current = latest.current;
        let ok: boolean;
        if (scrollTarget.current !== null) {
          const fraction = scrollTarget.current;
          scrollTarget.current = null;
          ok = await request({ kind: "scrollTo", navigation: current.navigation, fraction });
        } else {
          const { dy, x, y } = wheel.current;
          wheel.current = { dy: 0, x, y };
          ok = await request({ kind: "scroll", revision: current.revision, navigation: current.navigation, x, y, dy });
        }
        if (!ok) { wheel.current.dy = 0; scrollTarget.current = null; }
      }
    } finally { scrolling.current = false; }
  }
  // A native listener, so the wheel scrolls the page and not the panel around it.
  useEffect(() => {
    if (!image) return;
    const onWheel = (event: WheelEvent) => {
      event.preventDefault();
      const unit = event.deltaMode === 1 ? 40 : event.deltaMode === 2 ? pageHeight : 1;
      wheel.current = { dy: wheel.current.dy + event.deltaY * unit, ...point(event) };
      void flushScroll();
    };
    image.addEventListener("wheel", onWheel, { passive: false });
    return () => image.removeEventListener("wheel", onWheel);
  });
  const shown = editing ? url : frame?.url || "";
  return <section className="office-web" ref={setRoot}>
    {error && <p role="alert">{t(error)}</p>}
    {storeError && <p role="alert">{storeError}</p>}
    {frame && <>
      {!frame.enabled ? <button className="button" onClick={() => void request({ kind: "enable" })}>{t("Allow web access for this local session")}</button> : <>
        {frame.chrome && <>
          <p role="status">{t(frame.chrome === "disconnected" ? "Chrome tab disconnected" : "An agent is controlling your Chrome tab.")}</p>
          {frame.url && <p className="small" dir="auto">{frame.url}</p>}
          <button className="button small" onClick={() => void request({kind:"unshare"})}>{t("Return to built-in browser")}</button>
        </>}
        {!frame.chrome && <form onSubmit={event => {
          event.preventDefault();
          const value = url.trim();
          if (!value) return;
          void request(/^https?:\/\//i.test(value) ? { kind: "open", url: value } : { kind: "search", query: value });
          setEditing(false);
          (event.currentTarget.elements.namedItem("address") as HTMLInputElement | null)?.blur();
        }}>
          <input aria-label={t("Search or enter a URL")} dir="auto" name="address" placeholder={frame.activity || t("Search or enter a URL")} value={shown}
            onBlur={() => { if (!url.trim() || url === frame.url) setEditing(false); }}
            onChange={event => { setEditing(true); setUrl(event.target.value); }}
            onFocus={event => { if (!editing) { setEditing(true); setUrl(frame.url || ""); } event.currentTarget.select(); }}
            onKeyDown={event => { if (event.key === "Escape") { setEditing(false); setUrl(""); event.currentTarget.blur(); } }}
            required />
          <button className="button small" type="submit">{t("Open")}</button>
        </form>}
        {!frame.chrome && !frame.image && <p className="small muted">{t("Waiting for a web page")}</p>}
        {frame.image && <div className="web-page"><img className="web-frame" src={"data:image/jpeg;base64," + frame.image} alt={t("Shared browser page")}
          ref={setImage}
          style={{ aspectRatio: `${pageWidth} / ${pageHeight}` }}
          tabIndex={0}
          onClick={event => { event.currentTarget.focus(); void request({ kind: "click", revision: frame.revision, navigation: frame.navigation, ...point(event) }); }}
          onPaste={event => { event.preventDefault(); void request({ kind: "text", revision: frame.revision, navigation: frame.navigation, text: event.clipboardData.getData("text") }); }}
          onKeyDown={event => {
            if (event.nativeEvent.isComposing || event.metaKey || event.ctrlKey || event.altKey) return;
            if (event.key === "Escape") { event.currentTarget.blur(); return; }
            if (event.key.length === 1) {
              event.preventDefault(); void request({ kind: "text", revision: frame.revision, navigation: frame.navigation, text: event.key });
            } else if (["Enter","Backspace","Delete","Tab","ArrowUp","ArrowDown","ArrowLeft","ArrowRight","Home","End","PageUp","PageDown"].includes(event.key)) {
              event.preventDefault(); void request({ kind: "key", revision: frame.revision, navigation: frame.navigation, key: (event.shiftKey ? "Shift+" : "") + event.key });
            }
          }} />
          <PageScrollbar onScrollTo={fraction => { scrollTarget.current = fraction; void flushScroll(); }} scroll={frame.scroll} />
        </div>}
        {!!frame.choices.length && <select aria-label={t("Page options")} value={frame.choices.find(item => item.selected)?.value} onChange={event => void request({ kind: "select", revision: frame.revision, navigation: frame.navigation, value: event.target.value })}>
          {frame.choices.map((item,i) => <option value={item.value} key={i}>{item.label}</option>)}
        </select>}
      </>}
      <details className="web-options" onToggle={event => { if (event.currentTarget.open && frame.enabled) void request({ kind: "signIns" }); }}>
        <summary>{t("Options")}</summary>
        {!standalone && frame.chrome !== "connected" && <div className="web-options-group">
          <button className="button small" disabled={!frame.storeUrl} onClick={() => {
            if (frame.storeUrl) void api.openExternal(frame.storeUrl).catch(e => setStoreError(String(e)));
          }}>{t("Add to Chrome")}</button>
          {!frame.storeUrl && <span className="small"> {t("Chrome Web Store listing pending")}</span>}
          {frame.enabled && <>
            <button className="button small" onClick={() => void request({kind:"pair"})}>{t("Pair OpenCode Browse")}</button>
            {code && <label>{t("In Browse options, open Advanced and connect with this address and code")} <span>{relay}</span> <input readOnly value={code} onFocus={e => e.target.select()} /></label>}
            <p className="small muted">{t("Click Browse on the Chrome tab you want to lend, then choose it here.")}</p>
            <button className="button small" onClick={() => void request({kind:"listBrowse"})}>{t("Show lent tabs")}</button>
            {tabs?.length === 0 && <p>{t("No lent tabs found.")}</p>}
            {tabs?.map(tab => <button className="button small" key={tab.key} onClick={() => void request({kind:"attachBrowse",key:tab.key,url:tab.url})}>{tab.title} · {tab.url}</button>)}
          </>}
        </div>}
        {frame.enabled && <SignIns request={request} state={signIns} />}
      </details>
    </>}
  </section>;
}

export function BrowserLauncher() {
  const [open, setOpen] = useState(false);
  const [handle, setHandle] = useState<SessionHandle | null>(null);
  const [error, setError] = useState("");
  useEffect(() => {
    if (!open) return;
    let disposed = false;
    let session: SessionHandle | undefined;
    const close = (h: SessionHandle) => { void api.webControl(h, { kind: "close" }).catch(() => {}); };
    void api.webBrowserOpen().then(h => {
      if (disposed) close(h);
      else { session = h; setHandle(h); }
    }).catch(e => { if (!disposed) setError(e.message); });
    return () => { disposed = true; if (session) close(session); };
  }, [open]);
  if (!supportsWeb()) return null;
  return <section>
    <button className="button" type="button" aria-expanded={open} onClick={() => { setHandle(null); setError(""); setOpen(!open); }}>
      {t(open ? "Close web browser" : "Open web browser")}
    </button>
    {open && (handle ? <WebView handle={handle} standalone /> : <p role="status">{error ? t(error) : t("Connecting…")}</p>)}
  </section>;
}
