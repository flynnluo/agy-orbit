---
name: pi
description: >-
  Delegate tasks and exchange conversation context bidirectionally with local pi
  (--mode rpc) via Pi Slice (pi-slice). Supports explicit model/thinking selection,
  passing AGY context into new or running pi sessions, steering/aborting runs,
  and pulling pi replies back into AGY.
---

# Using `/pi` (`Pi Slice`)

The `pi-slice_app` MCP server manages live `pi --mode rpc` sessions and renders the **Pi Slice** sidebar (`aux_pane` and global sidebar).

## AGY -> `pi` workflows

1. **Optional model check**: If model or thinking level is unclear, call `pi_list_models` first (it returns exact supported thinking levels per model).
2. **Start a new session / task**: Call `pi_start` with:
   - `prompt`: Clear, self-contained task description.
   - `cwd`: **Required** when starting a new session with a prompt. Always pass the target AGY workspace absolute path explicitly (do not rely on `PI_MCP_DEFAULT_CWD`).
   - `mode` (optional):
     - `readonly`: Passes `--no-mcp` and restricts built-in tools to `read,grep,find,ls` (excludes `bash,powershell,edit,write`) plus a read-only system prompt guard. Use for research, audits, and code review.
     - `write`: Appends a system prompt guard keeping edits scoped to `cwd`.
     - If `PI_MCP_READONLY_MODEL` / `PI_MCP_READONLY_THINKING` or `PI_MCP_WRITE_MODEL` / `PI_MCP_WRITE_THINKING` are configured, they act as defaults when `model`/`thinking` are omitted (explicit arguments always win).
   - `context` (optional): Distilled context from the current AGY conversation (decisions, findings, diffs, constraints).
   - `model` (optional): e.g. `provider/model-id` or `model-id:thinking`.
   - `thinking` (optional): One of the levels supported by that model.
   - `session_id`, `session_file`, `name` (optional).
   `pi_start` returns immediately with `sessionKey`, `sessionId`, `cwd`, `mode`, `runId`, and any `warnings`, and auto-opens **Pi Slice** in the side pane. Call `pi_wait` to await settlement, or poll non-blockingly with `pi_status`.
3. **Inspect progress without blocking**: Call `pi_status` (optional `session_ids[]`) to check `status`, `elapsedMs`, `latestTextPreview`, `pendingUiCount`, `autoCancelledDialogs`, `touchedFiles`, `gitSummary`, and `warmCount`/`busyCount`.
4. **Continue or steer an existing session** (e.g. `/pi send ...`, `/pi steer ...`, or "forward this context to pi"):
   - Call `pi_send` with `message`, optional `context`, `session_id` (**required** whenever ≥ 2 active sessions are running to prevent cross-talk), and `mode` (`auto` | `prompt` | `steer` | `follow_up`).
   - If `mode` executed as `prompt`, call `pi_wait` with the returned `sessionKey` and `runId`.
5. **Abort or close a session**:
   - Call `pi_abort` (pass `session_id` explicitly when ≥ 2 active sessions exist, plus optional `clear_queue`).
   - Call `pi_close` with `session_id` once a session is no longer needed so the warm subprocess is released immediately.

## Rare parallel edits (temporary `git worktree`)

`Pi Slice` intentionally does not bundle built-in `git worktree` management or OS sandboxing. In the rare case where two `pi` sessions must edit the same repository in parallel:
1. Create temporary worktrees first via shell: `git worktree add -b pi/<task> <tmp-dir> HEAD`.
2. Start each session with its own `cwd=<tmp-dir>` and `mode="write"`, and always pass explicit `session_id` to `pi_send` / `pi_abort` / `pi_wait` / `pi_close`.
3. Review each session's `gitSummary` / diff, merge or apply into the main repo, close the sessions with `pi_close`, and remove the worktrees with `git worktree remove <tmp-dir>`.

## `pi` -> AGY workflows

- **From AGY** (e.g. `/pi pull`, `/pi read`, "get pi's latest reply"):
  - Call `pi_list_sessions` if the session is unknown, then `pi_get_session` (`latest_only: true` for just the newest reply, or omit for recent turns).
- **From the Pi Slice sidebar** (command-triggered):
  - `/agy [all] [note]` (alias `/send`) sends the latest reply (or recent transcript) directly to the owning AGY conversation.
  - `/ctx [all|clear] [note]` (alias `/attach`) attaches context to the user's next AGY message.
  - `/agy-new [all] [note]` starts a new background AGY conversation in the same project.
  - `/help` shows the command summary.

## Respect user interventions & seamless handoff

- Pass only minimal, distilled relevant context in `context` (decisions, paths, constraints) — never dump full raw transcripts.
- When relaying `pi`'s reply back in AGY, present the substance naturally without echoing raw tool metadata brackets.
- Always inspect `status`, `touchedFiles`, `gitSummary`, `warnings`, `autoCancelledDialogs`, and `interventions[]` returned by `pi_wait` (or `pi_status`):
  - If `status` is `aborted`, report that the user stopped the run — do **not** retry automatically.
  - If `interventions[]` includes `steer`, `follow_up`, `set_model`, `set_thinking`, or `dialog_auto_cancelled`, acknowledge those events and treat the settled result as authoritative.
  - Verify edits against `gitSummary` (which captures bash/shell edits too via before/after git status diff, skipping pre-existing dirty files that did not change).
- Call `pi_slice` (or `pi_start` with `{}`) to open the sidebar without starting a run.

Never bypass `pi-slice_app` by calling `pi` directly in shell when the user invoked `/pi`.
