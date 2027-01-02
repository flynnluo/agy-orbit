// Fixture builders for the colab-slide mock host. Pure data, no network. All timestamps are relative to "now"
// so countdowns / ages render realistically. Shapes mirror ui/src/types.ts.
/* eslint-disable */
(function (root) {
  const MIN = 60_000;

  function png(label) {
    // Small synthetic "plot" rendered on a canvas, returned as base64 PNG (no data: prefix).
    const c = document.createElement("canvas");
    c.width = 480;
    c.height = 240;
    const g = c.getContext("2d");
    g.fillStyle = "#ffffff";
    g.fillRect(0, 0, 480, 240);
    g.strokeStyle = "#d0d5dd";
    for (let i = 0; i <= 8; i++) {
      g.beginPath(); g.moveTo(40 + i * 50, 20); g.lineTo(40 + i * 50, 210); g.stroke();
    }
    g.strokeStyle = "#2563eb"; g.lineWidth = 2; g.beginPath();
    for (let i = 0; i <= 80; i++) {
      const x = 40 + i * 5, y = 200 - (170 * (1 - Math.exp(-i / 22)) + 6 * Math.sin(i / 3));
      i ? g.lineTo(x, y) : g.moveTo(x, y);
    }
    g.stroke();
    g.fillStyle = "#344054"; g.font = "13px sans-serif"; g.fillText(label || "training loss", 44, 16);
    return c.toDataURL("image/png").split(",")[1];
  }

  function probe(now, util, opts = {}) {
    if (opts.fail) {
      return { ok: false, source: "ssh", sampledAt: now - 20_000, error: "SSH probe timed out (429 rate limit)", sshErrorKind: "rate_limit", sshWarning: "Falling back to Kernel probe" };
    }
    return {
      ok: true, source: opts.source || "ssh", sampledAt: now - 6_000,
      metrics: {
        gpu: opts.cpu ? null : { name: opts.gpuName || "Tesla T4", vramUsedMb: 4120 + util * 40, vramTotalMb: opts.vram || 15360, utilPct: util, tempC: 48 + Math.round(util / 6) },
        tpu: null, cpu: { cores: 2 },
        ram: { usedMb: 5200, totalMb: opts.ram || 12900 },
        disk: { path: "/content", usedGb: 31.4, totalGb: 112.6, freeGb: 81.2 },
        loadAvg: [1.24, 0.93, 0.71], uptimeSec: 5400 + (opts.uptime || 0), driveMounted: true, pythonVersion: "3.12.4",
      },
    };
  }

  function keepAlive(now, on, extra = {}) {
    return Object.assign({
      enabled: on, mode: "ssh", intervalMin: 5, maxHours: 6, stopOnExpire: true,
      enabledAt: now - 42 * MIN, expiresAt: now + 5 * 3_600_000, lastPingAt: now - 90_000, nextPingAt: now + 210_000,
      consecutiveFailures: 0, lastResult: "ok",
    }, extra);
  }

  function session(now, name, hw, o = {}) {
    return {
      name, endpoint: o.endpoint || "m-s-" + name.replace(/\W/g, "").slice(0, 10) + "-x1",
      variant: hw === "CPU" ? "DEFAULT" : "GPU", accelerator: hw, hardwareLabel: hw,
      machineShape: o.hm ? "HIGH_MEM" : "STANDARD", shapeLabel: o.hm ? "High-RAM" : "Standard",
      status: o.status || "idle", running: o.status === "busy" ? "cell c2" : null, activeRunId: o.status === "busy" ? "run-live-1" : null,
      kernelId: "k-" + name, sessionId: "s-" + name, tokenExpiresAt: new Date(now + 50 * MIN).toISOString(),
      lastExecution: { file: "scratch.ipynb", cell: "c1", time: new Date(now - 4 * MIN).toISOString() },
      isOrphan: false, webUrl: "https://colab.research.google.com/#assignment=" + name,
      probe: o.probe === undefined ? probe(now, o.util || 12, { gpuName: hw === "A100" ? "A100-SXM4-40GB" : hw === "L4" ? "NVIDIA L4" : "Tesla T4", vram: hw === "A100" ? 40960 : hw === "L4" ? 23034 : 15360, ram: o.hm ? 53000 : 12900, cpu: hw === "CPU" }) : o.probe,
      keepAlive: o.keepAlive === undefined ? keepAlive(now, true) : o.keepAlive,
    };
  }

  function orphan(now, hw, ep) {
    const s = session(now, "orphan-" + hw, hw, { endpoint: ep, probe: undefined, keepAlive: null });
    s.isOrphan = true; delete s.probe; delete s.keepAlive; s.name = ""; return s;
  }

  function settings() {
    return {
      authProvider: "oauth2", publicApi: null, probeIntervalSec: 30, preferSshProbe: true, defaultKeepAliveMode: "ssh",
      defaultKeepAliveIntervalMin: 5, defaultKeepAliveMaxHours: 6, lowCcuWarnThreshold: 30, lowCcuAutoStopEnabled: false,
      lowCcuAutoStopThreshold: 5, defaultWebUrl: "https://colab.research.google.com/#create=true", downloadDir: "~/Downloads/colab",
      queueBuilder: { mode: "fallback", pollIntervalSec: 30, maxWaitMin: 20, candidates: [{ gpu: "A100" }, { gpu: "L4", highMem: true }, { gpu: "T4" }] },
    };
  }

  function diagnostics(now, bad) {
    return {
      ok: !bad, pythonVersion: "3.12.4", colabCliVersion: "0.9.2", jkcVersion: "0.4.1", checkedAt: now - 3 * MIN,
      config: { authProvider: "oauth2", publicApi: true, publicApiOverride: null, configPath: "~/.config/colab-cli/config.json", colabBin: "/usr/local/bin/colab" },
      auth: bad
        ? { provider: "oauth2", ok: false, email: null, scopes: [], error: "Token refresh failed (invalid_grant)", lastAuthError: "invalid_grant", fixHint: "Run `colab auth login` and retry." }
        : { provider: "oauth2", ok: true, email: "user@example.com", audience: "colab", expiresInMin: 47, scopes: ["colaboratory", "userinfo.email"] },
      ssh: { sshBin: "/usr/bin/ssh", keys: ["~/.ssh/id_ed25519"], rsaOnly: false, usable: !bad, warning: bad ? "No usable key for Colab SSH gateway" : null, maxConcurrent: 2 },
    };
  }

  function profiles(now) {
    const ka = { enabled: true, mode: "ssh", intervalMin: 5, maxHours: 6, stopOnExpire: true };
    const base = { mode: "fallback", pollIntervalSec: 30, maxWaitMin: 20, keepAlive: ka, startupScript: null, webUrl: null, args: [], envVars: {}, uploads: [], outputs: [], updatedAt: now - 86_400_000 };
    return [
      Object.assign({ id: "p-train", name: "Train A100 → L4 → T4", description: "Fine-tune with GPU fallback", candidates: [{ gpu: "A100" }, { gpu: "L4", highMem: true }, { gpu: "T4" }], startupScript: "pip install -q peft", webUrl: "https://colab.research.google.com/github/user/repo/blob/main/train.ipynb" }, base),
      Object.assign({ id: "p-tpu", name: "TPU v6e eval", description: "Batch eval on TPU", candidates: [{ tpu: "v6e1" }, { tpu: "v5e1" }] }, base),
      Object.assign({ id: "p-cpu", name: "CPU scratch", description: "Cheap data prep", candidates: [{ cpu: true, highMem: true }], mode: "queue" }, base),
    ];
  }

  function cand(label, status, extra = {}) {
    const c = label.startsWith("CPU") ? { cpu: true } : label.startsWith("v") ? { tpu: label } : { gpu: label.replace(/-HM$/, ""), highMem: /-HM$/.test(label) || undefined };
    return Object.assign({ label, candidate: c, status, attempts: status === "pending" ? 0 : 1 }, extra);
  }

  function queues(now) {
    return [
      {
        queueId: "q-a1", name: "train-bert", mode: "fallback", status: "running", round: 3, pollIntervalSec: 30, maxWaitMin: 20,
        createdAt: now - 6 * MIN, updatedAt: now - 5_000, nextAttemptAt: now + 18_000,
        candidates: [cand("A100", "rate_limit_429", { attempts: 3, httpStatus: 429, lastError: "Too many requests", durationMs: 820 }), cand("L4-HM", "trying", { attempts: 3, attemptedAt: now - 2_000 }), cand("T4", "pending")],
        warning: "A100 rate-limited; retrying after backoff",
      },
      {
        queueId: "q-b2", name: "tpu-eval", mode: "queue", status: "paused_412", round: 1, pollIntervalSec: 60, maxWaitMin: 30,
        createdAt: now - 14 * MIN, updatedAt: now - 2 * MIN,
        candidates: [cand("v6e1", "limit_412", { httpStatus: 412, lastError: "Precondition failed: concurrent limit" }), cand("v5e1", "skipped_ineligible")],
        error: "Max concurrent sessions reached (412). Stop a runtime, then resume.",
      },
    ];
  }

  function job(now, id, status, extra = {}) {
    return Object.assign({
      jobId: id, sessionName: "job-" + id, scriptPath: "/Users/me/proj/train.py", args: ["--epochs", "3"], candidates: [{ gpu: "T4" }],
      queueMode: "fallback", uploads: [{ localPath: "data.csv", remotePath: "/content/data.csv" }], outputs: [{ remotePath: "/content/out", localPath: "./out", tarGz: true }],
      keep: false, keepOnError: true, status, createdAt: now - 25 * MIN, updatedAt: now - 20_000, downloadedFiles: [], savedImages: [], logTail: [], runId: "run-" + id,
    }, extra);
  }

  function jobs(now) {
    return [
      job(now, "j-101", "executing", { endpoint: "ep-j101", logTail: ["Epoch 1/3 loss=1.84", "Epoch 2/3 loss=1.21", "Epoch 2/3 step 40/120 ..."] }),
      job(now, "j-100", "completed", { finishedAt: now - 2 * 3_600_000, exitCode: 0, downloadedFiles: ["out.tar.gz"], savedImages: ["loss.png"], updatedAt: now - 2 * 3_600_000 }),
      job(now, "j-099", "failed", { finishedAt: now - 5 * 3_600_000, exitCode: 1, error: "CUDA out of memory. Tried to allocate 2.00 GiB", updatedAt: now - 5 * 3_600_000, logTail: ["RuntimeError: CUDA out of memory"] }),
    ];
  }

  function ccuHistory(now, balance, rate) {
    const out = [];
    for (let i = 72; i >= 0; i--) {
      out.push({ timestamp: now - i * 10 * MIN, balance: +(balance + (rate * i * 10) / 60 * (0.9 + 0.2 * Math.sin(i / 5))).toFixed(2), rateHourly: rate * (0.85 + 0.3 * Math.abs(Math.sin(i / 9))), assignmentsCount: i % 30 < 20 ? 1 : 0 });
    }
    return out;
  }

  function overview(now, o) {
    const usage = o.usageFail
      ? { ok: false, error: "Colab API 401: credentials expired", sampledAt: now }
      : { ok: true, balance: o.balance ?? 86.4, rateHourly: o.rate ?? 1.18, assignmentsCount: (o.sessions || []).length, estimatedHours: "runway" in o ? o.runway : 73.2, eligibleGpus: ["T4", "L4", "A100"], eligibleTpus: ["v6e1", "v5e1"], sampledAt: now };
    return {
      usage, ccuHistory: ccuHistory(now, o.balance ?? 86.4, o.rate ?? 1.18), sessions: o.sessions || [], orphans: o.orphans || [],
      queues: o.queues || [], jobs: o.jobs || [], pendingCleanupJobs: o.pendingCleanupJobs || [], profiles: profiles(now), settings: settings(),
      diagnostics: diagnostics(now, o.diagBad), alerts: o.alerts || [], webWatch: o.webWatch || null, serverTime: now,
    };
  }

  // ---------- notebooks / files / console ----------
  function notebook(kind) {
    const img = png("training loss");
    const cells = [
      { id: "c0", type: "markdown", source: "# Fine-tune demo\nLoads a small model and trains on **Colab T4**.", metadata: {}, outputs: [] },
      { id: "c1", type: "code", source: "import torch, platform\nprint(torch.__version__, torch.cuda.is_available())\n!nvidia-smi -L", metadata: {}, executionCount: 1, lastDurationMs: 1840,
        outputs: [{ type: "stream", name: "stdout", text: "2.5.1+cu124 True\nGPU 0: Tesla T4 (UUID: GPU-3f2a9c1e-8d44-b1a0)\n" }] },
      { id: "c2", type: "code", source: "for ep in range(8):\n    loss = train_one_epoch(model, dl)\n    print(f\"epoch {ep+1}/8 loss={loss:.4f}\")\nplot_loss(history)", metadata: {}, executionCount: kind === "error" ? 2 : 2, lastDurationMs: 93200,
        outputs: kind === "running"
          ? [{ type: "stream", name: "stdout", text: "epoch 1/40 loss=1.9211\nepoch 2/40 loss=1.4402\n" }]
          : kind === "error"
          ? [{ type: "stream", name: "stdout", text: "epoch 1/8 loss=1.9211\nepoch 2/8 loss=1.4402\n" }, { type: "error", ename: "RuntimeError", evalue: "CUDA out of memory. Tried to allocate 2.00 GiB (GPU 0; 14.75 GiB total capacity)", traceback: ["---------------------------------------------------------------------------", "RuntimeError                              Traceback (most recent call last)", "Cell In[2], line 2", "      1 for ep in range(8):", "----> 2     loss = train_one_epoch(model, dl)", "RuntimeError: CUDA out of memory. Tried to allocate 2.00 GiB"] }]
          : [{ type: "stream", name: "stdout", text: Array.from({ length: 8 }, (_, i) => `epoch ${i + 1}/8 loss=${(1.92 * Math.exp(-(i + 1) / 3.2)).toFixed(4)}`).join("\n") + "\n" }, { type: "display_data", imageMime: "image/png", imageData: img }] },
      { id: "c3", type: "code", source: "model.save_pretrained('/content/out')\n!ls -lh /content/out", metadata: {}, executionCount: null, outputs: [] },
    ];
    return { nbformat: 4, nbformatMinor: 5, metadata: { kernelspec: { name: "python3", display_name: "Python 3" } }, cells };
  }

  function files(path) {
    const p = path || "content";
    if (p.replace(/^\//, "") === "content" || p === "/content") {
      return [
        { name: "sample_data", path: "/content/sample_data", type: "directory" },
        { name: "out", path: "/content/out", type: "directory" },
        { name: "data.csv", path: "/content/data.csv", type: "file", size: 48_291_004, lastModified: new Date(Date.now() - 3600_000).toISOString() },
        { name: "train.py", path: "/content/train.py", type: "file", size: 2_904, lastModified: new Date(Date.now() - 1800_000).toISOString() },
        { name: "model-best.safetensors", path: "/content/model-best.safetensors", type: "file", size: 497_805_312, lastModified: new Date(Date.now() - 600_000).toISOString() },
        { name: "scratch.ipynb", path: "/content/scratch.ipynb", type: "file", size: 18_300, lastModified: new Date(Date.now() - 120_000).toISOString() },
      ];
    }
    return [{ name: "README.md", path: p + "/README.md", type: "file", size: 1240 }, { name: "mnist_test.csv", path: p + "/mnist_test.csv", type: "file", size: 18_289_443 }];
  }

  function consoleItems(now, sessionName, kind) {
    const out = [
      { id: sessionName + "-r1", runId: "r1", sessionName, origin: "agent", cellId: null, label: "python: import torch", code: "import torch\nprint(torch.cuda.is_available())", startedAt: now - 9 * MIN, endedAt: now - 9 * MIN + 1700, status: "ok", exitCode: 0, outputs: [{ type: "stream", name: "stdout", text: "True\n" }], savedImages: [] },
      { id: sessionName + "-r2", runId: "r2", sessionName, origin: "sidebar", cellId: "c1", label: "cell c1", code: "print('hi')", startedAt: now - 4 * MIN, endedAt: now - 4 * MIN + 1840, status: "ok", exitCode: 0, outputs: [{ type: "stream", name: "stdout", text: "2.5.1+cu124 True\n" }], savedImages: [] },
    ];
    if (kind === "error") {
      out.push({ id: sessionName + "-r3", runId: "r3", sessionName, origin: "sidebar", cellId: "c2", label: "cell c2", code: "train()", startedAt: now - 2 * MIN, endedAt: now - 2 * MIN + 41_000, status: "error", exitCode: 1, outputs: [{ type: "error", ename: "RuntimeError", evalue: "CUDA out of memory", traceback: ["RuntimeError: CUDA out of memory"] }], savedImages: [], error: "CUDA out of memory" });
    }
    if (kind === "running") {
      out.push({ id: sessionName + "-live", runId: "run-live-1", sessionName, origin: "sidebar", cellId: "c2", label: "cell c2", code: "for ep in range(8): ...", startedAt: now - 14_000, status: "running", outputs: [{ type: "stream", name: "stdout", text: "epoch 1/8 loss=1.9211\nepoch 2/8 loss=1.4402\n" }], savedImages: [] });
    }
    return out;
  }

  // ---------- scenarios ----------
  function scenario(name, now) {
    const S = (n, hw, o) => session(now, n, hw, o);
    switch (name) {
      case "empty":
        return { overview: overview(now, { sessions: [], balance: 142.6, rate: 0, runway: null }), split: false };
      case "single":
        return { overview: overview(now, { sessions: [S("t4-main", "T4", { util: 18 })] }) };
      case "split":
        return { overview: overview(now, { sessions: [S("a100-train", "A100", { status: "busy", util: 87, hm: true }), S("l4-eval", "L4", { util: 9, hm: true }), S("t4-scratch", "T4", { util: 4 })], rate: 5.74, runway: 15.1 }), split: true, console: "running" };
      case "running":
        return { overview: overview(now, { sessions: [S("t4-main", "T4", { status: "busy", util: 93 })], rate: 1.84 }), console: "running", live: true, nb: "running" };
      case "error":
        return { overview: overview(now, { sessions: [S("t4-main", "T4", { util: 2, probe: probe(now, 0, { fail: true }), keepAlive: keepAlive(now, true, { consecutiveFailures: 3, lastResult: "error", lastError: "SSH handshake failed", lastErrorKind: "ssh" }) })], usageFail: true, diagBad: true, balance: 3.2, runway: 1.4,
          alerts: [{ id: "al1", level: "warning", code: "low_ccu", message: "CCU balance is low (3.20). Consider stopping idle runtimes.", timestamp: now - 60_000 }, { id: "al2", level: "error", code: "keepalive_failed", message: "Keep-alive failed 3× for 't4-main' — switching to Kernel ping.", timestamp: now - 30_000 }],
          jobs: [job(now, "j-099", "failed", { finishedAt: now - 3_600_000, exitCode: 1, error: "CUDA out of memory. Tried to allocate 2.00 GiB", logTail: ["RuntimeError: CUDA out of memory"] })] }), console: "error", nb: "error" };
      case "webwatch":
        return { overview: overview(now, { sessions: [S("t4-main", "T4", { util: 18 })], orphans: [orphan(now, "L4", "m-s-orphan-l4-77ab")],
          webWatch: { id: "ww1", status: "watching", active: true, startedAt: now - 55_000, expiresAt: now + 125_000, timeoutSec: 180, preferredName: "web-train", profileId: "p-train", profileName: "Train A100 → L4 → T4", webUrl: "https://colab.research.google.com/github/user/repo/blob/main/train.ipynb", updatedAt: now - 4_500 } }) };
      case "queue":
        return { overview: overview(now, { sessions: [S("t4-main", "T4", { util: 18 })], queues: queues(now), jobs: jobs(now), pendingCleanupJobs: [job(now, "j-097", "failed", { endpoint: "ep-orphaned-97", pendingCleanup: true, error: "Stop failed after error" })] }), drawer: "launch" };
      default:
        return { overview: overview(now, { sessions: [] }) };
    }
  }

  root.ColabFixtures = { scenario, notebook, files, consoleItems, png, probe, keepAlive, session, diagnostics, settings, SCENARIOS: ["empty", "single", "split", "running", "error", "webwatch", "queue"] };
})(window);
