"""Unified asyncio schedulers & RuntimeEngine for Colab Slide."""

from __future__ import annotations

import asyncio
from concurrent.futures import ThreadPoolExecutor
import os
import random
import re
import threading
from typing import Any, Awaitable, Callable, Dict, List, Optional, Set
import uuid

from adapter import ColabAdapter
from files_ops import download_file, list_dir, pack_and_download_dir, remove_file, upload_file
from notebook_io import (
    export_session_log,
    read_local_notebook,
    read_remote_notebook,
    write_local_notebook,
    write_remote_notebook,
)
from probe import run_probe
from protocol import (
    MAX_CCU_SAMPLES,
    format_candidate_label,
    normalize_candidates,
    normalize_ccu_history,
    normalize_env_map,
    normalize_settings_patch,
    now_ms,
    redact_secrets,
)
from session_actor import SessionActor
from ssh_runner import run_ssh_command
from store import SlideStore

_ACTIVE_QUEUE_STATES = frozenset({"queued", "running", "paused_412"})
_ACTIVE_JOB_STATES = frozenset({"queued", "provisioning", "uploading", "executing", "downloading", "stopping"})
_TERMINAL_JOB_STATES = frozenset({"completed", "failed", "cancelled"})
_MAX_KA_FAILURES = 3
_MAX_ALERTS = 30
_MAX_JOB_LOGS = 60


def _slug_part(text: str) -> str:
    return re.sub(r"[^a-z0-9]", "", text.lower()) or "vm"


def _clone_queue(q: Dict[str, Any]) -> Dict[str, Any]:
    out = dict(q)
    out["candidates"] = [{**c, "candidate": dict(c["candidate"])} for c in q.get("candidates", [])]
    if isinstance(q.get("allocatedSession"), dict):
        out["allocatedSession"] = dict(q["allocatedSession"])
    return out


def _clone_job(j: Dict[str, Any]) -> Dict[str, Any]:
    out = dict(j)
    out["args"] = list(j.get("args", []))
    out["candidates"] = [dict(c) for c in j.get("candidates", [])]
    out["uploads"] = [dict(u) for u in j.get("uploads", [])]
    out["outputs"] = [dict(o) for o in j.get("outputs", [])]
    out["downloadedFiles"] = list(j.get("downloadedFiles", []))
    out["savedImages"] = list(j.get("savedImages", []))
    out["logTail"] = list(j.get("logTail", []))
    return out


class QueueScheduler:
    """Asyncio candidate fallback/queue scheduler with race-safe late-alloc cancellation."""

    def __init__(
        self,
        *,
        assign_once: Callable[[str, Dict[str, Any], Optional[List[str]], str], Awaitable[Dict[str, Any]]],
        snapshot_endpoints: Callable[[], Awaitable[Optional[List[str]]]],
        get_eligibility: Callable[[], Dict[str, Optional[List[str]]]],
        on_update: Callable[[Dict[str, Any]], None],
        on_allocated: Callable[[Dict[str, Any], Dict[str, Any]], Awaitable[None]],
        on_late_allocated: Callable[[Dict[str, Any], Dict[str, Any], Dict[str, Any]], Awaitable[None]],
        on_alert: Callable[[str, str, str], None],
        on_log: Callable[[str, str], None],
        persist: Callable[[List[Dict[str, Any]]], None],
        sleep_fn: Optional[Callable[[float, asyncio.Event], Awaitable[None]]] = None,
    ) -> None:
        self._assign_once = assign_once
        self._snapshot_endpoints = snapshot_endpoints
        self._get_eligibility = get_eligibility
        self._on_update = on_update
        self._on_allocated = on_allocated
        self._on_late_allocated = on_late_allocated
        self._on_alert = on_alert
        self._on_log = on_log
        self._persist = persist
        self._sleep_fn = sleep_fn or self._default_sleep

        self._tasks: Dict[str, Dict[str, Any]] = {}
        self._cancel_events: Dict[str, asyncio.Event] = {}
        self._runners: Dict[str, asyncio.Task[None]] = {}
        self._waiters: Dict[str, List[asyncio.Future[Dict[str, Any]]]] = {}
        self._auto_suffix: Dict[str, str] = {}
        self._bg_watchers: Set[asyncio.Task[None]] = set()

    @staticmethod
    async def _default_sleep(sec: float, cancel_ev: asyncio.Event) -> None:
        if cancel_ev.is_set() or sec <= 0:
            return
        try:
            await asyncio.wait_for(cancel_ev.wait(), timeout=sec)
        except asyncio.TimeoutError:
            pass

    def hydrate(self, initial: List[Dict[str, Any]]) -> None:
        self._tasks.clear()
        for raw in initial:
            t = _clone_queue(raw)
            if t.get("status") in ("queued", "running"):
                t["status"] = "cancelled"
                t["error"] = "interrupted_by_restart"
                t.pop("nextAttemptAt", None)
            t.pop("cancellingInFlight", None)
            for c in t.get("candidates", []):
                if c.get("status") == "trying":
                    c["status"] = "cancelled"
            self._tasks[t["queueId"]] = t

    def list(self) -> List[Dict[str, Any]]:
        return [_clone_queue(t) for t in sorted(self._tasks.values(), key=lambda x: x.get("createdAt", 0), reverse=True)]

    def get(self, queue_id: str) -> Optional[Dict[str, Any]]:
        t = self._tasks.get(queue_id)
        return _clone_queue(t) if t else None

    def has_active(self) -> bool:
        return any(t.get("status") in _ACTIVE_QUEUE_STATES for t in self._tasks.values())

    def enqueue(
        self,
        *,
        name: Optional[str],
        candidates: List[Dict[str, Any]],
        mode: str = "fallback",
        poll_interval_sec: int = 45,
        max_wait_min: int = 60,
        bound_job_id: Optional[str] = None,
        profile_meta: Optional[Dict[str, Any]] = None,
    ) -> Dict[str, Any]:
        qid = f"q-{uuid.uuid4().hex[:8]}"
        norm_cands = normalize_candidates(candidates) or [{"cpu": True}]
        custom = (name or "").strip()
        if custom:
            chosen = custom[:40]
        else:
            suffix = uuid.uuid4().hex[:4]
            self._auto_suffix[qid] = suffix
            if len(norm_cands) > 1:
                chosen = f"colab-auto-{suffix}"[:40]
            else:
                chosen = f"colab-{_slug_part(format_candidate_label(norm_cands[0]))}-{suffix}"[:40]

        ts = now_ms()
        task: Dict[str, Any] = {
            "queueId": qid,
            "name": chosen,
            "mode": "queue" if mode == "queue" else "fallback",
            "status": "queued",
            "round": 0,
            "pollIntervalSec": max(10, min(300, int(round(poll_interval_sec)))),
            "maxWaitMin": max(1, min(360, int(round(max_wait_min)))),
            "createdAt": ts,
            "updatedAt": ts,
            "candidates": [
                {"label": format_candidate_label(c), "candidate": dict(c), "status": "pending", "attempts": 0}
                for c in norm_cands
            ],
        }
        if bound_job_id:
            task["boundJobId"] = bound_job_id
        if profile_meta:
            task["profileMeta"] = profile_meta
        self._tasks[qid] = task
        self._emit(task)
        self._spawn(qid)
        return _clone_queue(task)

    def resume(self, queue_id: str) -> Optional[Dict[str, Any]]:
        task = self._tasks.get(queue_id)
        if not task or task.get("status") != "paused_412":
            return None
        task["status"] = "running"
        task.pop("error", None)
        task["updatedAt"] = now_ms()
        self._emit(task)
        self._spawn(queue_id)
        return _clone_queue(task)

    def cancel(self, queue_id: str, reason: Optional[str] = None) -> bool:
        task = self._tasks.get(queue_id)
        if not task or task.get("status") not in _ACTIVE_QUEUE_STATES:
            return False
        has_trying = any(c.get("status") == "trying" for c in task["candidates"])
        for c in task["candidates"]:
            if c.get("status") == "trying":
                c["status"] = "cancelled"
        ev = self._cancel_events.pop(queue_id, None)
        if ev is not None:
            ev.set()
        self._auto_suffix.pop(queue_id, None)
        task["status"] = "cancelled"
        if reason:
            task["error"] = reason
        task.pop("nextAttemptAt", None)
        if has_trying:
            task["cancellingInFlight"] = True
        else:
            task.pop("cancellingInFlight", None)
        task["updatedAt"] = now_ms()
        self._on_log("info", f"Queue {queue_id} cancelled{f' ({reason})' if reason else ''}{' (assign_once still in flight)' if has_trying else ''}")
        self._emit(task)
        self._resolve_waiters(task)
        return True

    def cancel_all(self, reason: str = "cancelled") -> None:
        for qid in list(self._tasks.keys()):
            if self._tasks[qid].get("status") in _ACTIVE_QUEUE_STATES:
                self.cancel(qid, reason=reason)

    async def wait_for_terminal(self, queue_id: str, timeout_sec: float = 600.0) -> Dict[str, Any]:
        existing = self._tasks.get(queue_id)
        if not existing:
            raise KeyError(f"Queue task not found: {queue_id}")
        if existing.get("status") in ("succeeded", "failed", "cancelled", "paused_412"):
            return _clone_queue(existing)
        fut: asyncio.Future[Dict[str, Any]] = asyncio.get_running_loop().create_future()
        self._waiters.setdefault(queue_id, []).append(fut)
        try:
            res = await asyncio.wait_for(fut, timeout=timeout_sec)
            return _clone_queue(res)
        except asyncio.TimeoutError:
            cur = self._tasks.get(queue_id)
            if cur:
                return _clone_queue(cur)
            raise KeyError(f"Queue task disappeared: {queue_id}")
        finally:
            lst = self._waiters.get(queue_id)
            if lst and fut in lst:
                lst.remove(fut)
                if not lst:
                    self._waiters.pop(queue_id, None)

    async def shutdown(self) -> None:
        for ev in list(self._cancel_events.values()):
            ev.set()
        pending = [t for t in (*self._runners.values(), *self._bg_watchers) if not t.done()]
        for t in pending:
            t.cancel()
        if pending:
            await asyncio.gather(*pending, return_exceptions=True)

    def _spawn(self, queue_id: str) -> None:
        self._runners[queue_id] = asyncio.create_task(self._run_task(queue_id), name=f"queue-{queue_id}")

    def _emit(self, task: Dict[str, Any]) -> None:
        self._persist(self.list())
        self._on_update(_clone_queue(task))

    def _resolve_waiters(self, task: Dict[str, Any]) -> None:
        waiters = self._waiters.pop(task["queueId"], [])
        for fut in waiters:
            if not fut.done():
                fut.set_result(_clone_queue(task))

    def _watch_late_attempt(
        self,
        task: Dict[str, Any],
        entry: Dict[str, Any],
        inflight: asyncio.Task[Dict[str, Any]],
        started_at: int,
        before_endpoints: Optional[List[str]],
        nbh_key: str,
    ) -> None:
        async def _finish() -> None:
            try:
                res = await inflight
            except BaseException as exc:
                msg = redact_secrets(str(exc))
                res = {"ok": False, "errorKind": "timeout" if "timed out" in msg.lower() else "other", "error": msg}
            entry["durationMs"] = max(0, now_ms() - started_at)
            if isinstance(res.get("status"), int):
                entry["httpStatus"] = res["status"]
            task.pop("cancellingInFlight", None)
            task["updatedAt"] = now_ms()
            if res.get("ok") and isinstance(res.get("session"), dict):
                sess = res["session"]
                entry["lastError"] = "Allocated late after cancel; triggered auto-stop."
                self._on_log("warn", f"Queue {task['queueId']} late-allocated {sess.get('hardwareLabel')} ({sess.get('endpoint')}) in {entry['durationMs']}ms; triggering auto-stop.")
                self._emit(task)
                await self._on_late_allocated(
                    _clone_queue(task),
                    dict(sess),
                    {"beforeEndpoints": before_endpoints, "notebookHash": nbh_key},
                )
            else:
                kind = res.get("errorKind") or "other"
                err = res.get("error") or ""
                entry["lastError"] = f"Cancelled in flight ({err})" if err else "Cancelled in flight."
                self._on_log("info", f"Queue {task['queueId']} cancelled in-flight {entry['label']} settled ({kind}) in {entry['durationMs']}ms")
                self._emit(task)

        watcher = asyncio.create_task(_finish(), name=f"late-watch-{task['queueId']}")
        self._bg_watchers.add(watcher)
        watcher.add_done_callback(self._bg_watchers.discard)

    async def _run_task(self, queue_id: str) -> None:
        task = self._tasks.get(queue_id)
        if not task:
            return
        cancel_ev = asyncio.Event()
        self._cancel_events[queue_id] = cancel_ev
        task["status"] = "running"
        task.pop("nextAttemptAt", None)
        task["updatedAt"] = now_ms()
        self._emit(task)

        deadline = task["createdAt"] + task["maxWaitMin"] * 60_000
        other_err_streak: Dict[str, int] = {}

        try:
            self._on_log("info", f"Queue {queue_id} started (name={task['name']}, mode={task['mode']})")
            while not cancel_ev.is_set():
                task["round"] = int(task.get("round", 0)) + 1
                eligible_remaining = 0
                hit_429 = False

                try:
                    before_endpoints = await self._snapshot_endpoints()
                except Exception:
                    before_endpoints = None
                eligibility = self._get_eligibility()

                for entry in task["candidates"]:
                    if cancel_ev.is_set():
                        return
                    if entry["status"] in ("skipped_400", "skipped_ineligible", "invalid"):
                        continue

                    cand = entry["candidate"]
                    elig_gpus = eligibility.get("gpus") or []
                    elig_tpus = eligibility.get("tpus") or []
                    if cand.get("gpu") and elig_gpus and cand["gpu"].upper() not in elig_gpus:
                        entry["status"] = "skipped_ineligible"
                        entry["lastError"] = f"Account eligibleGpus ({','.join(elig_gpus)}) excludes {cand['gpu'].upper()}."
                        task["updatedAt"] = now_ms()
                        self._emit(task)
                        continue
                    if cand.get("tpu") and elig_tpus and cand["tpu"].upper() not in elig_tpus:
                        entry["status"] = "skipped_ineligible"
                        entry["lastError"] = f"Account eligibleTpus ({','.join(elig_tpus)}) excludes {cand['tpu'].upper()}."
                        task["updatedAt"] = now_ms()
                        self._emit(task)
                        continue

                    eligible_remaining += 1
                    entry["status"] = "trying"
                    entry["attempts"] = int(entry.get("attempts", 0)) + 1
                    started_at = now_ms()
                    entry["attemptedAt"] = started_at
                    task["updatedAt"] = started_at
                    self._emit(task)

                    nbh_key = f"{queue_id}:{entry['label']}"
                    auto_suffix = self._auto_suffix.get(queue_id)
                    attempt_name = f"colab-{_slug_part(entry['label'])}-{auto_suffix}"[:40] if auto_suffix else task["name"]

                    inflight = asyncio.create_task(self._assign_once(attempt_name, cand, before_endpoints, nbh_key))
                    cancel_waiter = asyncio.create_task(cancel_ev.wait())
                    done, _ = await asyncio.wait({inflight, cancel_waiter}, return_when=asyncio.FIRST_COMPLETED)
                    if cancel_waiter in done or cancel_ev.is_set():
                        if not cancel_waiter.done():
                            cancel_waiter.cancel()
                        self._watch_late_attempt(task, entry, inflight, started_at, before_endpoints, nbh_key)
                        return
                    cancel_waiter.cancel()

                    try:
                        res = await inflight
                    except BaseException as exc:
                        msg = redact_secrets(str(exc))
                        res = {"ok": False, "errorKind": "timeout" if "timed out" in msg.lower() else "other", "error": msg}

                    entry["durationMs"] = max(0, now_ms() - started_at)
                    if isinstance(res.get("status"), int):
                        entry["httpStatus"] = res["status"]

                    if res.get("ok") and isinstance(res.get("session"), dict):
                        sess = res["session"]
                        other_err_streak.pop(nbh_key, None)
                        self._auto_suffix.pop(queue_id, None)
                        entry["status"] = "allocated"
                        entry.pop("lastError", None)
                        task["name"] = sess["name"]
                        task["status"] = "succeeded"
                        task["allocatedSession"] = dict(sess)
                        if res.get("warning"):
                            task["warning"] = res["warning"]
                        task.pop("nextAttemptAt", None)
                        task["updatedAt"] = now_ms()
                        self._on_log("info", f"Queue {queue_id} allocated {sess.get('hardwareLabel')} as '{sess.get('name')}' in {entry['durationMs']}ms")
                        self._emit(task)
                        await self._on_allocated(_clone_queue(task), dict(sess))
                        self._resolve_waiters(task)
                        return

                    kind = res.get("errorKind") or "other"
                    if kind != "other":
                        other_err_streak.pop(nbh_key, None)
                    entry["lastError"] = res.get("error") or "Allocation failed."
                    self._on_log("warn", f"Queue {queue_id} {entry['label']} failed ({kind}) in {entry['durationMs']}ms: {entry['lastError']}")

                    if kind == "ineligible_400":
                        entry["status"] = "skipped_400"
                        eligible_remaining -= 1
                        self._emit(task)
                        continue
                    if kind == "invalid":
                        entry["status"] = "invalid"
                        eligible_remaining -= 1
                        self._emit(task)
                        continue
                    if kind == "rate_limit_429":
                        entry["status"] = "rate_limit_429"
                        hit_429 = True
                        self._emit(task)
                        continue
                    if kind == "limit_412":
                        entry["status"] = "limit_412"
                        task["status"] = "paused_412"
                        task["error"] = res.get("error") or "HTTP 412: too many active sessions."
                        task.pop("nextAttemptAt", None)
                        task["updatedAt"] = now_ms()
                        self._emit(task)
                        self._on_alert("warning", "queue_paused_412", f"Queue '{task['name']}' paused on {entry['label']} (HTTP 412).")
                        self._resolve_waiters(task)
                        return
                    if kind == "auth":
                        self._auto_suffix.pop(queue_id, None)
                        task["status"] = "failed"
                        task["error"] = res.get("error") or "Authentication failed."
                        task["updatedAt"] = now_ms()
                        self._emit(task)
                        self._on_alert("error", "queue_auth_error", f"Queue '{task['name']}' stopped: {task['error']}")
                        self._resolve_waiters(task)
                        return
                    if kind == "other":
                        cnt = other_err_streak.get(nbh_key, 0) + 1
                        other_err_streak[nbh_key] = cnt
                        if cnt >= 3:
                            entry["status"] = "invalid"
                            entry["lastError"] = f"{entry['lastError']} (stopped after {cnt} consecutive errors)"
                            eligible_remaining -= 1
                            self._emit(task)
                            continue
                    entry["status"] = "transient_failed"
                    self._emit(task)

                if eligible_remaining <= 0:
                    self._auto_suffix.pop(queue_id, None)
                    task["status"] = "failed"
                    task["error"] = "All candidate accelerators were ineligible (HTTP 400) or invalid."
                    task["updatedAt"] = now_ms()
                    self._emit(task)
                    self._resolve_waiters(task)
                    return

                if task["mode"] == "fallback":
                    self._auto_suffix.pop(queue_id, None)
                    task["status"] = "failed"
                    task["error"] = "; ".join(
                        f"{c['label']}: {c['status']} ({c['lastError']})" if c.get("lastError") else f"{c['label']}: {c['status']}"
                        for c in task["candidates"]
                    ) or "No candidate accelerator could be allocated."
                    task["updatedAt"] = now_ms()
                    self._emit(task)
                    self._resolve_waiters(task)
                    return

                now = now_ms()
                if now >= deadline:
                    self._auto_suffix.pop(queue_id, None)
                    task["status"] = "failed"
                    task["error"] = f"Queue timed out after {task['maxWaitMin']} minute(s)."
                    task.pop("nextAttemptAt", None)
                    task["updatedAt"] = now
                    self._emit(task)
                    self._resolve_waiters(task)
                    return

                base_ms = min(task["pollIntervalSec"] * 1000 * min(2 ** min(task["round"] - 1, 2), 3), 180_000)
                if hit_429:
                    base_ms = min(max(base_ms * 2, 120_000), 300_000)
                jitter = 0.85 + random.random() * 0.3
                wait_ms = min(round(base_ms * jitter), max(1000, deadline - now))
                task["nextAttemptAt"] = now + wait_ms
                task["updatedAt"] = now
                self._emit(task)
                await self._sleep_fn(wait_ms / 1000.0, cancel_ev)
        except asyncio.CancelledError:
            raise
        except BaseException as exc:
            msg = redact_secrets(str(exc))
            if not cancel_ev.is_set() and task.get("status") in ("queued", "running"):
                self._auto_suffix.pop(queue_id, None)
                task["status"] = "failed"
                task["error"] = f"Queue scheduler error: {msg}"
                task.pop("nextAttemptAt", None)
                task["updatedAt"] = now_ms()
                self._on_log("error", f"Queue {queue_id} fatal: {msg}")
                self._emit(task)
                self._on_alert("error", "queue_fatal_error", f"Queue '{task['name']}' failed: {msg}")
                self._resolve_waiters(task)
        finally:
            if self._cancel_events.get(queue_id) is cancel_ev:
                self._cancel_events.pop(queue_id, None)
            self._runners.pop(queue_id, None)


class KeepAliveScheduler:
    """Asyncio per-session Kernel/SSH keep-alive scheduler (OFF by default)."""

    def __init__(
        self,
        *,
        get_session_status: Callable[[str], str],
        ping: Callable[[str, str], Awaitable[Dict[str, Any]]],
        stop_session: Callable[[str, str], Awaitable[Any]],
        get_defaults: Callable[[], Dict[str, Any]],
        on_update: Callable[[str, Dict[str, Any]], None],
        on_alert: Callable[[str, str, str], None],
        persist: Callable[[Dict[str, Dict[str, Any]]], None],
    ) -> None:
        self._get_status = get_session_status
        self._ping = ping
        self._stop_session = stop_session
        self._get_defaults = get_defaults
        self._on_update = on_update
        self._on_alert = on_alert
        self._persist = persist
        self._states: Dict[str, Dict[str, Any]] = {}
        self._in_flight: Set[str] = set()

    def hydrate(self, saved: Dict[str, Dict[str, Any]]) -> None:
        self._states.clear()
        for name, st in saved.items():
            if isinstance(st, dict) and st.get("enabled"):
                self.configure(
                    name,
                    enabled=True,
                    mode=st.get("mode"),
                    interval_min=st.get("intervalMin"),
                    max_hours=st.get("maxHours"),
                    stop_on_expire=st.get("stopOnExpire"),
                )

    def get(self, name: str) -> Optional[Dict[str, Any]]:
        st = self._states.get(name)
        return dict(st) if st else None

    def get_all(self) -> Dict[str, Dict[str, Any]]:
        return {k: dict(v) for k, v in self._states.items()}

    def remove_session(self, name: str) -> None:
        if self._states.pop(name, None) is not None:
            self._persist(self.get_all())

    def disable_all(self, reason: str) -> None:
        changed = False
        for name, st in self._states.items():
            if st.get("enabled"):
                st["enabled"] = False
                st.pop("nextPingAt", None)
                st["lastResult"] = reason
                self._on_update(name, dict(st))
                changed = True
        if changed:
            self._persist(self.get_all())

    def record_activity(self, name: str, source: str) -> None:
        st = self._states.get(name)
        if not st or not st.get("enabled"):
            return
        if st.get("mode") == "kernel" and source == "ssh":
            return
        now = now_ms()
        st["lastPingAt"] = now
        st["nextPingAt"] = now + int(st["intervalMin"]) * 60_000
        st["lastResult"] = f"active_via_{source}"
        self._on_update(name, dict(st))

    def configure(
        self,
        name: str,
        *,
        enabled: bool,
        mode: Optional[str] = None,
        interval_min: Optional[int] = None,
        max_hours: Optional[float] = None,
        stop_on_expire: Optional[bool] = None,
    ) -> Dict[str, Any]:
        now = now_ms()
        prev = self._states.get(name) or {}
        defs = self._get_defaults()
        chosen_mode = mode if mode in ("kernel", "ssh") else prev.get("mode") or defs.get("mode", "kernel")
        iv = max(2, min(30, int(round(interval_min if interval_min is not None else prev.get("intervalMin", defs.get("intervalMin", 10))))))
        mh = max(0.5, min(24.0, float(max_hours if max_hours is not None else prev.get("maxHours", defs.get("maxHours", 4)))))
        soe = bool(stop_on_expire if stop_on_expire is not None else prev.get("stopOnExpire", False))

        nxt: Dict[str, Any] = {
            "enabled": bool(enabled),
            "mode": chosen_mode,
            "intervalMin": iv,
            "maxHours": mh,
            "stopOnExpire": soe,
            "consecutiveFailures": 0,
            "lastResult": "enabled" if enabled else "disabled",
        }
        if prev.get("lastPingAt"):
            nxt["lastPingAt"] = prev["lastPingAt"]
        if enabled:
            nxt["enabledAt"] = now
            nxt["expiresAt"] = int(now + mh * 3_600_000)
            nxt["nextPingAt"] = now + iv * 60_000
        self._states[name] = nxt
        self._on_update(name, dict(nxt))
        self._persist(self.get_all())
        return dict(nxt)

    async def tick(self) -> None:
        now = now_ms()
        for name, st in list(self._states.items()):
            if not st.get("enabled") or name in self._in_flight:
                continue
            status = self._get_status(name)
            if status == "missing":
                self._states.pop(name, None)
                self._persist(self.get_all())
                continue
            expires = st.get("expiresAt")
            if expires and now >= expires:
                st["enabled"] = False
                st.pop("nextPingAt", None)
                st["lastResult"] = "expired"
                self._on_update(name, dict(st))
                self._persist(self.get_all())
                if st.get("stopOnExpire"):
                    self._on_alert("warning", "keepalive_expired_stop", f"Keep-alive max duration ({st['maxHours']}h) reached for '{name}'; stopping VM.")
                    asyncio.create_task(self._stop_session(name, "keepalive_expired"))
                else:
                    self._on_alert("warning", "keepalive_expired", f"Keep-alive max duration ({st['maxHours']}h) reached for '{name}'; disabled (VM kept running).")
                continue
            next_ping = st.get("nextPingAt")
            if next_ping and now < next_ping:
                continue
            if st["mode"] == "kernel" and status == "busy":
                st["lastPingAt"] = now
                st["nextPingAt"] = now + int(st["intervalMin"]) * 60_000
                st["consecutiveFailures"] = 0
                st["lastResult"] = "skipped_busy"
                st.pop("lastError", None)
                st.pop("lastErrorKind", None)
                self._on_update(name, dict(st))
                continue

            self._in_flight.add(name)
            try:
                res = await self._ping(name, st["mode"])
                done_at = now_ms()
                if res.get("skipped") and res.get("reason") == "busy":
                    st["lastPingAt"] = done_at
                    st["nextPingAt"] = done_at + int(st["intervalMin"]) * 60_000
                    st["consecutiveFailures"] = 0
                    st["lastResult"] = "skipped_busy"
                    st.pop("lastError", None)
                    st.pop("lastErrorKind", None)
                elif res.get("ok"):
                    st["lastPingAt"] = done_at
                    st["nextPingAt"] = done_at + int(st["intervalMin"]) * 60_000
                    st["consecutiveFailures"] = 0
                    st["lastResult"] = f"ok_{st['mode']}"
                    st.pop("lastError", None)
                    st.pop("lastErrorKind", None)
                else:
                    fails = int(st.get("consecutiveFailures", 0)) + 1
                    st["consecutiveFailures"] = fails
                    kind = res.get("errorKind") or "error"
                    st["lastErrorKind"] = kind
                    st["lastError"] = res.get("error") or "Keep-alive ping failed."
                    st["lastResult"] = "error"
                    if kind in ("ssh_limit_429", "missing_key", "rsa_unsupported"):
                        self._on_alert("warning", f"keepalive_{kind}", f"SSH keep-alive failed for '{name}' ({kind}).")
                    if kind in ("not_found", "auth") or fails >= _MAX_KA_FAILURES:
                        st["enabled"] = False
                        st.pop("nextPingAt", None)
                        self._on_alert("error", "keepalive_disabled", f"Keep-alive disabled for '{name}': {st['lastError']}")
                    else:
                        backoff_ms = min(int(st["intervalMin"]) * 60_000, 30_000 * (2 ** (fails - 1)))
                        st["nextPingAt"] = done_at + backoff_ms
                self._on_update(name, dict(st))
                self._persist(self.get_all())
            finally:
                self._in_flight.discard(name)


class JobRunner:
    """Asyncio headless batch job pipeline with force-stop cancellation safety."""

    def __init__(
        self,
        *,
        queues: QueueScheduler,
        upload: Callable[[str, str, str], Awaitable[Dict[str, Any]]],
        execute_file: Callable[..., Awaitable[Dict[str, Any]]],
        download: Callable[[str, str, str, bool], Awaitable[Dict[str, Any]]],
        stop_session: Callable[[str, str], Awaitable[Any]],
        interrupt_session: Callable[[str], Awaitable[Any]],
        on_update: Callable[[Dict[str, Any]], None],
        on_alert: Callable[[str, str, str], None],
        persist: Callable[[List[Dict[str, Any]]], None],
    ) -> None:
        self._queues = queues
        self._upload = upload
        self._execute_file = execute_file
        self._download = download
        self._stop_session = stop_session
        self._interrupt = interrupt_session
        self._on_update = on_update
        self._on_alert = on_alert
        self._persist = persist
        self._jobs: Dict[str, Dict[str, Any]] = {}
        self._waiters: Dict[str, List[asyncio.Future[Dict[str, Any]]]] = {}
        self._tasks: Set[asyncio.Task[None]] = set()

    def hydrate(self, initial: List[Dict[str, Any]]) -> None:
        self._jobs.clear()
        for raw in initial:
            j = _clone_job(raw)
            self._jobs[j["jobId"]] = j

    def list(self) -> List[Dict[str, Any]]:
        return [_clone_job(j) for j in sorted(self._jobs.values(), key=lambda x: x.get("createdAt", 0), reverse=True)]

    def list_pending_cleanup(self) -> List[Dict[str, Any]]:
        return [j for j in self.list() if j.get("pendingCleanup") and j.get("endpoint")]

    def get(self, job_id: str) -> Optional[Dict[str, Any]]:
        j = self._jobs.get(job_id)
        return _clone_job(j) if j else None

    def has_active(self) -> bool:
        return any(j.get("status") in _ACTIVE_JOB_STATES for j in self._jobs.values())

    def dismiss_cleanup(self, job_id: str) -> bool:
        j = self._jobs.get(job_id)
        if not j or not j.get("pendingCleanup"):
            return False
        j["pendingCleanup"] = False
        j["updatedAt"] = now_ms()
        self._emit(j)
        return True

    def clear_cleanup_by_endpoint(self, endpoint: str) -> None:
        for j in self._jobs.values():
            if j.get("endpoint") == endpoint and j.get("pendingCleanup"):
                j["pendingCleanup"] = False
                j["updatedAt"] = now_ms()
                self._emit(j)

    def create(
        self,
        *,
        script_path: str,
        args: Optional[List[str]] = None,
        candidates: Optional[List[Dict[str, Any]]] = None,
        queue_mode: str = "fallback",
        poll_interval_sec: int = 45,
        max_wait_min: int = 60,
        uploads: Optional[List[Dict[str, Any]]] = None,
        outputs: Optional[List[Dict[str, Any]]] = None,
        keep: bool = False,
        keep_on_error: bool = False,
        session_name: Optional[str] = None,
        env_vars: Optional[Dict[str, str]] = None,
    ) -> Dict[str, Any]:
        abs_script = os.path.abspath(os.path.expanduser(script_path))
        if not os.path.isfile(abs_script):
            raise FileNotFoundError(f"Script file not found (aborted before allocating VM): {abs_script}")
        norm_uploads = uploads or []
        for up in norm_uploads:
            abs_up = os.path.abspath(os.path.expanduser(up["localPath"]))
            if not os.path.isfile(abs_up):
                raise FileNotFoundError(f"Upload file not found (aborted before allocating VM): {abs_up}")

        jid = f"job-{uuid.uuid4().hex[:8]}"
        sname = (session_name or "").strip()[:40] or f"job-{uuid.uuid4().hex[:6]}"
        cands = normalize_candidates(candidates) or [{"gpu": "T4"}, {"cpu": True}]
        ts = now_ms()
        job: Dict[str, Any] = {
            "jobId": jid,
            "sessionName": sname,
            "scriptPath": abs_script,
            "args": list(args or []),
            "candidates": cands,
            "queueMode": "queue" if queue_mode == "queue" else "fallback",
            "uploads": [dict(u) for u in norm_uploads],
            "outputs": [dict(o) for o in (outputs or [])],
            "keep": bool(keep),
            "keepOnError": bool(keep_on_error),
            "status": "queued",
            "createdAt": ts,
            "updatedAt": ts,
            "downloadedFiles": [],
            "savedImages": [],
            "logTail": [],
        }
        self._jobs[jid] = job
        self._emit(job)
        t = asyncio.create_task(self._run_job(jid, poll_interval_sec, max_wait_min, env_vars), name=f"job-{jid}")
        self._tasks.add(t)
        t.add_done_callback(self._tasks.discard)
        return _clone_job(job)

    def cancel(self, job_id: str) -> bool:
        job = self._jobs.get(job_id)
        if not job or job.get("status") in _TERMINAL_JOB_STATES:
            return False
        if job.get("queueId"):
            self._queues.cancel(job["queueId"], reason="job_cancelled")
        was_running = bool(job.get("runId") and job.get("status") in ("uploading", "executing", "downloading", "stopping"))
        job["status"] = "cancelled"
        job["finishedAt"] = now_ms()
        job["updatedAt"] = now_ms()
        self._push_log(job, "Job cancelled by user; interrupting and releasing VM." if was_running else "Job cancelled by user.")
        self._emit(job)
        self._resolve_waiters(job)
        if job.get("runId") and job.get("sessionName"):
            asyncio.create_task(self._interrupt(job["sessionName"]))
        return True

    async def wait_for_terminal(self, job_id: str, timeout_sec: float = 900.0) -> Dict[str, Any]:
        cur = self._jobs.get(job_id)
        if not cur:
            raise KeyError(f"Job not found: {job_id}")
        if cur.get("status") in _TERMINAL_JOB_STATES:
            return _clone_job(cur)
        fut: asyncio.Future[Dict[str, Any]] = asyncio.get_running_loop().create_future()
        self._waiters.setdefault(job_id, []).append(fut)
        try:
            return _clone_job(await asyncio.wait_for(fut, timeout=timeout_sec))
        except asyncio.TimeoutError:
            j = self._jobs.get(job_id)
            if j:
                return _clone_job(j)
            raise KeyError(f"Job disappeared: {job_id}")
        finally:
            lst = self._waiters.get(job_id)
            if lst and fut in lst:
                lst.remove(fut)
                if not lst:
                    self._waiters.pop(job_id, None)

    async def shutdown(self) -> None:
        pending = [t for t in self._tasks if not t.done()]
        for t in pending:
            t.cancel()
        if pending:
            await asyncio.gather(*pending, return_exceptions=True)

    @staticmethod
    def _push_log(job: Dict[str, Any], line: str) -> None:
        from datetime import datetime, timezone

        ts = datetime.now(timezone.utc).strftime("%H:%M:%S")
        job["logTail"].append(f"[{ts}] {line}")
        if len(job["logTail"]) > _MAX_JOB_LOGS:
            job["logTail"] = job["logTail"][-_MAX_JOB_LOGS:]

    def _emit(self, job: Dict[str, Any]) -> None:
        self._persist(self.list())
        self._on_update(_clone_job(job))

    def _resolve_waiters(self, job: Dict[str, Any]) -> None:
        for fut in self._waiters.pop(job["jobId"], []):
            if not fut.done():
                fut.set_result(_clone_job(job))

    async def _run_job(
        self,
        job_id: str,
        poll_interval_sec: int,
        max_wait_min: int,
        env_vars: Optional[Dict[str, str]],
    ) -> None:
        job = self._jobs.get(job_id)
        if not job:
            return
        allocated: Optional[Dict[str, Any]] = None
        failed = False
        try:
            job["status"] = "provisioning"
            self._push_log(job, f"Queueing runtime ({job['queueMode']}) for {job['scriptPath']}...")
            q = self._queues.enqueue(
                name=job["sessionName"],
                candidates=job["candidates"],
                mode=job["queueMode"],
                poll_interval_sec=poll_interval_sec,
                max_wait_min=max_wait_min,
                bound_job_id=job_id,
            )
            job["queueId"] = q["queueId"]
            self._emit(job)

            final_q = await self._queues.wait_for_terminal(q["queueId"], timeout_sec=6 * 3600.0)
            if final_q.get("status") in ("running", "queued"):
                self._queues.cancel(q["queueId"], reason="job_wait_timeout")
            # Capture allocated BEFORE checking cancellation so finally ALWAYS stops a billed VM.
            if final_q.get("status") == "succeeded" and isinstance(final_q.get("allocatedSession"), dict):
                allocated = dict(final_q["allocatedSession"])
                job["endpoint"] = allocated["endpoint"]
                job["pendingCleanup"] = True
            if job["status"] == "cancelled":
                return
            if final_q.get("status") != "succeeded" or not allocated:
                raise RuntimeError(final_q.get("error") or f"Provisioning did not succeed ({final_q.get('status')}).")

            job["pendingCleanup"] = not job["keep"]
            self._push_log(job, f"Allocated {allocated.get('hardwareLabel')} ({allocated.get('shapeLabel')}) [{allocated['name']}].")
            self._emit(job)

            if job["uploads"]:
                if job["status"] == "cancelled":
                    return
                job["status"] = "uploading"
                self._emit(job)
                for up in job["uploads"]:
                    if job["status"] == "cancelled":
                        return
                    self._push_log(job, f"Uploading {up['localPath']} -> {up['remotePath']}")
                    ur = await self._upload(allocated["name"], up["localPath"], up["remotePath"])
                    if not ur.get("ok"):
                        raise RuntimeError(f"Upload failed ({up['remotePath']}): {ur.get('error')}")

            if job["status"] == "cancelled":
                return
            job["status"] = "executing"
            run_id = f"run-{uuid.uuid4().hex[:8]}"
            job["runId"] = run_id
            self._push_log(job, f"Executing {job['scriptPath']} (runId={run_id})...")
            self._emit(job)

            exec_res = await self._execute_file(
                session_name=allocated["name"],
                run_id=run_id,
                file_path=job["scriptPath"],
                argv=job["args"] or None,
                env_vars=env_vars,
                origin="job",
            )
            if job["status"] == "cancelled":
                return
            job["exitCode"] = exec_res.get("exitCode")
            job["savedImages"] = list(exec_res.get("savedImages") or [])
            job["outputNotebook"] = exec_res.get("outputNotebook")
            if not exec_res.get("ok"):
                failed = True
                job["error"] = exec_res.get("error") or f"Script exited with code {job['exitCode']}."
                self._push_log(job, f"Execution failed: {job['error']}")
            else:
                self._push_log(job, "Execution finished (exitCode=0).")

            if job["outputs"]:
                if job["status"] == "cancelled":
                    return
                job["status"] = "downloading"
                self._emit(job)
                for out in job["outputs"]:
                    if job["status"] == "cancelled":
                        return
                    self._push_log(job, f"Downloading {out['remotePath']}{' (tar.gz)' if out.get('tarGz') else ''} -> {out['localPath']}")
                    dr = await self._download(allocated["name"], out["remotePath"], out["localPath"], bool(out.get("tarGz")))
                    if dr.get("ok") and dr.get("localPath"):
                        job["downloadedFiles"].append(dr["localPath"])
                    else:
                        self._push_log(job, f"Download warning ({out['remotePath']}): {dr.get('error')}")
                        if not failed:
                            failed = True
                            job["error"] = f"Artifact download failed for {out['remotePath']}: {dr.get('error')}"
        except asyncio.CancelledError:
            raise
        except BaseException as exc:
            if job["status"] != "cancelled":
                failed = True
                job["error"] = redact_secrets(str(exc))
                self._push_log(job, f"Error: {job['error']}")
        finally:
            was_cancelled = job["status"] == "cancelled"
            # User cancellation ALWAYS force-stops billed VMs (ignoring keep / keepOnError).
            should_keep = bool(allocated and not was_cancelled and (job["keep"] or (job["keepOnError"] and failed)))
            if allocated and not should_keep:
                if not was_cancelled:
                    job["status"] = "stopping"
                self._push_log(job, f"Stopping VM '{allocated['name']}'...")
                self._emit(job)
                try:
                    await self._stop_session(allocated["name"], f"job_{job_id}_cancelled" if was_cancelled else f"job_{job_id}_done")
                    job["pendingCleanup"] = False
                    self._push_log(job, f"VM '{allocated['name']}' released.")
                except BaseException as stop_err:
                    self._push_log(job, f"Failed to stop VM '{allocated['name']}': {redact_secrets(str(stop_err))}")
                    self._on_alert("error", "job_stop_failed", f"Job '{job_id}' failed to stop VM '{allocated['name']}': {redact_secrets(str(stop_err))}")
            elif allocated and should_keep:
                job["pendingCleanup"] = False
                self._push_log(job, f"Keeping VM '{allocated['name']}' alive per job settings.")
            job["status"] = "cancelled" if was_cancelled else "failed" if failed else "completed"
            job["finishedAt"] = now_ms()
            job["updatedAt"] = now_ms()
            self._emit(job)
            self._resolve_waiters(job)


class RuntimeEngine:
    """Single asyncio owner of Colab Slide state, schedulers, persistence, and event stream."""

    def __init__(
        self,
        emit_event: Callable[[str, Dict[str, Any]], None],
        *,
        adapter: Optional[ColabAdapter] = None,
        store: Optional[SlideStore] = None,
        disable_loops: bool = False,
    ) -> None:
        self._emit = emit_event
        self.adapter = adapter or ColabAdapter()
        self.store = store or SlideStore()
        self.io_pool = ThreadPoolExecutor(max_workers=8, thread_name_prefix="cs-io")
        self.exec_pool = ThreadPoolExecutor(max_workers=8, thread_name_prefix="cs-exec")
        self._disable_loops = disable_loops

        self.settings: Dict[str, Any] = self.store.load_settings()
        self.ccu_history: List[Dict[str, Any]] = self.store.load_ccu_history()
        self.profiles: List[Dict[str, Any]] = self.store.load_profiles()
        self.bindings: Dict[str, Dict[str, Any]] = self.store.load_bindings()
        self.usage: Dict[str, Any] = {"ok": False}
        self.diagnostics: Optional[Dict[str, Any]] = None
        self.sessions: Dict[str, Dict[str, Any]] = {}
        self.orphans: List[Dict[str, Any]] = []
        self.probes: Dict[str, Dict[str, Any]] = {}
        self.alerts: List[Dict[str, Any]] = []

        self._actors: Dict[str, SessionActor] = {}
        self._probe_in_flight: Dict[str, asyncio.Task[Dict[str, Any]]] = {}
        self._stop_in_flight: Dict[str, asyncio.Task[Dict[str, Any]]] = {}
        self._assign_snapshots: Dict[str, Dict[str, Any]] = {}
        self._sync_epoch = 0
        self._control_in_flight = False
        self._probe_loop_in_flight = False
        self._last_probe_at = 0
        self._last_viewer_poll_at = now_ms()
        self._last_low_ccu_alert_at = 0
        self._auto_stop_triggered = False
        self._loop_task: Optional[asyncio.Task[None]] = None
        self._bg_tasks: Set[asyncio.Task[None]] = set()
        self._stopping = False

        self.keep_alive = KeepAliveScheduler(
            get_session_status=lambda n: self.sessions[n]["status"] if n in self.sessions else "missing",
            ping=self.keepalive_ping,
            stop_session=lambda n, r: self.stop_session(name=n, reason=r),
            get_defaults=lambda: {
                "mode": self.settings["defaultKeepAliveMode"],
                "intervalMin": self.settings["defaultKeepAliveIntervalMin"],
                "maxHours": self.settings["defaultKeepAliveMaxHours"],
            },
            on_update=self._on_keepalive_update,
            on_alert=self.push_alert,
            persist=self.store.save_keepalive,
        )
        self.keep_alive.hydrate(self.store.load_keepalive())

        self.queues = QueueScheduler(
            assign_once=self._assign_once_guarded,
            snapshot_endpoints=self._snapshot_endpoints,
            get_eligibility=lambda: {"gpus": self.usage.get("eligibleGpus"), "tpus": self.usage.get("eligibleTpus")},
            on_update=lambda q: self._emit("queue_updated", q),
            on_allocated=self._on_queue_allocated,
            on_late_allocated=self._on_late_allocated,
            on_alert=self.push_alert,
            on_log=lambda lvl, msg: self.store.append_log(lvl, "queue", msg),
            persist=self.store.save_queues,
        )
        self.queues.hydrate(self.store.load_queues())

        self.jobs = JobRunner(
            queues=self.queues,
            upload=lambda s, l, r: upload_file(self.io_pool, self.adapter, s, l, r),
            execute_file=self.execute_run,
            download=lambda s, r, l, tg: download_file(self.io_pool, self.adapter, s, r, l) if not tg else pack_and_download_dir(self.io_pool, self.adapter, self._get_actor(s), s, r, l),
            stop_session=lambda n, r: self.stop_session(name=n, reason=r),
            interrupt_session=lambda n: self._get_actor(n).interrupt(),
            on_update=lambda j: self._emit("job_updated", j),
            on_alert=self.push_alert,
            persist=self.store.save_jobs,
        )
        saved_jobs = self.store.load_jobs()
        for j in saved_jobs:
            if j.get("pendingCleanup") and j.get("endpoint"):
                self.push_alert("warning", "pending_cleanup_job", f"Previous job '{j['jobId']}' exited before stopping VM ({j['endpoint']}).")
        self.jobs.hydrate(saved_jobs)

        self.adapter.configure(
            auth_provider=self.settings["authProvider"],
            public_api=self.settings["publicApi"],
        )

    def start(self) -> None:
        if self._disable_loops or self._loop_task is not None:
            return
        self._loop_task = asyncio.create_task(self._scheduler_loop(), name="cs-main-loop")

    async def shutdown(self) -> None:
        self._stopping = True
        if self._loop_task and not self._loop_task.done():
            self._loop_task.cancel()
            await asyncio.gather(self._loop_task, return_exceptions=True)
        await self.queues.shutdown()
        await self.jobs.shutdown()
        for t in list(self._bg_tasks):
            t.cancel()
        if self._bg_tasks:
            await asyncio.gather(*self._bg_tasks, return_exceptions=True)
        for actor in list(self._actors.values()):
            actor.close_local_sync()
        self._actors.clear()
        self.io_pool.shutdown(wait=False, cancel_futures=True)
        self.exec_pool.shutdown(wait=False, cancel_futures=True)

    def touch_viewer(self) -> None:
        self._last_viewer_poll_at = now_ms()

    def _spawn_bg(self, coro: Awaitable[Any]) -> None:
        t = asyncio.create_task(coro)  # type: ignore[arg-type]
        self._bg_tasks.add(t)
        t.add_done_callback(self._bg_tasks.discard)

    def _has_active_work(self) -> bool:
        return bool(self.sessions) or self.queues.has_active() or self.jobs.has_active()

    async def _scheduler_loop(self) -> None:
        """Single unified asyncio ticker for control-plane sync (15s/60s/300s), probes, and keep-alive."""
        tick_count = 0
        while not self._stopping:
            await asyncio.sleep(5.0)
            tick_count += 1
            now = now_ms()
            # Keep-alive every 15s
            if tick_count % 3 == 0:
                self._spawn_bg(self.keep_alive.tick())
            # Probe every 10s check against probeIntervalSec
            if tick_count % 2 == 0:
                iv = int(self.settings.get("probeIntervalSec", 60))
                if iv > 0 and self.sessions and (now - self._last_probe_at) >= iv * 1000:
                    self._spawn_bg(self.probe_all_sessions())
            # Adaptive control-plane poll every 15s check: 15s active viewer / 60s active work / 300s idle
            if tick_count % 3 == 0:
                viewer_active = (now - self._last_viewer_poll_at) < 35_000
                gap = 15_000 if viewer_active else (60_000 if self._has_active_work() else 300_000)
                if now - int(self.usage.get("sampledAt") or 0) >= gap:
                    self._spawn_bg(self.refresh_control_plane())

    def _get_actor(self, name: str) -> SessionActor:
        actor = self._actors.get(name)
        if actor is None:
            actor = SessionActor(name, self.adapter, self._on_actor_event, io_pool=self.io_pool, exec_pool=self.exec_pool)
            self._actors[name] = actor
        return actor

    def _on_actor_event(self, event_type: str, data: Dict[str, Any]) -> None:
        if event_type == "exec_event":
            name = str(data.get("sessionName") or "")
            evt = data.get("event")
            s = self.sessions.get(name)
            if s is not None:
                if evt == "started":
                    s["status"] = "busy"
                    s["running"] = data.get("label") or "exec"
                    s["activeRunId"] = data.get("runId")
                    self._emit("session_updated", dict(s))
                elif evt in ("finished", "error"):
                    s["status"] = "idle"
                    s["running"] = None
                    s["activeRunId"] = None
                    self._emit("session_updated", dict(s))
                    if evt == "finished":
                        self.keep_alive.record_activity(name, "exec")
        self._emit(event_type, data)

    def _on_keepalive_update(self, name: str, st: Dict[str, Any]) -> None:
        if name in self.sessions:
            self.sessions[name]["keepAlive"] = st
        self._emit("keepalive_updated", {"sessionName": name, "keepAlive": st})

    def push_alert(self, level: str, code: str, message: str) -> None:
        alert = {"id": f"al-{uuid.uuid4().hex[:8]}", "level": level, "code": code, "message": redact_secrets(message), "timestamp": now_ms()}
        self.alerts.append(alert)
        if len(self.alerts) > _MAX_ALERTS:
            self.alerts = self.alerts[-_MAX_ALERTS:]
        self.store.append_log("error" if level == "error" else "warn" if level == "warning" else "info", code, message)
        self._emit("alert", alert)

    def _enrich_session(self, s: Dict[str, Any]) -> Dict[str, Any]:
        out = dict(s)
        name = out.get("name", "")
        if name in self.probes:
            out["probe"] = self.probes[name]
        ka = self.keep_alive.get(name)
        if ka:
            out["keepAlive"] = ka
        if name in self.bindings:
            out["notebookBinding"] = self.bindings[name]
        return out

    def _upsert_session(self, s: Dict[str, Any]) -> None:
        enriched = self._enrich_session(s)
        self.sessions[enriched["name"]] = enriched
        self._emit("session_updated", enriched)

    def get_overview(self) -> Dict[str, Any]:
        return {
            "usage": dict(self.usage),
            "ccuHistory": normalize_ccu_history(self.ccu_history, 240),
            "sessions": [self._enrich_session(s) for s in self.sessions.values()],
            "orphans": [dict(o) for o in self.orphans],
            "queues": self.queues.list(),
            "jobs": self.jobs.list(),
            "pendingCleanupJobs": self.jobs.list_pending_cleanup(),
            "profiles": [dict(p) for p in self.profiles],
            "settings": dict(self.settings),
            "diagnostics": dict(self.diagnostics) if self.diagnostics else None,
            "alerts": list(self.alerts[-15:]),
            "serverTime": now_ms(),
        }

    async def _run_io(self, fn: Callable[..., Any], *args: Any, **kwargs: Any) -> Any:
        loop = asyncio.get_running_loop()
        return await loop.run_in_executor(self.io_pool, lambda: fn(*args, **kwargs))

    async def _snapshot_endpoints(self) -> Optional[List[str]]:
        res = await self._run_io(self.adapter.list_endpoints)
        return res.get("endpoints") if res.get("ok") and isinstance(res.get("endpoints"), list) else None

    def _clear_session_binding(self, name: str) -> None:
        if name in self.bindings:
            self.bindings.pop(name, None)
            self.store.save_bindings(self.bindings)

    async def _assign_once_guarded(
        self,
        name: str,
        candidate: Dict[str, Any],
        before_endpoints: Optional[List[str]],
        nbh_key: str,
        timeout_sec: float = 90.0,
    ) -> Dict[str, Any]:
        pre_owners = {s["endpoint"]: s["name"] for s in self.sessions.values() if s.get("endpoint")}
        snap = {
            "beforeEndpoints": set(before_endpoints or []),
            "preOwners": pre_owners,
        }
        self._assign_snapshots[nbh_key] = snap
        cancel_flag = threading.Event()
        loop = asyncio.get_running_loop()
        io_fut = loop.run_in_executor(
            self.io_pool,
            lambda: self.adapter.assign_once(
                name=name,
                gpu=candidate.get("gpu"),
                tpu=candidate.get("tpu"),
                high_mem=bool(candidate.get("highMem", False)),
                before_endpoints=before_endpoints,
                notebook_hash=nbh_key,
                cancel_flag=cancel_flag,
            ),
        )
        try:
            res = await asyncio.wait_for(asyncio.shield(io_fut), timeout=timeout_sec)
        except asyncio.TimeoutError:
            cancel_flag.set()
            self._assign_snapshots.pop(nbh_key, None)
            lbl = format_candidate_label(candidate)
            self.store.append_log("warn", "queue", f"Assign {nbh_key} ({lbl}) timed out after {int(timeout_sec)}s; watching thread for late allocation.")

            async def _watch_timed_out() -> None:
                try:
                    late_res = await io_fut
                except BaseException as exc:
                    self.store.append_log("warn", "queue", f"Timed-out assign {nbh_key} settled with error: {redact_secrets(str(exc))}")
                    return
                if isinstance(late_res, dict) and late_res.get("ok") and isinstance(late_res.get("session"), dict):
                    sess = late_res["session"]
                    self.store.append_log("warn", "queue", f"Timed-out assign {nbh_key} late-allocated {sess.get('endpoint')}; auto-stopping.")
                    await self._on_late_allocated(
                        {"queueId": nbh_key.split(":")[0], "name": name},
                        dict(sess),
                        {"beforeEndpoints": list(snap["beforeEndpoints"]), "notebookHash": nbh_key, "snap": snap},
                        reason="assign_timeout_late_alloc",
                    )
                else:
                    kind = late_res.get("errorKind", "other") if isinstance(late_res, dict) else "other"
                    self.store.append_log("info", "queue", f"Timed-out assign {nbh_key} settled ({kind}).")

            self._spawn_bg(_watch_timed_out())
            return {
                "ok": False,
                "errorKind": "timeout",
                "error": f"{lbl} allocation timed out ({int(timeout_sec)}s); late completion will auto-stop.",
            }
        except BaseException:
            cancel_flag.set()
            self._assign_snapshots.pop(nbh_key, None)
            raise
        if not res.get("ok"):
            self._assign_snapshots.pop(nbh_key, None)
        return res

    async def _on_queue_allocated(self, task: Dict[str, Any], session: Dict[str, Any]) -> None:
        for c in task.get("candidates", []):
            self._assign_snapshots.pop(f"{task['queueId']}:{c['label']}", None)
        self._assign_snapshots.pop(session["name"], None)
        self._sync_epoch += 1
        self._last_probe_at = now_ms()
        self._upsert_session(session)

        pmeta = task.get("profileMeta") or {}
        ka = pmeta.get("keepAlive")
        if isinstance(ka, dict) and ka.get("enabled"):
            self.keep_alive.configure(
                session["name"],
                enabled=True,
                mode=ka.get("mode"),
                interval_min=ka.get("intervalMin"),
                max_hours=ka.get("maxHours"),
                stop_on_expire=ka.get("stopOnExpire"),
            )
        startup = pmeta.get("startupScript")
        if isinstance(startup, str) and startup and os.path.isfile(os.path.expanduser(startup)):
            self._spawn_bg(
                self.execute_run(
                    session_name=session["name"],
                    run_id=f"init-{uuid.uuid4().hex[:6]}",
                    file_path=os.path.abspath(os.path.expanduser(startup)),
                    argv=pmeta.get("args") or None,
                    env_vars=normalize_env_map(pmeta.get("envVars")),
                    origin="job",
                )
            )
        self._spawn_bg(self.refresh_control_plane())
        self._spawn_bg(self._delayed_initial_probe(session["name"]))

    async def _delayed_initial_probe(self, name: str) -> None:
        await asyncio.sleep(2.5)
        if name not in self.sessions:
            return
        snap = await self.probe_session(name)
        if not snap.get("ok") and not snap.get("skipped"):
            await asyncio.sleep(6.0)
            if name in self.sessions:
                await self.probe_session(name)

    async def _on_late_allocated(
        self,
        task: Dict[str, Any],
        session: Dict[str, Any],
        meta: Dict[str, Any],
        *,
        reason: str = "queue_cancelled_late_alloc",
    ) -> None:
        key = meta.get("notebookHash") or session["name"]
        snap = self._assign_snapshots.pop(key, None) or meta.get("snap")
        self._sync_epoch += 1
        ep = session["endpoint"]
        active_owner = next((s for s in self.sessions.values() if s.get("endpoint") == ep), None)
        existed_before = bool(
            (meta.get("beforeEndpoints") and ep in meta["beforeEndpoints"])
            or (snap and (ep in snap["beforeEndpoints"] or ep in snap["preOwners"]))
        )
        owned_by_other = bool(active_owner and active_owner["name"] != session["name"])
        if active_owner and (existed_before or owned_by_other):
            self.store.append_log("warn", "queue", f"Skipped late-alloc stop for {task['queueId']} ({ep}): owned by '{active_owner['name']}'.")
            return
        self.store.append_log("warn", "queue", f"Late allocation ({reason}) for {task['queueId']} ({ep}); auto-stopping.")
        res = await self.stop_session(name=session["name"], endpoint=ep, reason=reason)
        if res.get("ok"):
            self.push_alert("info", "late_alloc_stopped", f"Late allocation ({reason}) for '{task['name']}' ({ep}) auto-stopped.")
        else:
            self._upsert_session(session)
            self.push_alert("error", "late_alloc_leak", f"Late allocation ({reason}) auto-stop FAILED for '{task['name']}' ({ep}): {res.get('error')}")
        self._spawn_bg(self.refresh_control_plane())

    async def refresh_control_plane(self) -> Dict[str, Any]:
        if self._control_in_flight:
            return {"usage": self.usage, "sessions": list(self.sessions.values()), "orphans": self.orphans}
        self._control_in_flight = True
        epoch_start = self._sync_epoch
        try:
            usage_res, sync_res = await asyncio.gather(
                self._run_io(self.adapter.get_usage),
                self._run_io(self.adapter.sync_sessions),
                return_exceptions=True,
            )
            if isinstance(usage_res, BaseException):
                usage_res = {"ok": False, "error": redact_secrets(str(usage_res))}
            if isinstance(sync_res, BaseException):
                sync_res = {"ok": False, "error": redact_secrets(str(sync_res)), "sessions": [], "orphans": [], "pruned": []}

            self.usage = {**usage_res, "sampledAt": usage_res.get("sampledAt") or now_ms()}
            self._emit("usage_updated", dict(self.usage))

            latest_sample: Optional[Dict[str, Any]] = None
            if usage_res.get("ok") and isinstance(usage_res.get("balance"), (int, float)) and isinstance(usage_res.get("rateHourly"), (int, float)):
                sample = {
                    "timestamp": now_ms(),
                    "balance": float(usage_res["balance"]),
                    "rateHourly": float(usage_res["rateHourly"]),
                    "assignmentsCount": int(usage_res.get("assignmentsCount") or 0),
                }
                last = self.ccu_history[-1] if self.ccu_history else None
                if (
                    not last
                    or last["balance"] != sample["balance"]
                    or last["rateHourly"] != sample["rateHourly"]
                    or last["assignmentsCount"] != sample["assignmentsCount"]
                    or sample["timestamp"] < last["timestamp"]
                    or sample["timestamp"] - last["timestamp"] >= 5 * 60_000
                ):
                    if last and sample["timestamp"] <= last["timestamp"]:
                        self.ccu_history = normalize_ccu_history([*self.ccu_history, sample], MAX_CCU_SAMPLES)
                    else:
                        self.ccu_history = [*self.ccu_history, sample][-MAX_CCU_SAMPLES:]
                    latest_sample = sample
                    self.store.append_ccu_sample(sample)
                await self._evaluate_low_ccu_guard(sample["balance"], sample["assignmentsCount"])

            if sync_res.get("ok"):
                if epoch_start != self._sync_epoch:
                    self.store.append_log("info", "sync", "Discarded stale sync_sessions snapshot.")
                    return {"usage": self.usage, "sessions": list(self.sessions.values()), "orphans": self.orphans}
                # Overlay live actor busy state
                seen: Set[str] = set()
                for s in sync_res.get("sessions", []):
                    name = s["name"]
                    actor = self._actors.get(name)
                    if actor and actor.is_busy:
                        s["status"] = "busy"
                        s["running"] = actor.busy_label or "busy"
                        s["activeRunId"] = actor.active_run_id
                    seen.add(name)
                    self._upsert_session(s)
                for old_name in list(self.sessions.keys()):
                    if old_name not in seen:
                        self.sessions.pop(old_name, None)
                        self.probes.pop(old_name, None)
                        self.keep_alive.remove_session(old_name)
                        self._clear_session_binding(old_name)
                        actor = self._actors.pop(old_name, None)
                        if actor:
                            actor.close_local_sync()
                        self.store.append_log("info", "session", f"Pruned missing session '{old_name}'")
                        self._emit("session_removed", {"name": old_name})
                for p in sync_res.get("pruned", []):
                    self._clear_session_binding(p)
                    actor = self._actors.pop(p, None)
                    if actor:
                        actor.close_local_sync()
                    self.push_alert("info", "session_pruned", f"Session '{p}' is no longer active on Colab backend.")
                self.orphans = list(sync_res.get("orphans") or [])
                delta: Dict[str, Any] = {"orphans": [dict(o) for o in self.orphans], "serverTime": now_ms()}
                if latest_sample:
                    delta["latestCcuSample"] = latest_sample
                self._emit("overview_updated", delta)
            elif sync_res.get("error"):
                self.push_alert("error", "sync_error", f"Failed to sync Colab sessions: {sync_res['error']}")

            return {"usage": self.usage, "sessions": list(self.sessions.values()), "orphans": self.orphans}
        finally:
            self._control_in_flight = False

    async def _evaluate_low_ccu_guard(self, balance: float, assignments: int) -> None:
        if balance < self.settings["lowCcuWarnThreshold"]:
            if now_ms() - self._last_low_ccu_alert_at > 10 * 60_000:
                self._last_low_ccu_alert_at = now_ms()
                self.push_alert("warning", "low_ccu", f"Low Colab CCU balance: {balance:.2f} (threshold {self.settings['lowCcuWarnThreshold']}).")
        if self.settings["lowCcuAutoStopEnabled"] and assignments > 0 and balance <= self.settings["lowCcuAutoStopThreshold"] and not self._auto_stop_triggered:
            self._auto_stop_triggered = True
            self.push_alert("error", "low_ccu_autostop", f"CCU ({balance:.2f}) hit auto-stop threshold; cancelling queues and stopping all VMs.")
            self.queues.cancel_all("low_ccu_autostop")
            self.keep_alive.disable_all("low_ccu_autostop")
            await self.stop_all("low_ccu_autostop")
        elif balance > self.settings["lowCcuAutoStopThreshold"]:
            self._auto_stop_triggered = False

    async def probe_session(self, name: str) -> Dict[str, Any]:
        if name in self._probe_in_flight:
            return await self._probe_in_flight[name]

        async def _run() -> Dict[str, Any]:
            started = now_ms()
            actor = self._get_actor(name)
            res = await run_probe(self.adapter, actor, name, prefer_ssh=bool(self.settings["preferSshProbe"]))
            prev = self.probes.get(name)
            if res.get("skipped") and prev and prev.get("metrics"):
                snap = {**prev, "skipped": True, "reason": res.get("reason"), "sshWarning": res.get("sshWarning"), "sshErrorKind": res.get("sshErrorKind")}
            else:
                snap = res
            self.store.append_log(
                "info" if (snap.get("ok") or snap.get("skipped")) else "warn",
                "probe",
                f"{name} via={res.get('source', '?')} ok={res.get('ok')} {now_ms() - started}ms",
            )
            self.probes[name] = snap
            if name in self.sessions:
                self.sessions[name]["probe"] = snap
                self._emit("probe_updated", {"sessionName": name, "probe": snap})
            if res.get("ok") and res.get("source"):
                self.keep_alive.record_activity(name, res["source"])
            return snap

        task = asyncio.create_task(_run())
        self._probe_in_flight[name] = task
        try:
            return await task
        finally:
            if self._probe_in_flight.get(name) is task:
                self._probe_in_flight.pop(name, None)

    async def probe_all_sessions(self) -> None:
        if self._probe_loop_in_flight:
            return
        self._probe_loop_in_flight = True
        self._last_probe_at = now_ms()
        try:
            await asyncio.gather(*(self.probe_session(n) for n in list(self.sessions.keys())), return_exceptions=True)
        finally:
            self._probe_loop_in_flight = False

    async def keepalive_ping(self, name: str, mode: str) -> Dict[str, Any]:
        if mode == "ssh":
            cfg = self.adapter.get_config()
            res = await run_ssh_command(
                name,
                "true",
                auth_provider=cfg["authProvider"],
                config_path=self.adapter.config_path,
                public_api=cfg["publicApiOverride"],
                colab_bin=cfg["colabBin"],
                timeout_sec=15.0,
            )
            return {**res, "mode": "ssh", "sessionName": name}
        res = await self._get_actor(name).run_silent("pass", origin="keepalive", timeout_sec=15.0)
        return {**res, "mode": "kernel", "sessionName": name}

    async def stop_session(self, *, name: Optional[str] = None, endpoint: Optional[str] = None, reason: str = "user_requested") -> Dict[str, Any]:
        key = name or endpoint or ""
        if key and key in self._stop_in_flight:
            return await self._stop_in_flight[key]

        async def _do_stop() -> Dict[str, Any]:
            self._sync_epoch += 1

            def _shutdown_actor(n: str, _s: Any) -> None:
                actor = self._actors.pop(n, None)
                if actor:
                    actor.shutdown_remote_sync()

            res = await self._run_io(
                self.adapter.stop_session,
                name=name,
                endpoint=endpoint,
                shutdown_kernel_fn=_shutdown_actor,
                reason=reason,
            )
            if res.get("ok"):
                cleared_names: Set[str] = set()
                if name:
                    cleared_names.add(name)
                if endpoint:
                    for sn, sv in list(self.sessions.items()):
                        if sv.get("endpoint") == endpoint:
                            cleared_names.add(sn)
                for cn in cleared_names:
                    self.sessions.pop(cn, None)
                    self.probes.pop(cn, None)
                    self.keep_alive.remove_session(cn)
                    self._clear_session_binding(cn)
                    self._emit("session_removed", {"name": cn})
                if endpoint:
                    self.orphans = [o for o in self.orphans if o.get("endpoint") != endpoint]
                    self.jobs.clear_cleanup_by_endpoint(endpoint)
                    self._emit("overview_updated", {"orphans": [dict(o) for o in self.orphans], "serverTime": now_ms()})
                if res.get("endpoint"):
                    self.jobs.clear_cleanup_by_endpoint(res["endpoint"])
                self.store.append_log(
                    "info",
                    "session",
                    f"Stopped name={name or '-'} endpoint={res.get('endpoint') or endpoint or '-'} reason={reason}",
                )
            else:
                self.store.append_log(
                    "warn",
                    "session",
                    f"Stop failed name={name or '-'} endpoint={endpoint or '-'} reason={reason}: {res.get('error')}",
                )
            return res

        task = asyncio.create_task(_do_stop())
        if key:
            self._stop_in_flight[key] = task
        try:
            return await task
        finally:
            if key and self._stop_in_flight.get(key) is task:
                self._stop_in_flight.pop(key, None)

    async def stop_all(self, reason: str = "stop_all") -> Dict[str, Any]:
        self._sync_epoch += 1
        stopped: List[str] = []
        errors: List[str] = []
        for s in list(self.sessions.values()):
            r = await self.stop_session(name=s["name"], reason=reason)
            (stopped.append(s["name"]) if r.get("ok") else errors.append(str(r.get("error"))))
        for o in list(self.orphans):
            r = await self.stop_session(endpoint=o["endpoint"], reason=reason)
            (stopped.append(o["endpoint"]) if r.get("ok") else errors.append(str(r.get("error"))))
        if not errors:
            self.orphans = []
        self.store.append_log("info" if not errors else "warn", "session", f"stop_all reason={reason} stopped={len(stopped)} errors={len(errors)}")
        self._spawn_bg(self.refresh_control_plane())
        return {"ok": len(errors) == 0, "stopped": stopped, "errors": errors}

    async def adopt_orphan(self, endpoint: str, name: Optional[str] = None) -> Dict[str, Any]:
        self._sync_epoch += 1
        res = await self._run_io(self.adapter.adopt_orphan, endpoint, name)
        if res.get("ok") and isinstance(res.get("session"), dict):
            self.orphans = [o for o in self.orphans if o.get("endpoint") != endpoint]
            self._upsert_session(res["session"])
            self._emit("overview_updated", {"orphans": [dict(o) for o in self.orphans], "serverTime": now_ms()})
        return res

    async def execute_run(
        self,
        *,
        session_name: str,
        run_id: str,
        code: Optional[str] = None,
        file_path: Optional[str] = None,
        cell_id: Optional[str] = None,
        argv: Optional[List[str]] = None,
        env_vars: Optional[Dict[str, str]] = None,
        origin: str = "sidebar",
        timeout_sec: Optional[float] = None,
        output_notebook: bool = True,
        log_history: bool = True,
    ) -> Dict[str, Any]:
        actor = self._get_actor(session_name)
        return await actor.execute(
            run_id=run_id,
            code=code,
            file_path=file_path,
            cell_id=cell_id,
            origin=origin,
            env_vars=env_vars,
            argv=argv,
            timeout_sec=timeout_sec,
            output_notebook=output_notebook,
            save_images_dir=self.store.images_dir,
            log_history=log_history,
        )

    def resolve_profile_params(self, profile_ref: Optional[str]) -> Optional[Dict[str, Any]]:
        if not profile_ref:
            return None
        return self.store.find_profile(profile_ref)

    def upsert_profile(self, raw: Dict[str, Any]) -> Dict[str, Any]:
        prof = self.store.upsert_profile(raw)
        self.profiles = self.store.load_profiles()
        self._emit("profile_updated", {"profiles": [dict(p) for p in self.profiles]})
        return prof

    def delete_profile(self, identifier: str) -> bool:
        ok = self.store.delete_profile(identifier)
        if ok:
            self.profiles = self.store.load_profiles()
            self._emit("profile_updated", {"profiles": [dict(p) for p in self.profiles]})
        return ok

    async def update_settings(self, patch: Dict[str, Any]) -> Dict[str, Any]:
        self.settings = normalize_settings_patch(self.settings, patch)
        self.store.save_settings(self.settings)
        await self._run_io(
            self.adapter.configure,
            auth_provider=self.settings["authProvider"],
            public_api=self.settings["publicApi"],
        )
        self._emit("settings_updated", dict(self.settings))
        return dict(self.settings)

    async def refresh_diagnostics(self, check_tokeninfo: bool = True) -> Dict[str, Any]:
        res = await self._run_io(self.adapter.diagnostics, check_tokeninfo)
        res["checkedAt"] = now_ms()
        self.diagnostics = res
        self._emit("diagnostics_updated", res)
        return res

    async def notebook_open(self, *, session_name: str, location: str = "scratch", path: Optional[str] = None) -> Dict[str, Any]:
        if location == "remote":
            if not path:
                return {"ok": False, "error": "Remote notebook path is required."}
            res = await read_remote_notebook(self.io_pool, self.adapter, session_name, path)
            if res.get("ok"):
                self.bindings[session_name] = {"location": "remote", "path": res["path"], "hash": res["hash"], "mtimeMs": res["mtimeMs"]}
                self.store.save_bindings(self.bindings)
            return res
        if location == "local" and path:
            res = await self._run_io(read_local_notebook, path, create_if_missing=False, session_name=session_name)
            if res.get("ok"):
                self.bindings[session_name] = {"location": "local", "path": res["path"], "hash": res["hash"], "mtimeMs": res["mtimeMs"]}
                self.store.save_bindings(self.bindings)
            return res
        existing = self.bindings.get(session_name)
        if existing and existing.get("location") == "local" and existing.get("path") and os.path.isfile(existing["path"]):
            return await self._run_io(read_local_notebook, existing["path"], create_if_missing=False, session_name=session_name)
        if existing and existing.get("location") == "remote" and existing.get("path"):
            return await read_remote_notebook(self.io_pool, self.adapter, session_name, existing["path"])
        scratch = self.store.scratch_notebook_path(session_name)
        res = await self._run_io(read_local_notebook, scratch, create_if_missing=True, session_name=session_name)
        if res.get("ok"):
            self.bindings[session_name] = {"location": "local", "path": res["path"], "hash": res["hash"], "mtimeMs": res["mtimeMs"]}
            self.store.save_bindings(self.bindings)
        return res

    async def notebook_save(
        self,
        *,
        session_name: str,
        location: str,
        path: str,
        notebook: Dict[str, Any],
        expected_hash: Optional[str] = None,
        force: bool = False,
    ) -> Dict[str, Any]:
        if location == "remote":
            res = await write_remote_notebook(self.io_pool, self.adapter, session_name, path, notebook, expected_hash=expected_hash, force=force)
        else:
            res = await self._run_io(write_local_notebook, path, notebook, expected_hash=expected_hash, force=force)
        if res.get("ok"):
            self.bindings[session_name] = {"location": res["location"], "path": res["path"], "hash": res["hash"], "mtimeMs": res["mtimeMs"]}
            self.store.save_bindings(self.bindings)
        return res

    async def files_op(self, params: Dict[str, Any]) -> Dict[str, Any]:
        action = params.get("action")
        name = str(params["name"])
        target = str(params.get("path") or params.get("remotePath") or "")
        if action == "ls":
            res = await list_dir(self.io_pool, self.adapter, name, str(params.get("path", "content")))
        elif action == "upload":
            res = await upload_file(self.io_pool, self.adapter, name, str(params["localPath"]), str(params["remotePath"]))
        elif action == "download":
            if params.get("tarGz"):
                res = await pack_and_download_dir(self.io_pool, self.adapter, self._get_actor(name), name, str(params["remotePath"]), str(params["localPath"]))
            else:
                res = await download_file(self.io_pool, self.adapter, name, str(params["remotePath"]), str(params["localPath"]))
        elif action == "rm":
            res = await remove_file(self.io_pool, self.adapter, name, str(params["remotePath"]))
        else:
            return {"ok": False, "error": f"Unknown files action: {action}"}
        self.store.append_log("info" if res.get("ok") else "warn", "files", f"{action} {name} {target} ok={res.get('ok')}")
        return res

    async def export_log(self, name: str, output_path: str, lines: Optional[int] = None, event_type: Optional[str] = None) -> Dict[str, Any]:
        return await self._run_io(export_session_log, self.adapter, name, output_path, lines=lines, event_type=event_type)
