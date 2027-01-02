/* Mock host for colab-slide. Answers ui/initialize, tools/call (ui_overview, ui_poll_events, ui_session_detail,
 * ui_action, public tools) from ColabFixtures. Never touches a real Colab account. */
(function () {
  const qs = new URLSearchParams(location.search);
  const scenarioName = qs.get("scenario") || "single";
  const theme = qs.get("theme") === "light" ? "light" : "dark";
  const now0 = Date.now();
  const sc = ColabFixtures.scenario(scenarioName, now0);
  const F = ColabFixtures;
  const frame = document.getElementById("app");
  let ov = sc.overview;

  // ---- event bus (mirrors Rust event_bus: monotonically increasing seq, cursor-based long poll) ----
  let seq = 0;
  const events = [];
  const waiters = [];
  function emit(type, payload) {
    events.push({ seq: ++seq, type, timestamp: Date.now(), payload });
    if (events.length > 500) events.shift();
    while (waiters.length) waiters.shift()();
  }
  function poll(cursor, waitMs) {
    const ready = () => events.filter((e) => e.seq > cursor);
    const reply = () => ({ cursor: seq, reset: false, events: ready(), serverTime: Date.now() });
    if (ready().length) return Promise.resolve(reply());
    return new Promise((resolve) => {
      let done = false;
      const fin = () => { if (done) return; done = true; resolve(reply()); };
      waiters.push(fin);
      setTimeout(fin, Math.min(waitMs || 10_000, 10_000));
    });
  }

  const notebooks = {};
  function nbFor(name) {
    if (!notebooks[name]) notebooks[name] = F.notebook(sc.nb || "ok");
    return notebooks[name];
  }
  const consoleBySession = {};
  function consoleFor(name) {
    if (!consoleBySession[name]) consoleBySession[name] = F.consoleItems(Date.now(), name, sc.console || "plain");
    return consoleBySession[name];
  }

  const ok = (payload) => ({ structuredContent: payload, content: [{ type: "text", text: "ok" }] });
  const fail = (msg) => ({ isError: true, structuredContent: { error: msg }, content: [{ type: "text", text: msg }] });
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  const setStatus = (name, status) => {
    ov = { ...ov, sessions: ov.sessions.map((s) => (s.name === name ? { ...s, status, running: status === "busy" ? "cell" : null } : s)) };
    const s = ov.sessions.find((x) => x.name === name);
    if (s) emit("session_updated", s);
  };

  async function runCell(args) {
    const { sessionName, cellId } = args;
    const runId = "cell-" + Date.now();
    const started = Date.now();
    const item = { id: sessionName + "-" + runId, runId, sessionName, origin: "sidebar", cellId, label: "cell " + cellId, code: args.code, startedAt: started, status: "running", outputs: [], savedImages: [] };
    consoleFor(sessionName).push(item);
    setStatus(sessionName, "busy");
    emit("console_item", item);
    const outputs = [];
    const epochs = 8;
    for (let i = 1; i <= epochs; i++) {
      await sleep(320);
      const out = { type: "stream", name: "stdout", text: `epoch ${i}/${epochs} loss=${(1.92 * Math.exp(-i / 3.2)).toFixed(4)}\n` };
      emit("console_output", { sessionName, runId, cellId, output: out });
      outputs.push(out);
    }
    const img = { type: "display_data", imageMime: "image/png", imageData: F.png("loss (live)") };
    emit("console_output", { sessionName, runId, cellId, output: img });
    const merged = [{ type: "stream", name: "stdout", text: outputs.map((o) => o.text).join("") }, img];
    const done = { ...item, status: "ok", exitCode: 0, endedAt: Date.now(), outputs: merged };
    Object.assign(item, done);
    emit("console_item", done);
    setStatus(sessionName, "idle");
    return { ok: true, runId, cellId, executionCount: 7, exitCode: 0, durationMs: Date.now() - started, outputs: merged };
  }

  function uiAction(args) {
    const a = args.action;
    switch (a) {
      case "notebook_open": return ok({ ok: true, location: "local", path: "", hash: "h0", mtimeMs: Date.now(), notebook: JSON.parse(JSON.stringify(nbFor(args.sessionName))) });
      case "notebook_save": return ok({ ok: true, location: args.location, path: args.path, hash: "h" + Date.now(), mtimeMs: Date.now() });
      case "files_op": {
        if (args.fileAction === "mkdir") {
          return ok({ ok: true, remotePath: args.remotePath || "content/new_folder" });
        }
        if (args.fileAction === "preview") {
          return ok({
            ok: true,
            remotePath: args.remotePath || "content/train.py",
            content: "import torch\n\ndef train(epochs: int = 10):\n    for epoch in range(epochs):\n        print(f'epoch {epoch + 1}/{epochs}')\n\nif __name__ == '__main__':\n    train()\n",
            truncated: false,
            size: 164,
          });
        }
        return ok({ ok: true, path: args.path || "content", items: F.files(args.path) });
      }
      case "notebook_run_cell": return runCell(args).then(ok);
      case "settings_update": ov = { ...ov, settings: { ...ov.settings, ...(args.patch || {}) } }; return ok({ settings: ov.settings });
      case "diagnostics_refresh": return sleep(700).then(() => ok(ov.diagnostics));
      case "clear_console": consoleBySession[args.sessionName] = []; return ok({ ok: true });
      case "web_watch_stop": return ok({ ok: true, webWatch: { ...(ov.webWatch || {}), status: "cancelled", active: false } });
      default: return ok({ ok: true, stopped: [], errors: [] });
    }
  }

  async function toolCall(name, args) {
    switch (name) {
      case "ui_overview": await sleep(60); return ok({ ...ov, serverTime: Date.now() });
      case "ui_poll_events": return ok(await poll(args.cursor || 0, args.waitMs));
      case "ui_session_detail": {
        const s = ov.sessions.find((x) => x.name === args.sessionName) || null;
        await sleep(40);
        return ok({ session: s, items: consoleFor(args.sessionName) });
      }
      case "ui_action": return uiAction(args);
      default: return ok({ ok: true });
    }
  }

  const hostContext = { theme, displayMode: "inline", styles: { variables: {} }, platform: "web" };
  const hostCapabilities = { serverTools: {}, message: {}, updateModelContext: {}, openLinks: {} };

  function send(msg) { frame.contentWindow.postMessage(msg, "*"); }
  window.addEventListener("message", async (ev) => {
    if (ev.source !== frame.contentWindow) return;
    const m = ev.data;
    if (!m || m.jsonrpc !== "2.0") return;
    if (m.method === "ui/initialize") {
      send({ jsonrpc: "2.0", id: m.id, result: { protocolVersion: "2026-01-26", hostInfo: { name: "mock-host", version: "0" }, hostCapabilities, hostContext } });
    } else if (m.method === "ui/notifications/initialized") {
      setTimeout(() => send({ jsonrpc: "2.0", method: "ui/notifications/tool-result", params: { structuredContent: { overview: ov }, content: [{ type: "text", text: "Colab Slide" }] } }), 30);
    } else if (m.method === "tools/call") {
      try {
        const res = await toolCall(m.params.name, m.params.arguments || {});
        send({ jsonrpc: "2.0", id: m.id, result: res });
      } catch (e) {
        send({ jsonrpc: "2.0", id: m.id, result: fail(String(e && e.message || e)) });
      }
    } else if (m.id !== undefined) {
      send({ jsonrpc: "2.0", id: m.id, result: {} });
    }
  });

  // ---- background "server activity" ----
  if (ov.sessions.length) {
    setInterval(() => {
      ov.sessions.forEach((s, i) => {
        if (!s.probe || !s.probe.ok) return;
        const busy = s.status === "busy";
        const util = Math.max(1, Math.min(99, Math.round((busy ? 88 : 10) + (Math.random() - 0.5) * 14)));
        const p = F.probe(Date.now(), util, { cpu: s.accelerator === "CPU", gpuName: s.probe.metrics.gpu && s.probe.metrics.gpu.name, vram: s.probe.metrics.gpu && s.probe.metrics.gpu.vramTotalMb, ram: s.probe.metrics.ram.totalMb, uptime: Math.round((Date.now() - now0) / 1000) });
        s.probe = p;
        emit("probe_updated", { sessionName: s.name, probe: p });
      });
    }, 10_000);
    setInterval(() => {
      const last = ov.ccuHistory[ov.ccuHistory.length - 1];
      const sample = { timestamp: Date.now(), balance: +(last.balance - 0.05).toFixed(2), rateHourly: last.rateHourly, assignmentsCount: ov.sessions.length };
      ov = { ...ov, ccuHistory: [...ov.ccuHistory, sample] };
      emit("overview_updated", { latestCcuSample: sample, serverTime: Date.now() });
    }, 15_000);
  }

  // Scenario "running": a cell is already streaming when the UI connects.
  if (sc.live) {
    let n = 2;
    const name = ov.sessions[0].name;
    const t = setInterval(() => {
      n++;
      const out = { type: "stream", name: "stdout", text: `epoch ${n}/40 loss=${(1.92 * Math.exp(-n / 9)).toFixed(4)}\n` };
      emit("console_output", { sessionName: name, runId: "run-live-1", cellId: "c2", output: out });
      if (n >= 40) clearInterval(t);
    }, 600);
  }

  window.__mock = { scenario: scenarioName, emit, get overview() { return ov; } };
  frame.src = "../../dist/app.html";
})();
