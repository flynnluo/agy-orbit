import { sendMessage, updateModelContext } from "../bridge";
import { formatStreamText } from "../format";
import {
  type ExecOutputEntry,
  type NotebookCell,
  type NotebookOpenResult,
  type NotebookSaveResult,
} from "../types";
import {
  callUiAction,
  canContextSig,
  canMessageSig,
  consoleItemsSig,
  notebooksSig,
  overviewSig,
  showToast,
} from "./signals";

export async function openNotebook(
  sessionName: string,
  location: "scratch" | "local" | "remote" = "scratch",
  path?: string,
): Promise<void> {
  const prev = notebooksSig.value[sessionName];
  if (prev) {
    notebooksSig.value = {
      ...notebooksSig.value,
      [sessionName]: { ...prev, loading: true, conflict: null, error: null },
    };
  } else {
    notebooksSig.value = {
      ...notebooksSig.value,
      [sessionName]: {
        location: location === "remote" ? "remote" : "local",
        path: path || "",
        hash: "",
        mtimeMs: 0,
        doc: { nbformat: 4, nbformatMinor: 5, metadata: {}, cells: [] },
        dirty: false,
        saving: false,
        loading: true,
        runningCellId: null,
        runningStartedAt: null,
        conflict: null,
        error: null,
      },
    };
  }
  try {
    const res = await callUiAction<NotebookOpenResult>(
      "notebook_open",
      { sessionName, location, ...(path ? { path } : {}) },
      60_000,
    );
    if (!res.ok || !res.notebook) throw new Error(res.error || "Failed to load notebook.");
    notebooksSig.value = {
      ...notebooksSig.value,
      [sessionName]: {
        location: res.location || "local",
        path: res.path || "",
        hash: res.hash || "",
        mtimeMs: res.mtimeMs || Date.now(),
        doc: res.notebook,
        dirty: false,
        saving: false,
        loading: false,
        runningCellId: null,
        runningStartedAt: null,
        conflict: null,
        error: null,
      },
    };
  } catch (err) {
    notebooksSig.value = {
      ...notebooksSig.value,
      [sessionName]: {
        ...notebooksSig.value[sessionName],
        loading: false,
        error: err instanceof Error ? err.message : String(err),
      },
    };
  }
}

export function mutateNotebook(
  sessionName: string,
  fn: (cells: readonly NotebookCell[]) => NotebookCell[],
): void {
  const cur = notebooksSig.value[sessionName];
  if (!cur) return;
  const cells = fn(cur.doc.cells);
  if (cells === cur.doc.cells) return;
  notebooksSig.value = {
    ...notebooksSig.value,
    [sessionName]: { ...cur, doc: { ...cur.doc, cells }, dirty: true, error: null },
  };
}

export async function saveNotebook(
  sessionName: string,
  opts: { force?: boolean; asPath?: string; location?: "local" | "remote" } = {},
): Promise<boolean> {
  const cur = notebooksSig.value[sessionName];
  if (!cur) return false;
  const targetPath = opts.asPath || cur.path;
  const targetLoc = opts.location || cur.location;
  if (!targetPath) {
    showToast("Bind a local or remote .ipynb path first.");
    return false;
  }
  const snapshotDoc = cur.doc;
  notebooksSig.value = {
    ...notebooksSig.value,
    [sessionName]: { ...cur, saving: true, error: null },
  };
  try {
    const res = await callUiAction<NotebookSaveResult>(
      "notebook_save",
      {
        sessionName,
        location: targetLoc,
        path: targetPath,
        notebook: snapshotDoc,
        expectedHash: opts.asPath ? undefined : cur.hash || undefined,
        force: Boolean(opts.force),
      },
      60_000,
    );

    if (res.conflict && res.diskNotebook) {
      notebooksSig.value = {
        ...notebooksSig.value,
        [sessionName]: {
          ...notebooksSig.value[sessionName],
          saving: false,
          conflict: {
            diskHash: res.diskHash || "",
            diskMtimeMs: res.diskMtimeMs || Date.now(),
            diskNotebook: res.diskNotebook,
          },
        },
      };
      showToast("Notebook changed externally — resolve conflict.");
      return false;
    }
    if (!res.ok) throw new Error(res.error || "Save failed.");
    const latestAfterSave = notebooksSig.value[sessionName];
    const editedDuringSave = latestAfterSave ? latestAfterSave.doc !== snapshotDoc : false;
    notebooksSig.value = {
      ...notebooksSig.value,
      [sessionName]: {
        ...(latestAfterSave || cur),
        location: res.location || targetLoc,
        path: res.path || targetPath,
        hash: res.hash || "",
        mtimeMs: res.mtimeMs || Date.now(),
        dirty: editedDuringSave,
        saving: false,
        conflict: null,
        error: null,
      },
    };
    showToast(opts.asPath ? `Saved copy -> ${res.path}` : "Notebook saved.");
    return true;
  } catch (err) {
    notebooksSig.value = {
      ...notebooksSig.value,
      [sessionName]: {
        ...notebooksSig.value[sessionName],
        saving: false,
        error: err instanceof Error ? err.message : String(err),
      },
    };
    showToast(err instanceof Error ? err.message : String(err));
    return false;
  }
}

export function resolveConflictReload(sessionName: string): void {
  const cur = notebooksSig.value[sessionName];
  if (!cur?.conflict) return;
  notebooksSig.value = {
    ...notebooksSig.value,
    [sessionName]: {
      ...cur,
      doc: cur.conflict.diskNotebook,
      hash: cur.conflict.diskHash,
      mtimeMs: cur.conflict.diskMtimeMs,
      dirty: false,
      conflict: null,
      error: null,
    },
  };
  showToast("Reloaded external notebook version.");
}

export async function runNotebookCell(sessionName: string, cellId: string): Promise<boolean> {
  const cur = notebooksSig.value[sessionName];
  if (!cur) return false;
  const cell = cur.doc.cells.find((c) => c.id === cellId);
  if (!cell || cell.type !== "code") return false;
  notebooksSig.value = {
    ...notebooksSig.value,
    [sessionName]: {
      ...cur,
      runningCellId: cellId,
      runningStartedAt: Date.now(),
      doc: {
        ...cur.doc,
        cells: cur.doc.cells.map((c) => (c.id === cellId ? { ...c, outputs: [] } : c)),
      },
    },
  };
  try {
    const res = await callUiAction<{
      ok: boolean;
      executionCount: number | null;
      durationMs?: number;
      outputs: ExecOutputEntry[];
      error?: string;
    }>("notebook_run_cell", { sessionName, cellId, code: cell.source }, 3_600_000);
    const latest = notebooksSig.value[sessionName];
    if (latest) {
      notebooksSig.value = {
        ...notebooksSig.value,
        [sessionName]: {
          ...latest,
          runningCellId: null,
          runningStartedAt: null,
          dirty: true,
          doc: {
            ...latest.doc,
            cells: latest.doc.cells.map((c) =>
              c.id === cellId
                ? {
                    ...c,
                    executionCount: res.executionCount,
                    lastDurationMs: typeof res.durationMs === "number" ? res.durationMs : null,
                    outputs: res.outputs || c.outputs || [],
                  }
                : c,
            ),
          },
        },
      };
      if (!latest.conflict && latest.path) {
        void saveNotebook(sessionName);
      }
    }
    return Boolean(res.ok);
  } catch (err) {
    const latest = notebooksSig.value[sessionName];
    if (latest) {
      notebooksSig.value = {
        ...notebooksSig.value,
        [sessionName]: { ...latest, runningCellId: null, runningStartedAt: null, error: err instanceof Error ? err.message : String(err) },
      };
    }
    showToast(err instanceof Error ? err.message : String(err));
    return false;
  }
}

export async function runAllCells(sessionName: string): Promise<void> {
  const cur = notebooksSig.value[sessionName];
  if (!cur) return;
  const codeIds = cur.doc.cells.filter((c) => c.type === "code" && c.source.trim()).map((c) => c.id);
  for (const id of codeIds) {
    const ok = await runNotebookCell(sessionName, id);
    if (!ok) break;
  }
}

export function buildHandoffSummary(sessionName: string | null, note?: string): string {
  const ov = overviewSig.value;
  const sess = ov?.sessions.find((s) => s.name === sessionName);
  const lines: string[] = [];
  if (note) lines.push(note, "");
  if (ov?.usage.ok) {
    lines.push(`CCU: ${ov.usage.balance?.toFixed(2)} | Rate: ${ov.usage.rateHourly?.toFixed(2)}/h`);
  }
  if (sess) {
    lines.push(`Session: ${sess.name} (${sess.hardwareLabel}, ${sess.shapeLabel}, ${sess.status})`);
    const items = consoleItemsSig.value[sess.name] || [];
    const last = items[items.length - 1];
    if (last) {
      const txt = last.outputs
        .map((o) => (o.type === "stream" ? formatStreamText(o.text || "") : o.type === "error" ? `${o.ename}: ${o.evalue}` : o.text || ""))
        .join("\n")
        .slice(-2400);
      if (txt.trim()) lines.push("", "Latest output:", "```", txt.trim(), "```");
    }
  }
  return lines.join("\n") || "Colab Slide status";
}

export async function runComposerCommand(sessionName: string, raw: string): Promise<void> {
  const text = raw.trim();
  if (!text) return;
  if (text === "/help") {
    showToast("/agy [note] | /ctx [clear|note] | /agy-new [note] | Python / !shell / %%bash");
    return;
  }
  if (/^\/(agy|send)(\s|$)/i.test(text)) {
    if (!canMessageSig.value) {
      showToast("Messaging AGY is unavailable in this view.");
      return;
    }
    const note = text.replace(/^\/(agy|send)\s*/i, "").trim();
    await sendMessage(buildHandoffSummary(sessionName, note), "current");
    showToast("Sent output to AGY conversation.");
    return;
  }
  if (/^\/agy-new(\s|$)/i.test(text)) {
    if (!canMessageSig.value) {
      showToast("Starting AGY conversation is unavailable in this view.");
      return;
    }
    const note = text.replace(/^\/agy-new\s*/i, "").trim();
    await sendMessage(buildHandoffSummary(sessionName, note), "new");
    showToast("Started background AGY conversation.");
    return;
  }
  if (/^\/(ctx|attach)(\s|$)/i.test(text)) {
    if (!canContextSig.value) {
      showToast("Context attachment is unavailable in this view.");
      return;
    }
    const arg = text.replace(/^\/(ctx|attach)\s*/i, "").trim();
    if (arg.toLowerCase() === "clear") {
      await updateModelContext(null);
      showToast("Cleared attached Colab context.");
    } else {
      await updateModelContext(buildHandoffSummary(sessionName, arg), `Colab: ${sessionName}`);
      showToast("Attached Colab context to next AGY message.");
    }
    return;
  }
  await callUiAction("execute", { sessionName, code: text });
}
