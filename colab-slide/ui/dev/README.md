# colab-slide UI dev harness (mock MCP-Apps host)

Runs the real `../../dist/app.html` inside an iframe of a tiny host page that answers the MCP-Apps
JSON-RPC bridge (`ui/initialize`, `tools/call` for `ui_overview` / `ui_poll_events` / `ui_session_detail` /
`ui_action`) from fixtures. **It never talks to a real Colab account or the real `colab-slide mcp` backend.**
It tests whatever is currently in `dist/app.html`: rebuild the UI first to measure new code.

## Files

| File | Purpose |
| :--- | :--- |
| `mock-host.html` / `mock-host.js` | Host page, JSON-RPC responder, event bus (cursor long-poll), simulated probe / CCU / cell-run activity |
| `fixtures.js` | Scenario data (shapes mirror `ui/src/types.ts`) |
| `capture.py` | Headless-Chrome CDP driver: screenshots (`shots`), metrics (`perf`), or both (`all`) |
| `verify.py` | Targeted checks (drawer exit animation, Collapse focusability, LED style-recalc cost, jank repeat) |
| `out/` | Generated PNGs, `metrics.json`, `verify.json` (git-ignored) |

## URL

`mock-host.html?scenario=<name>&theme=dark|light`

Scenarios: `empty` (no runtime), `single` (T4, 4-cell notebook), `split` (3 sessions, A100 busy),
`running` (cell streaming live output), `error` (usage/diagnostics/probe/keep-alive failures, OOM traceback),
`webwatch` (active Web watch + orphan), `queue` (CLI queue, jobs, pending cleanup, profiles).

## Running

```bash
# 1. static server rooted at colab-slide/
python3 -m http.server 8765 --bind 127.0.0.1 --directory <repo>/colab-slide
# 2. headless Chrome with CDP
"/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" --headless=new \
  --remote-debugging-port=9333 --user-data-dir=/tmp/cs-chrome --no-first-run --hide-scrollbars about:blank
# 3. capture (needs `pip install websocket-client`)
python3 capture.py shots   # 3 viewports (420/760/1280) x 7 scenarios + drawers/tabs -> out/*.png
python3 capture.py perf    # idle-10s and interaction metrics -> out/metrics.json
python3 verify.py          # -> out/verify.json
```

Or open `http://127.0.0.1:8765/ui/dev/mock-host.html?scenario=single` in any browser.

## Notes / limitations

- Metrics come from headless Chrome (`Performance.getMetrics`, rAF pacing, `getAnimations()`); there is no real GPU
  compositing, so treat frame pacing as relative, not absolute.
- The host injects no `--color-*` CSS variables, so the `light-dark()` fallbacks in `00-tokens.css` are what render.
- `capture.py`'s `click()` returns `undefined` for `el.click()` calls done through `p.ev(...)`; a `MISS` flag on such steps
  is a script artefact, not a UI failure.
