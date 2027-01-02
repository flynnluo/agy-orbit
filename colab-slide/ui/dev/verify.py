#!/usr/bin/env python3
"""Targeted verifications for the analysis report. Output: out/verify.json. Usage: python3 verify.py"""
import json, os, sys
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import capture as c

R = {}


def a_drawer_exit():
    p = c.load(420, 900, 1, "single")
    c.click(p, ".top-launch-btn"); p.pump(0.8)
    js = lambda: p.ev(f"""(()=>{{const d={c.FD}; const e=d.querySelector('.slide-drawer'); if(!e) return null;
      const cs=d.defaultView.getComputedStyle(e); return {{cls:e.className, op:cs.opacity, tf:cs.transform, anims:e.getAnimations().map(a=>(a.animationName||a.transitionProperty)+':'+a.playState)}}}})()""")
    R["drawer_open_steady"] = js()
    p.ev(f"{c.FD}.querySelector(\"[aria-label='Close drawer']\").click()")
    samples = []
    import time
    t0 = time.time()
    for t in (0.0, 0.04, 0.08, 0.12):
        p.pump(max(0, t0 + t - time.time()))
        samples.append({"t": t, "s": js()})
    R["drawer_exit_samples"] = samples
    # backdrop close (retest)
    c.click(p, ".top-launch-btn"); p.pump(0.8)
    r = p.ev(f"(()=>{{const b={c.FD}.querySelector('.drawer-backdrop'); if(!b) return 'no-backdrop'; b.click(); return 'clicked'}})()")
    p.pump(0.5)
    R["backdrop_close"] = {"click": r, "drawerGone": p.ev(f"!{c.FD}.querySelector('.slide-drawer')")}
    p.close()


def b_collapse():
    p = c.load(420, 900, 1, "single")
    js = f"""(()=>{{const d={c.FD}; const out={{}};
      const closed=[...d.querySelectorAll('.agy-collapse:not(.is-open)')];
      out.closedCount=closed.length;
      out.focusable=closed.reduce((n,cl)=>n+[...cl.querySelectorAll('button,textarea,input,select,a[href]')].filter(e=>!e.disabled&&e.tabIndex>=0&&!e.closest('[inert]')&&d.defaultView.getComputedStyle(e).visibility!=='hidden').length,0);
      const sc=d.querySelector('.session-card'); if(sc){{const r=sc.getBoundingClientRect(); const kids=[...sc.children].filter(k=>k.getBoundingClientRect().height>0); const last=kids[kids.length-1].getBoundingClientRect(); out.sessionCardGapBottom=Math.round((r.bottom-last.bottom)*10)/10; out.sessionCardH=Math.round(r.height); out.sessionCardPad=d.defaultView.getComputedStyle(sc).paddingBottom; out.sessionCardGap=d.defaultView.getComputedStyle(sc).rowGap;}}
      return out}})()"""
    R["collapse_closed"] = p.ev(js)
    # collapsed cell
    c.click(p, ".cell-gutter", nth=1); p.pump(0.6)
    R["collapse_after_cell_fold"] = p.ev(js)
    p.close()


def c_led_recalc():
    for sc in ("running", "split"):
        w = 1280
        p = load_idle = c.load(w, 800, 1, sc); p.pump(2.0)
        base = c.measure(p, f"idle-10s {sc} baseline", lambda: True, settle=10.0, sample_at=(1.0,))
        p.ev(f"[...{c.FD}.querySelectorAll('.agy-led,.agy-led::after')].forEach(e=>e.style.animationPlayState='paused'); (()=>{{const s={c.FD}.createElement('style'); s.textContent='.agy-led,.agy-led::after{{animation-play-state:paused !important}}'; {c.FD}.head.appendChild(s)}})()")
        p.pump(0.5)
        paused = c.measure(p, f"idle-10s {sc} LEDs paused", lambda: True, settle=10.0, sample_at=(1.0,))
        nled = p.ev(f"{c.FD}.querySelectorAll('.agy-led').length")
        R[f"led_recalc_{sc}"] = {"ledCount": nled, "baseline": {k: base[k] for k in ("layoutCount", "recalcStyleCount", "recalcStyleMs", "scriptMs", "taskMs", "domMutations")},
                                  "ledsPaused": {k: paused[k] for k in ("layoutCount", "recalcStyleCount", "recalcStyleMs", "scriptMs", "taskMs", "domMutations")}}
        p.close()


def d_collapse_jank():
    p = c.load(760, 800, 1, "queue"); p.pump(1.0)
    runs = []
    for i in range(6):
        r1 = c.measure(p, f"collapse#{i}", lambda: c.click(p, ".cell-gutter", nth=1), settle=0.6)
        r2 = c.measure(p, f"expand#{i}", lambda: c.click(p, ".cell-gutter", nth=1), settle=0.6)
        runs.append({"i": i, "collapse": {k: r1[k] for k in ("layoutCount", "framesOver20ms", "maxFrameMs")}, "expand": {k: r2[k] for k in ("layoutCount", "framesOver20ms", "maxFrameMs")}})
    R["collapse_jank"] = runs
    p.close()


if __name__ == "__main__":
    for fn in (a_drawer_exit, b_collapse, c_led_recalc, d_collapse_jank):
        try:
            fn(); print("done", fn.__name__, flush=True)
        except Exception as e:
            R[fn.__name__ + "_error"] = str(e)[:300]; print("ERR", fn.__name__, e, flush=True)
    with open(os.path.join(c.OUT, "verify.json"), "w") as f:
        json.dump(R, f, indent=2)
    print(json.dumps(R, indent=1)[:6000])
