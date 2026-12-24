"""Persistent asyncio LF-JSONL Worker bridging the thin Node MCP gateway and Google Colab."""

from __future__ import annotations

import asyncio
import json
import os
import select
import sys
import threading
import traceback
from typing import Any, Dict
import uuid

# Reserve original stdout fd strictly for LF-delimited JSONL IPC frames.
_IPC_OUT = os.fdopen(os.dup(sys.stdout.fileno()), "wb", buffering=0)
sys.stdout = sys.stderr

_SCRIPT_DIR = os.path.dirname(os.path.abspath(__file__))
if _SCRIPT_DIR not in sys.path:
    sys.path.insert(0, _SCRIPT_DIR)

from protocol import redact_secrets  # noqa: E402
from schedulers import RuntimeEngine  # noqa: E402


class _AsyncFrameWriter:
    """Thread-safe LF-only JSONL frame writer."""

    def __init__(self) -> None:
        self._lock = threading.Lock()

    def send(self, payload: Dict[str, Any]) -> None:
        line = (json.dumps(payload, ensure_ascii=False, separators=(",", ":")) + "\n").encode("utf-8")
        with self._lock:
            _IPC_OUT.write(line)
            _IPC_OUT.flush()


_WRITER = _AsyncFrameWriter()


def _emit_event(event_type: str, data: Dict[str, Any]) -> None:
    _WRITER.send({"event": event_type, "data": data})


async def _dispatch_rpc(engine: RuntimeEngine, method: str, params: Dict[str, Any]) -> Any:
    if method == "health":
        return await engine._run_io(engine.adapter.health)
    if method == "touch_viewer":
        engine.touch_viewer()
        return {"ok": True}
    if method == "get_overview":
        if params.get("refresh"):
            await engine.refresh_control_plane()
        return engine.get_overview()
    if method == "refresh_control_plane":
        return await engine.refresh_control_plane()
    if method == "diagnostics":
        return await engine.refresh_diagnostics(bool(params.get("checkTokenInfo", True)))
    if method == "update_settings":
        return await engine.update_settings(dict(params.get("patch") or {}))
    # ---- profiles ----
    if method == "profile_list":
        return {"ok": True, "profiles": [dict(p) for p in engine.profiles]}
    if method == "profile_upsert":
        return {"ok": True, "profile": engine.upsert_profile(dict(params.get("profile") or {}))}
    if method == "profile_delete":
        return {"ok": engine.delete_profile(str(params.get("id") or ""))}
    # ---- queues ----
    if method == "queue_create":
        prof = engine.resolve_profile_params(params.get("profile"))
        candidates = params.get("candidates") or (prof["candidates"] if prof else [])
        mode = str(params.get("mode") or (prof["mode"] if prof else "fallback"))
        poll_iv = int(params.get("pollIntervalSec") if params.get("pollIntervalSec") is not None else (prof["pollIntervalSec"] if prof else 45))
        max_wait = int(params.get("maxWaitMin") if params.get("maxWaitMin") is not None else (prof["maxWaitMin"] if prof else 60))
        task = engine.queues.enqueue(
            name=params.get("name"),
            candidates=candidates,
            mode=mode,
            poll_interval_sec=poll_iv,
            max_wait_min=max_wait,
            profile_meta=prof,
        )
        return {"ok": True, "queue": task}
    if method == "queue_resume":
        q = engine.queues.resume(str(params["queueId"]))
        return {"ok": bool(q), "queue": q}
    if method == "queue_cancel":
        return {"ok": engine.queues.cancel(str(params["queueId"]))}
    if method == "queue_wait":
        q = await engine.queues.wait_for_terminal(str(params["queueId"]), float(params.get("timeoutSec", 600)))
        return {"ok": True, "queue": q}
    # ---- sessions ----
    if method == "adopt_orphan":
        return await engine.adopt_orphan(str(params["endpoint"]), params.get("name"))
    if method == "stop_session":
        return await engine.stop_session(
            name=params.get("name"),
            endpoint=params.get("endpoint"),
            reason=str(params.get("reason", "user_requested")),
        )
    if method == "stop_all":
        return await engine.stop_all(str(params.get("reason", "stop_all")))
    if method == "get_web_url":
        return await engine._run_io(engine.adapter.get_web_url, name=params.get("name"), endpoint=params.get("endpoint"))
    if method == "get_history":
        return {"ok": True, "events": await engine._run_io(engine.adapter.get_history, str(params["name"]), int(params.get("limit", 80)))}
    if method == "export_log":
        return await engine.export_log(
            str(params["name"]),
            str(params["outputPath"]),
            lines=params.get("lines"),
            event_type=params.get("eventType"),
        )
    if method == "probe":
        return await engine.probe_session(str(params["name"]))
    if method == "probe_all":
        await engine.probe_all_sessions()
        return {"ok": True}
    if method == "keepalive_configure":
        st = engine.keep_alive.configure(
            str(params["name"]),
            enabled=bool(params["enabled"]),
            mode=params.get("mode"),
            interval_min=params.get("intervalMin"),
            max_hours=params.get("maxHours"),
            stop_on_expire=params.get("stopOnExpire"),
        )
        return {"ok": True, "keepAlive": st}
    # ---- execution ----
    if method == "execute":
        return await engine.execute_run(
            session_name=str(params["name"]),
            run_id=str(params.get("runId") or f"run-{uuid.uuid4().hex[:8]}"),
            code=params.get("code"),
            file_path=params.get("filePath"),
            cell_id=params.get("cellId"),
            origin=str(params.get("origin", "sidebar")),
            env_vars=params.get("envVars"),
            argv=params.get("argv"),
            timeout_sec=params.get("timeoutSec"),
            output_notebook=bool(params.get("outputNotebook", True)),
            log_history=bool(params.get("logHistory", True)),
        )
    if method == "interrupt":
        return await engine._get_actor(str(params["name"])).interrupt()
    if method == "restart_kernel":
        return await engine._get_actor(str(params["name"])).restart_kernel()
    # ---- jobs ----
    if method == "job_create":
        prof = engine.resolve_profile_params(params.get("profile"))
        script_path = params.get("scriptPath") or (prof["startupScript"] if prof else None)
        if not script_path:
            raise ValueError("scriptPath is required (or specify a profile with startupScript).")
        job = engine.jobs.create(
            script_path=str(script_path),
            args=params.get("args") or (prof["args"] if prof else []),
            candidates=params.get("candidates") or (prof["candidates"] if prof else None),
            queue_mode=str(params.get("queueMode") or (prof["mode"] if prof else "fallback")),
            poll_interval_sec=int(params.get("pollIntervalSec") if params.get("pollIntervalSec") is not None else (prof["pollIntervalSec"] if prof else 45)),
            max_wait_min=int(params.get("maxWaitMin") if params.get("maxWaitMin") is not None else (prof["maxWaitMin"] if prof else 60)),
            uploads=params.get("uploads") or (prof["uploads"] if prof else []),
            outputs=params.get("outputs") or (prof["outputs"] if prof else []),
            keep=bool(params.get("keep", False)),
            keep_on_error=bool(params.get("keepOnError", False)),
            session_name=params.get("sessionName"),
            env_vars=params.get("envVars") or (prof["envVars"] if prof else None),
        )
        return {"ok": True, "job": job}
    if method == "job_cancel":
        return {"ok": engine.jobs.cancel(str(params["jobId"]))}
    if method == "job_wait":
        job = await engine.jobs.wait_for_terminal(str(params["jobId"]), float(params.get("timeoutSec", 900)))
        return {"ok": True, "job": job}
    if method == "job_dismiss_cleanup":
        return {"ok": engine.jobs.dismiss_cleanup(str(params["jobId"]))}
    # ---- files & notebooks ----
    if method == "files_op":
        return await engine.files_op(params)
    if method == "notebook_open":
        return await engine.notebook_open(
            session_name=str(params["sessionName"]),
            location=str(params.get("location", "scratch")),
            path=params.get("path"),
        )
    if method == "notebook_save":
        return await engine.notebook_save(
            session_name=str(params["sessionName"]),
            location=str(params.get("location", "local")),
            path=str(params["path"]),
            notebook=dict(params["notebook"]),
            expected_hash=params.get("expectedHash"),
            force=bool(params.get("force", False)),
        )
    # ---- misc ----
    if method == "log":
        engine.store.append_log(str(params.get("level", "info")), str(params.get("scope", "gateway")), str(params.get("message", "")))
        return {"ok": True}
    raise ValueError(f"Unknown worker method: {method}")


async def _amain() -> None:
    loop = asyncio.get_running_loop()
    in_queue: asyncio.Queue[bytes | None] = asyncio.Queue()

    stop_reader = threading.Event()
    stdin_fd = sys.stdin.fileno()

    def _stdin_reader() -> None:
        buf = bytearray()
        try:
            while not stop_reader.is_set():
                try:
                    ready, _, _ = select.select([stdin_fd], [], [], 0.15)
                except (OSError, ValueError):
                    break
                if not ready:
                    continue
                chunk = os.read(stdin_fd, 65536)
                if not chunk:
                    break
                buf.extend(chunk)
                while True:
                    nl = buf.find(b"\n")
                    if nl < 0:
                        break
                    line = bytes(buf[:nl])
                    del buf[: nl + 1]
                    loop.call_soon_threadsafe(in_queue.put_nowait, line)
            if buf:
                loop.call_soon_threadsafe(in_queue.put_nowait, bytes(buf))
        finally:
            loop.call_soon_threadsafe(in_queue.put_nowait, None)

    reader_thread = threading.Thread(target=_stdin_reader, name="cs-stdin", daemon=True)
    reader_thread.start()

    engine = RuntimeEngine(_emit_event)
    engine.start()
    inflight_tasks: Dict[Any, asyncio.Task[None]] = {}

    try:
        while True:
            raw_line = await in_queue.get()
            if raw_line is None:
                break
            line = raw_line.rstrip(b"\n").rstrip(b"\r")
            if not line:
                continue
            try:
                req = json.loads(line.decode("utf-8"))
            except Exception as exc:
                sys.stderr.write(f"[worker] invalid JSON frame: {exc}\n")
                continue

            req_id = req.get("id")
            method = str(req.get("method", ""))
            params = req.get("params") or {}

            if method == "cancel_rpc":
                target = inflight_tasks.pop(params.get("targetId"), None)
                if target and not target.done():
                    target.cancel()
                _WRITER.send({"id": req_id, "ok": True, "result": {"ok": bool(target)}})
                continue

            if method == "shutdown":
                _WRITER.send({"id": req_id, "ok": True, "result": {"ok": True}})
                break

            async def _run_one(rid: Any = req_id, m: str = method, p: Dict[str, Any] = params) -> None:
                try:
                    result = await _dispatch_rpc(engine, m, p)
                    _WRITER.send({"id": rid, "ok": True, "result": result})
                except asyncio.CancelledError:
                    _WRITER.send({"id": rid, "ok": False, "error": f"RPC '{m}' cancelled."})
                except BaseException as exc:
                    sys.stderr.write(f"[worker] error in {m}: {traceback.format_exc()}\n")
                    _WRITER.send({"id": rid, "ok": False, "error": redact_secrets(str(exc))})
                finally:
                    inflight_tasks.pop(rid, None)

            t = asyncio.create_task(_run_one(), name=f"rpc-{method}-{req_id}")
            inflight_tasks[req_id] = t
    finally:
        stop_reader.set()
        for t in list(inflight_tasks.values()):
            t.cancel()
        if inflight_tasks:
            await asyncio.gather(*inflight_tasks.values(), return_exceptions=True)
        await engine.shutdown()
        reader_thread.join(timeout=1.0)


def main() -> None:
    try:
        asyncio.run(_amain())
    except KeyboardInterrupt:
        pass


if __name__ == "__main__":
    main()
