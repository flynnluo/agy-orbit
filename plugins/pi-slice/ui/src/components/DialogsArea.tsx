import { Button } from "@agy-orbit/ui";
import { useState } from "preact/hooks";
import { currentDetail, respondUiDialog, tickSec } from "../state";
import type { PendingUiDialog } from "../types";

function DialogCard({ dlg }: { dlg: PendingUiDialog }) {
  const [val, setVal] = useState(dlg.prefill || "");
  void tickSec.value;

  const deadline = typeof dlg.timeout === "number" && dlg.timeout > 0 ? dlg.createdAt + dlg.timeout : null;
  const remainSec = deadline ? Math.max(0, Math.ceil((deadline - Date.now()) / 1000)) : null;

  return (
    <div class="ps-dialog-card">
      <div class="ps-dialog-head">
        <span class="ps-status-dot is-awaiting_ui" />
        <div class="ps-dialog-title">{dlg.title}</div>
        {remainSec !== null && (
          <span class={`ps-dialog-timeout${remainSec > 0 && remainSec <= 5 ? " is-urgent" : ""}`}>
            {remainSec > 0 ? `${remainSec}s` : "expiring…"}
          </span>
        )}
      </div>

      {dlg.message && (
        <div style={{ fontSize: "var(--orbit-fs-sm)", color: "var(--orbit-fg-2)", whiteSpace: "pre-wrap" }}>
          {dlg.message}
        </div>
      )}

      {dlg.method === "confirm" ? (
        <div style={{ display: "flex", justifyContent: "flex-end", gap: "6px" }}>
          <Button variant="subtle" size="sm" onClick={() => void respondUiDialog(dlg.id, { confirmed: false })}>
            Cancel
          </Button>
          <Button variant="primary" size="sm" onClick={() => void respondUiDialog(dlg.id, { confirmed: true })}>
            Confirm
          </Button>
        </div>
      ) : dlg.method === "select" ? (
        <div style={{ display: "flex", flexWrap: "wrap", gap: "5px", alignItems: "center" }}>
          {(dlg.options || []).map((option) => (
            <Button key={option} variant="subtle" size="sm" onClick={() => void respondUiDialog(dlg.id, { value: option })}>
              {option}
            </Button>
          ))}
          <button type="button" class="ps-link-btn" onClick={() => void respondUiDialog(dlg.id, { cancelled: true })}>
            Cancel
          </button>
        </div>
      ) : (
        <>
          {dlg.method === "editor" ? (
            <textarea
              class="ps-dialog-input"
              rows={3}
              value={val}
              onInput={(e) => setVal((e.currentTarget as HTMLTextAreaElement).value)}
            />
          ) : (
            <input
              type="text"
              class="ps-dialog-input"
              placeholder={dlg.placeholder || ""}
              value={val}
              onInput={(e) => setVal((e.currentTarget as HTMLInputElement).value)}
            />
          )}
          <div style={{ display: "flex", justifyContent: "flex-end", gap: "6px" }}>
            <Button variant="subtle" size="sm" onClick={() => void respondUiDialog(dlg.id, { cancelled: true })}>
              Cancel
            </Button>
            <Button variant="primary" size="sm" onClick={() => void respondUiDialog(dlg.id, { value: val })}>
              Submit
            </Button>
          </div>
        </>
      )}
    </div>
  );
}

export function DialogsArea() {
  const dialogs = currentDetail.value?.pendingDialogs || [];
  if (dialogs.length === 0) return null;
  return (
    <section class="ps-dialogs">
      {dialogs.map((dlg) => (
        <DialogCard key={dlg.id} dlg={dlg} />
      ))}
    </section>
  );
}
