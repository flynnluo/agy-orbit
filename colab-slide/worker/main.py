"""Stateless LF-JSONL `colab_cli` RPC shim for the Rust Colab Slide gateway."""

from __future__ import annotations

import asyncio
from concurrent.futures import ThreadPoolExecutor
import json
import os
import sys
import threading
import traceback
from typing import Any, Callable, Dict
import uuid

_IPC_OUT = os.fdopen(os.dup(sys.stdout.fileno()), "wb", buffering=0)
sys.stdout = sys.stderr

_SCRIPT_DIR = os.path.dirname(os.path.abspath(__file__))
if _SCRIPT_DIR not in sys.path:
    sys.path.insert(0, _SCRIPT_DIR)

from adapter import ColabAdapter, redact_secrets  # noqa: E402
from files_ops import download_file, list_dir, mkdir_dir, preview_file, remove_file, upload_file  # noqa: E402
from session_actor import SessionActor  # noqa: E402


class _FrameWriter:
    def __init__(self) -> None:
        self._lock = threading.Lock()

    def send(self, payload: Dict[str, Any]) -> None:
        line = (json.dumps(payload, ensure_ascii=False, separators=(",", ":")) + "\n").encode("utf-8")
        with self._lock:
            _IPC_OUT.write(line)
            _IPC_OUT.flush()


_WRITER = _FrameWriter()


class _ShimState:
    def __init__(self, emit: Callable[[str, Dict[str, Any]], None]) -> None:
        self.emit = emit
        self.adapter = ColabAdapter()
        self.io_pool = ThreadPoolExecutor(max_workers=8, thread_name_prefix="cs-io")
        self.exec_pool = ThreadPoolExecutor(max_workers=8, thread_name_prefix="cs-exec")
        self.actors: Dict[str, SessionActor] = {}

    def actor(self, name: str) -> SessionActor:
        act = self.actors.get(name)
        if act is None:
            act = SessionActor(name, self.adapter, self.emit, io_pool=self.io_pool, exec_pool=self.exec_pool)
            self.actors[name] = act
        return act

    async def run_io(self, fn: Callable[..., Any], *args: Any, **kwargs: Any) -> Any:
        return await asyncio.get_running_loop().run_in_executor(self.io_pool, lambda: fn(*args, **kwargs))

    def shutdown(self) -> None:
        for act in list(self.actors.values()):
            act.close_local_sync()
        self.actors.clear()
        self.io_pool.shutdown(wait=False, cancel_futures=True)
        self.exec_pool.shutdown(wait=False, cancel_futures=True)


async def _dispatch_rpc(
    state: _ShimState,
    method: str,
    params: Dict[str, Any],
    cancel_flag: threading.Event | None = None,
) -> Any:
    if method == "configure":
        return await state.run_io(
            state.adapter.configure,
            auth_provider=params.get("authProvider"),
            public_api=params.get("publicApi"),
            config_path=params.get("configPath"),
        )
    if method == "get_usage":
        return await state.run_io(state.adapter.get_usage)
    if method == "list_endpoints":
        return await state.run_io(state.adapter.list_endpoints)
    if method == "sync_sessions":
        return await state.run_io(state.adapter.sync_sessions)
    if method == "assign_once":
        return await state.run_io(
            state.adapter.assign_once,
            name=str(params["name"]),
            gpu=params.get("gpu"),
            tpu=params.get("tpu"),
            high_mem=bool(params.get("highMem", False)),
            before_endpoints=params.get("beforeEndpoints"),
            notebook_hash=params.get("notebookHash"),
            cancel_flag=cancel_flag,
        )
    if method == "stop_session":
        name = params.get("name")
        ep = params.get("endpoint")

        def _shutdown_actor(n: str, _s: Any) -> None:
            act = state.actors.pop(n, None)
            if act is not None:
                act.shutdown_remote_sync()

        return await state.run_io(
            state.adapter.stop_session,
            name=name,
            endpoint=ep,
            shutdown_kernel_fn=_shutdown_actor,
            reason=str(params.get("reason", "user_requested")),
        )
    if method == "adopt_orphan":
        return await state.run_io(state.adapter.adopt_orphan, str(params["endpoint"]), params.get("name"))
    if method == "rename_session":
        old_name = str(params["oldName"])
        new_name = str(params["newName"])
        res = await state.run_io(state.adapter.rename_session, old_name, new_name)
        if res.get("ok") and old_name != new_name:
            act = state.actors.pop(old_name, None)
            if act is not None:
                act.name = res.get("session", {}).get("name") or new_name.strip()[:48]
                state.actors[act.name] = act
        return res
    if method == "get_web_url":
        return await state.run_io(state.adapter.get_web_url, name=params.get("name"), endpoint=params.get("endpoint"))
    if method == "get_history":
        return {"ok": True, "events": await state.run_io(state.adapter.get_history, str(params["name"]), int(params.get("limit", 80)))}
    if method == "diagnostics":
        return await state.run_io(state.adapter.diagnostics, bool(params.get("checkTokenInfo", True)))
    if method == "run_silent":
        return await state.actor(str(params["name"])).run_silent(
            str(params.get("code") or ""),
            origin=str(params.get("origin", "silent")),
            timeout_sec=float(params.get("timeoutSec", 20.0)),
        )
    if method == "execute":
        return await state.actor(str(params["name"])).execute(
            run_id=str(params.get("runId") or f"run-{uuid.uuid4().hex[:8]}"),
            code=params.get("code"),
            file_path=params.get("filePath"),
            cells=params.get("cells"),
            origin=str(params.get("origin", "sidebar")),
            cell_id=params.get("cellId"),
            env_vars=params.get("envVars"),
            argv=params.get("argv"),
            timeout_sec=params.get("timeoutSec"),
            save_images_dir=params.get("saveImagesDir"),
            log_history=bool(params.get("logHistory", True)),
        )
    if method == "interrupt":
        return await state.actor(str(params["name"])).interrupt()
    if method == "restart_kernel":
        return await state.actor(str(params["name"])).restart_kernel()
    if method == "files_ls":
        return await list_dir(state.io_pool, state.adapter, str(params["name"]), str(params.get("path", "content")))
    if method == "files_upload":
        return await upload_file(state.io_pool, state.adapter, str(params["name"]), str(params["localPath"]), str(params["remotePath"]))
    if method == "files_download":
        return await download_file(state.io_pool, state.adapter, str(params["name"]), str(params["remotePath"]), str(params["localPath"]))
    if method == "files_rm":
        return await remove_file(state.io_pool, state.adapter, str(params["name"]), str(params["remotePath"]))
    if method == "files_mkdir":
        return await mkdir_dir(state.io_pool, state.adapter, str(params["name"]), str(params["remotePath"]))
    if method == "files_preview":
        return await preview_file(
            state.io_pool,
            state.adapter,
            str(params["name"]),
            str(params["remotePath"]),
            int(params.get("maxBytes", 65536)),
        )
    raise ValueError(f"Unknown shim method: {method}")


async def _amain() -> None:
    loop = asyncio.get_running_loop()
    in_queue: asyncio.Queue[bytes | None] = asyncio.Queue()
    stdin_fd = sys.stdin.fileno()

    def _stdin_reader() -> None:
        buf = bytearray()
        try:
            while True:
                try:
                    chunk = os.read(stdin_fd, 65536)
                except OSError:
                    break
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

    state = _ShimState(lambda evt, data: _WRITER.send({"event": evt, "data": data}))
    inflight: Dict[Any, asyncio.Task[None]] = {}
    cancel_events: Dict[Any, threading.Event] = {}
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
                sys.stderr.write(f"[shim] invalid JSON frame: {exc}\n")
                continue

            if not isinstance(req, dict):
                sys.stderr.write("[shim] ignoring non-object JSON frame\n")
                continue

            req_id = req.get("id")
            method = str(req.get("method", "")).strip()
            params = req.get("params") or {}

            if not method:
                if req_id is not None:
                    _WRITER.send({"id": req_id, "ok": False, "error": "Missing RPC method."})
                continue

            if method == "hello":
                _WRITER.send({
                    "id": req_id,
                    "ok": True,
                    "result": {
                        "ok": True,
                        "protocol": 1,
                        "capabilities": ["cancel_rpc", "late_cancel_auto_stop"],
                    },
                })
                continue

            if method == "cancel_rpc":
                tid = params.get("targetId")
                ev = cancel_events.pop(tid, None)
                if ev is not None:
                    ev.set()
                target = inflight.pop(tid, None)
                if target and not target.done():
                    target.cancel()
                _WRITER.send({"id": req_id, "ok": True, "result": {"ok": bool(target or ev)}})
                continue

            if method == "shutdown":
                _WRITER.send({"id": req_id, "ok": True, "result": {"ok": True}})
                break

            ev_flag = threading.Event()
            cancel_events[req_id] = ev_flag

            async def _run_one(
                rid: Any = req_id,
                m: str = method,
                p: Dict[str, Any] = params,
                cf: threading.Event = ev_flag,
            ) -> None:
                try:
                    result = await _dispatch_rpc(state, m, p, cancel_flag=cf)
                    _WRITER.send({"id": rid, "ok": True, "result": result})
                except asyncio.CancelledError:
                    _WRITER.send({"id": rid, "ok": False, "error": f"RPC '{m}' cancelled."})
                except BaseException as exc:
                    sys.stderr.write(f"[shim] error in {m}: {traceback.format_exc()}\n")
                    _WRITER.send({"id": rid, "ok": False, "error": redact_secrets(str(exc))})
                finally:
                    inflight.pop(rid, None)
                    cancel_events.pop(rid, None)

            inflight[req_id] = asyncio.create_task(_run_one(), name=f"shim-{method}-{req_id}")
    finally:
        for t in list(inflight.values()):
            t.cancel()
        if inflight:
            await asyncio.gather(*inflight.values(), return_exceptions=True)
        state.shutdown()


def main() -> None:
    try:
        asyncio.run(_amain())
    except KeyboardInterrupt:
        pass


if __name__ == "__main__":
    main()
