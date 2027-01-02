#!/usr/bin/env python3
"""Capture screenshots + performance metrics of dist/app.html inside mock-host.html via raw CDP.

Prereqs (already running):
  python3 -m http.server 8765 --bind 127.0.0.1 --directory <colab-slide root>
  Google Chrome --headless=new --remote-debugging-port=9333 --user-data-dir=/tmp/cs-chrome

Usage: python3 capture.py [shots|perf|all]      (default: all)
Output: ./out/*.png, ./out/metrics.json
"""
import base64, json, os, sys, time, urllib.request
import websocket  # websocket-client

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.join(HERE, "out")
os.makedirs(OUT, exist_ok=True)
BASE = "http://127.0.0.1:8765/ui/dev/mock-host.html"
CDP = "http://127.0.0.1:9333"
SCENARIOS = ["empty", "single", "split", "running", "error", "webwatch", "queue"]
VIEWPORTS = [(420, 900, 2), (760, 800, 1), (1280, 800, 1)]

INJECT = r"""
window.__lt = [];
try { new PerformanceObserver(l => l.getEntries().forEach(e => window.__lt.push([Math.round(e.startTime), Math.round(e.duration)]))).observe({type: 'longtask', buffered: true}); } catch (e) {}
window.__mut = 0;
document.addEventListener('DOMContentLoaded', () => { try { new MutationObserver(m => { window.__mut += m.length; }).observe(document, {subtree: true, childList: true, attributes: true, characterData: true}); } catch (e) {} });
"""


class Page:
    def __init__(self, w, h, dsf):
        req = urllib.request.Request(CDP + "/json/new?about:blank", method="PUT")
        self.target = json.load(urllib.request.urlopen(req))
        self.ws = websocket.create_connection(self.target["webSocketDebuggerUrl"], max_size=None, timeout=60)
        self.id = 0
        self.errors = []
        self.send("Page.enable"); self.send("Runtime.enable"); self.send("Performance.enable")
        self.send("Emulation.setDeviceMetricsOverride", width=w, height=h, deviceScaleFactor=dsf, mobile=False)
        self.send("Emulation.setEmulatedMedia", features=[{"name": "prefers-color-scheme", "value": "dark"}])
        self.send("Page.addScriptToEvaluateOnNewDocument", source=INJECT)

    def send(self, method, **params):
        self.id += 1
        mid = self.id
        self.ws.send(json.dumps({"id": mid, "method": method, "params": params}))
        while True:
            msg = json.loads(self.ws.recv())
            if msg.get("id") == mid:
                if "error" in msg:
                    raise RuntimeError(f"{method}: {msg['error']}")
                return msg.get("result", {})
            self._event(msg)

    def _event(self, msg):
        m = msg.get("method")
        if m == "Runtime.exceptionThrown":
            d = msg["params"]["exceptionDetails"]
            self.errors.append("exception: " + (d.get("exception", {}).get("description") or d.get("text", "")))
        elif m == "Runtime.consoleAPICalled" and msg["params"]["type"] in ("error",):
            self.errors.append("console.error: " + " ".join(str(a.get("value", a.get("description", ""))) for a in msg["params"]["args"]))

    def pump(self, secs):
        end = time.time() + secs
        self.ws.settimeout(0.05)
        try:
            while time.time() < end:
                try:
                    self._event(json.loads(self.ws.recv()))
                except websocket.WebSocketTimeoutException:
                    pass
        finally:
            self.ws.settimeout(60)

    def ev(self, expr):
        r = self.send("Runtime.evaluate", expression=expr, returnByValue=True, awaitPromise=True)
        if "exceptionDetails" in r:
            raise RuntimeError(str(r["exceptionDetails"])[:400])
        return r["result"].get("value")

    def metrics(self):
        return {m["name"]: m["value"] for m in self.send("Performance.getMetrics")["metrics"]}

    def shot(self, name):
        data = self.send("Page.captureScreenshot", format="png")["data"]
        path = os.path.join(OUT, name + ".png")
        with open(path, "wb") as f:
            f.write(base64.b64decode(data))
        return path

    def close(self):
        try:
            self.ws.close()
            urllib.request.urlopen(CDP + "/json/close/" + self.target["id"]).read()
        except Exception:
            pass


FD = "document.getElementById('app').contentDocument"


def load(w, h, dsf, scenario):
    p = Page(w, h, dsf)
    p.send("Page.navigate", url=f"{BASE}?scenario={scenario}&theme=dark")
    t0 = time.time()
    while time.time() - t0 < 15:
        ready = p.ev(f"(()=>{{const d={FD}; if(!d) return false; if(d.documentElement.getAttribute('data-boot')!=='ready') return false; return !!(d.querySelector('.cell-head')||d.querySelector('.workspace-empty'));}})()")
        if ready:
            break
        p.pump(0.2)
    p.pump(1.2)
    return p


def click(p, sel, text=None, nth=0):
    js = f"""(()=>{{const d={FD}; let els=[...d.querySelectorAll({json.dumps(sel)})];
      if({json.dumps(text)}) els=els.filter(e=>e.textContent.trim().toLowerCase().startsWith({json.dumps((text or '').lower())}));
      const el=els[{nth}]; if(!el) return false; el.click(); return true;}})()"""
    return p.ev(js)


def anims(p):
    return p.ev(f"""(()=>{{const d={FD}; return [...d.getAnimations()].map(a=>{{
      const t=a.transitionProperty? 'transition:'+a.transitionProperty : (a.animationName? 'keyframes:'+a.animationName : 'other');
      const tg=a.effect&&a.effect.target; const c=tg&&tg.className&&tg.className.baseVal===undefined? String(tg.className).split(' ').slice(0,2).join('.') : (tg&&tg.tagName)||'';
      return t+' @'+c}})}})()""")


def measure(p, label, action, settle=0.5, sample_at=(0.03, 0.12)):
    """Run `action` (callable) and record metric deltas / long tasks / frame pacing / animations."""
    p.ev("window.__fr=[];window.__frStop=false;(()=>{let last=performance.now();const f=t=>{__fr.push(t-last);last=t;if(!window.__frStop)requestAnimationFrame(f)};requestAnimationFrame(f)})()")
    p.ev(f"window.__lt=[];{FD}.defaultView.__lt=[];{FD}.defaultView.__mut=0;")
    m0 = p.metrics()
    t0 = time.time()
    ok = action()
    seen = set()
    for s in sample_at:
        p.pump(max(0, t0 + s - time.time()))
        try:
            for a in anims(p):
                seen.add(a)
        except Exception:
            pass
    p.pump(max(0, t0 + settle - time.time()))
    m1 = p.metrics()
    lt = p.ev("window.__lt.concat(" + FD + ".defaultView.__lt)")
    mut = p.ev(f"{FD}.defaultView.__mut")
    fr = p.ev("window.__frStop=true;window.__fr.slice(2)")
    d = lambda k: round(m1.get(k, 0) - m0.get(k, 0), 4)
    return {
        "label": label, "ok": ok, "seconds": round(time.time() - t0, 2),
        "layoutCount": d("LayoutCount"), "recalcStyleCount": d("RecalcStyleCount"),
        "layoutMs": round(d("LayoutDuration") * 1000, 1), "recalcStyleMs": round(d("RecalcStyleDuration") * 1000, 1),
        "scriptMs": round(d("ScriptDuration") * 1000, 1), "taskMs": round(d("TaskDuration") * 1000, 1),
        "domMutations": mut, "longTasks": lt, "frames": len(fr),
        "framesOver20ms": sum(1 for x in fr if x > 20), "maxFrameMs": round(max(fr), 1) if fr else None,
        "animations": sorted(seen),
    }


def shots():
    for w, h, dsf in VIEWPORTS:
        for sc in SCENARIOS:
            p = load(w, h, dsf, sc)
            print("shot", sc, w, p.shot(f"{sc}-{w}").split("/")[-1], "errors:", len(p.errors), flush=True)
            if p.errors:
                with open(os.path.join(OUT, "console-errors.txt"), "a") as f:
                    f.write(f"[{sc}@{w}]\n" + "\n".join(p.errors) + "\n")
            if sc == "queue":
                click(p, ".top-launch-btn"); p.pump(0.7)
                p.shot(f"queue-drawer-launch-{w}")
            if sc == "single":
                for tab, name in (("Files", "files"), ("Log", "log")):
                    click(p, ".cs-tabs button", tab); p.pump(0.6)
                    p.shot(f"single-tab-{name}-{w}")
                click(p, ".cs-tabs button", "Notebook"); p.pump(0.4)
                click(p, ".ccu-pill"); p.pump(0.7); p.shot(f"single-drawer-usage-{w}")
                click(p, "[aria-label='Close drawer']"); p.pump(0.4)
                click(p, "[aria-label='Settings & Diagnostics']"); p.pump(0.7); p.shot(f"single-drawer-settings-{w}")
                click(p, "[aria-label='Close drawer']"); p.pump(0.4)
                click(p, ".top-launch-btn"); p.pump(0.7); p.shot(f"single-drawer-launch-{w}")
                click(p, "[aria-label='Close drawer']"); p.pump(0.4)
                click(p, ".cell-play-btn", nth=1); p.pump(1.4); p.shot(f"single-running-{w}")
            p.close()


def perf():
    res = {"idle": [], "interactions": []}
    for w, h, dsf in [(420, 900, 1), (1280, 800, 1)]:
        for sc in ["empty", "single", "running", "split"]:
            if sc == "split" and w < 880:
                continue
            p = load(w, h, dsf, sc)
            p.pump(3.0)
            r = measure(p, f"idle-10s {sc}@{w}", lambda: True, settle=10.0, sample_at=(1.0, 5.0))
            res["idle"].append(r)
            print("idle", sc, w, {k: r[k] for k in ("layoutCount", "recalcStyleCount", "scriptMs", "taskMs", "domMutations")}, flush=True)
            res["idle"][-1]["consoleErrors"] = p.errors[:5]
            p.close()
    for w, h, dsf, sc in [(420, 900, 1, "single"), (1280, 800, 1, "single"), (1280, 800, 1, "split"), (760, 800, 1, "queue")]:
        p = load(w, h, dsf, sc)
        p.pump(1.0)
        steps = [
            ("drawer-open launch", lambda: click(p, ".top-launch-btn"), 0.6),
            ("drawer-close (X)", lambda: click(p, "[aria-label='Close drawer']"), 0.5),
            ("drawer-open usage", lambda: click(p, ".ccu-pill"), 0.6),
            ("drawer-close (backdrop)", lambda: p.ev(f"{FD}.querySelector('.drawer-backdrop').click()"), 0.5),
            ("drawer-open settings", lambda: click(p, "[aria-label='Settings & Diagnostics']"), 0.6),
            ("drawer-close (Esc)", lambda: p.ev(f"{FD}.defaultView.dispatchEvent(new KeyboardEvent('keydown',{{key:'Escape'}}))"), 0.5),
            ("tab -> Files", lambda: click(p, ".cs-tabs button", "Files"), 0.5),
            ("tab -> Log", lambda: click(p, ".cs-tabs button", "Log"), 0.5),
            ("tab -> Notebook", lambda: click(p, ".cs-tabs button", "Notebook"), 0.5),
            ("cell collapse toggle", lambda: click(p, ".cell-gutter", nth=1), 0.5),
            ("cell expand toggle", lambda: click(p, ".cell-gutter", nth=1), 0.5),
            ("refresh click", lambda: click(p, "[aria-label='Refresh control plane']"), 1.6),
        ]
        if sc == "split":
            steps.append(("session switch chip#2", lambda: click(p, ".sess-chip", nth=1), 0.7))
            steps.append(("session switch chip#3", lambda: click(p, ".sess-chip", nth=2), 0.7))
        if sc in ("single", "split"):
            steps.append(("run cell (8 streamed epochs + plot)", lambda: click(p, ".cell-play-btn", nth=1), 4.2))
        for label, act, settle in steps:
            try:
                r = measure(p, f"{label} [{sc}@{w}]", act, settle=settle)
            except Exception as e:  # keep going
                r = {"label": f"{label} [{sc}@{w}]", "error": str(e)[:200]}
            res["interactions"].append(r)
            print("act", r.get("label"), "ok" if r.get("ok") else "MISS", {k: r.get(k) for k in ("layoutCount", "scriptMs", "framesOver20ms", "maxFrameMs")}, r.get("animations"), flush=True)
        res.setdefault("errors", {})[f"{sc}@{w}"] = p.errors[:10]
        p.close()
    return res


if __name__ == "__main__":
    mode = sys.argv[1] if len(sys.argv) > 1 else "all"
    if mode in ("shots", "all"):
        shots()
    if mode in ("perf", "all"):
        r = perf()
        with open(os.path.join(OUT, "metrics.json"), "w") as f:
            json.dump(r, f, indent=2)
        print("wrote metrics.json")
