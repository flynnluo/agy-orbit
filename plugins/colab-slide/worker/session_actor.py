"""Per-session asyncio Jupyter kernel actor with dual-pool execution and streaming events."""

from __future__ import annotations

import asyncio
import base64
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime, timezone
import os
import re
import threading
from typing import Any, Callable, Dict, List, Optional

import nbformat

from colab_cli.runtime import ColabRuntime
from colab_cli.state import SessionState

from adapter import ColabAdapter
from protocol import now_ms, redact_secrets, to_nbformat_output

_MAX_IMAGE_BYTES = 2_500_000
_TITLE_RE = re.compile(r"^\s*#\s*@title\s+(.*)", re.MULTILINE)


def _is_systemexit(out: Dict[str, Any]) -> bool:
    return out.get("output_type") == "error" and out.get("ename") == "SystemExit"


def _systemexit_code(out: Dict[str, Any]) -> int:
    evalue = str(out.get("evalue", "")).strip()
    if evalue in ("", "None", "0"):
        return 0
    try:
        return int(evalue)
    except ValueError:
        return 1


def _build_env_prelude(env_vars: Optional[Dict[str, str]]) -> str:
    if not env_vars:
        return ""
    lines = ["import os as __cs_os"]
    for k, v in env_vars.items():
        if re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", k):
            lines.append(f"__cs_os.environ[{k!r}] = {v!r}")
    return "\n".join(lines) + "\n"


def _build_script_runner_code(
    src: str,
    *,
    filename: str,
    env_vars: Optional[Dict[str, str]] = None,
    argv: Optional[List[str]] = None,
) -> str:
    """Wrap script execution so `from __future__`, `__file__`, `sys.argv`, and traceback line numbers stay intact."""
    lines = ["import os as __cs_os, sys as __cs_sys"]
    if env_vars:
        for k, v in env_vars.items():
            if re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", k):
                lines.append(f"__cs_os.environ[{k!r}] = {v!r}")
    if argv is not None:
        lines.append(f"__cs_sys.argv = {argv!r}")
    lines.append(f"__file__ = {filename!r}")
    lines.append('__name__ = "__main__"')
    lines.append(f"exec(compile({src!r}, {filename!r}, 'exec'), globals())")
    return "\n".join(lines) + "\n"


def _summarize_output(out: Dict[str, Any]) -> Optional[Dict[str, Any]]:
    otype = out.get("output_type")
    if otype == "stream":
        return {"type": "stream", "name": out.get("name", "stdout"), "text": str(out.get("text", ""))}
    if otype == "error":
        return {
            "type": "error",
            "ename": str(out.get("ename", "Error")),
            "evalue": str(out.get("evalue", "")),
            "traceback": list(out.get("traceback", [])),
        }
    if "data" in out:
        data = out.get("data") or {}
        payload: Dict[str, Any] = {"type": "display_data"}
        if "text/plain" in data:
            txt = data["text/plain"]
            payload["text"] = "".join(txt) if isinstance(txt, list) else str(txt)
        for mime in ("image/png", "image/jpeg"):
            raw = data.get(mime)
            if not raw:
                continue
            b64_clean = ("".join(raw) if isinstance(raw, list) else str(raw)).strip()
            if (len(b64_clean) * 3) // 4 <= _MAX_IMAGE_BYTES:
                payload["imageMime"] = mime
                payload["imageData"] = b64_clean
            else:
                payload["imageTruncated"] = True
                payload["imageMime"] = mime
            break
        if "text" in payload or "imageData" in payload or "imageTruncated" in payload:
            return payload
    return None


class SessionActor:
    """Owns a single ColabRuntime connection with asyncio.Lock serialization."""

    def __init__(
        self,
        name: str,
        adapter: ColabAdapter,
        emit_threadsafe: Callable[[str, Dict[str, Any]], None],
        *,
        io_pool: ThreadPoolExecutor,
        exec_pool: ThreadPoolExecutor,
    ) -> None:
        self.name = name
        self.adapter = adapter
        self._emit = emit_threadsafe
        self._io_pool = io_pool
        self._exec_pool = exec_pool
        self._exec_lock = asyncio.Lock()
        self._runtime_lock = threading.Lock()
        self._runtime: Optional[ColabRuntime] = None
        self._runtime_token = ""
        self._busy_label: Optional[str] = None
        self._active_run_id: Optional[str] = None
        self._exec_counter = 0

    @property
    def is_busy(self) -> bool:
        return self._exec_lock.locked()

    @property
    def busy_label(self) -> Optional[str]:
        return self._busy_label

    @property
    def active_run_id(self) -> Optional[str]:
        return self._active_run_id

    def _ensure_runtime_sync(self) -> ColabRuntime:
        s = self.adapter.get_session_refreshed(self.name)
        with self._runtime_lock:
            if self._runtime is not None and self._runtime_token == s.token:
                return self._runtime
            if self._runtime is not None:
                try:
                    self._runtime.stop(shutdown_kernel=False)
                except Exception:
                    pass
                self._runtime = None

            def on_kernel_started(kid: str) -> None:
                self.adapter.update_session(self.name, lambda cur: setattr(cur, "kernel_id", kid))

            def on_session_started(sid: str) -> None:
                self.adapter.update_session(self.name, lambda cur: setattr(cur, "session_id", sid))

            self._runtime = ColabRuntime(
                s.url,
                s.token,
                session_name=self.name,
                history=self.adapter.history,
                kernel_id=s.kernel_id,
                session_id=s.session_id,
                on_kernel_started=on_kernel_started,
                on_session_started=on_session_started,
            )
            self._runtime_token = s.token
            return self._runtime

    def _mark_running_sync(self, label: Optional[str], cell_title: Optional[str] = None) -> None:
        self._busy_label = label

        def _apply(cur: SessionState) -> None:
            cur.running = label
            if label:
                ts = datetime.now(timezone.utc).strftime("%Y-%m-%d %H:%M:%S UTC")
                cur.last_execution = (label, cell_title, ts)

        self.adapter.update_session(self.name, _apply)

    def _invalidate_runtime_sync(self) -> None:
        with self._runtime_lock:
            if self._runtime is not None:
                try:
                    self._runtime.stop(shutdown_kernel=False)
                except Exception:
                    pass
                self._runtime = None
                self._runtime_token = ""

    def _run_silent_sync(self, code: str, origin: str, timeout_sec: float) -> Dict[str, Any]:
        try:
            rt = self._ensure_runtime_sync()
            outputs = rt.execute_code(code, allow_stdin=False, timeout=timeout_sec)
            stdout_parts: List[str] = []
            stderr_parts: List[str] = []
            errors: List[str] = []
            for out in outputs:
                if out.get("output_type") == "stream":
                    if out.get("name") == "stderr":
                        stderr_parts.append(str(out.get("text", "")))
                    else:
                        stdout_parts.append(str(out.get("text", "")))
                elif out.get("output_type") == "error":
                    errors.append(f"{out.get('ename', 'Error')}: {out.get('evalue', '')}")
            return {
                "ok": len(errors) == 0,
                "origin": origin,
                "stdout": "".join(stdout_parts),
                "stderr": "".join(stderr_parts),
                "errors": errors,
            }
        except BaseException as exc:
            self._invalidate_runtime_sync()
            msg = redact_secrets(str(exc))
            low = msg.lower()
            kind = "not_found" if ("404" in low or "not found" in low) else "auth" if ("401" in low or "403" in low) else "error"
            return {"ok": False, "errorKind": kind, "error": msg}

    async def run_silent(self, code: str, *, origin: str, timeout_sec: float = 20.0) -> Dict[str, Any]:
        """Run lightweight non-history code only when kernel is currently IDLE."""
        if self._exec_lock.locked():
            return {"ok": False, "skipped": True, "reason": "busy"}
        async with self._exec_lock:
            loop = asyncio.get_running_loop()
            return await loop.run_in_executor(self._io_pool, self._run_silent_sync, code, origin, timeout_sec)

    def _execute_sync(
        self,
        *,
        run_id: str,
        code: Optional[str],
        file_path: Optional[str],
        origin: str,
        cell_id: Optional[str],
        env_vars: Optional[Dict[str, str]],
        argv: Optional[List[str]],
        timeout_sec: Optional[float],
        output_notebook: bool,
        save_images_dir: Optional[str],
        log_history: bool,
    ) -> Dict[str, Any]:
        started_ms = now_ms()
        self._active_run_id = run_id
        self._exec_counter += 1
        exec_count = self._exec_counter
        label = os.path.basename(file_path) if file_path else (f"cell:{cell_id}" if cell_id else origin)
        self._mark_running_sync(label)
        self._emit(
            "exec_event",
            {
                "sessionName": self.name,
                "runId": run_id,
                "origin": origin,
                "cellId": cell_id,
                "event": "started",
                "label": label,
                "code": code,
                "filePath": file_path,
                "timestamp": started_ms,
            },
        )

        saved_images: List[str] = []
        all_stdout: List[str] = []
        all_stderr: List[str] = []
        all_errors: List[Dict[str, Any]] = []
        ui_outputs: List[Dict[str, Any]] = []
        nb_outputs: List[Dict[str, Any]] = []
        exit_code = 0
        output_nb_path: Optional[str] = None

        def handle_single_output(out: Dict[str, Any]) -> None:
            nb_outputs.append(out)
            evt = _summarize_output(out)
            if evt is None:
                return
            if evt["type"] == "stream":
                (all_stderr if evt["name"] == "stderr" else all_stdout).append(evt["text"])
            elif evt["type"] == "error":
                all_errors.append(evt)
            elif evt.get("imageData") and save_images_dir:
                try:
                    os.makedirs(save_images_dir, exist_ok=True)
                    ext = "png" if evt.get("imageMime") == "image/png" else "jpg"
                    fpath = os.path.join(save_images_dir, f"{self.name}_{run_id}_{len(saved_images) + 1}.{ext}")
                    with open(fpath, "wb") as img_f:
                        img_f.write(base64.b64decode(evt["imageData"]))
                    evt["savedPath"] = fpath
                    saved_images.append(fpath)
                except Exception:
                    pass
            ui_outputs.append(evt)
            self._emit(
                "exec_event",
                {
                    "sessionName": self.name,
                    "runId": run_id,
                    "origin": origin,
                    "cellId": cell_id,
                    "event": "output",
                    "output": evt,
                    "timestamp": now_ms(),
                },
            )

        try:
            rt = self._ensure_runtime_sync()
            prelude = _build_env_prelude(env_vars)

            if file_path:
                abs_path = os.path.abspath(os.path.expanduser(file_path))
                if not os.path.isfile(abs_path):
                    raise FileNotFoundError(f"Local file not found: {abs_path}")

                if abs_path.lower().endswith(".ipynb"):
                    if prelude:
                        rt.execute_code(prelude, allow_stdin=False, timeout=timeout_sec)
                    nb = nbformat.read(abs_path, as_version=4)
                    for idx, cell in enumerate(nb.cells):
                        if cell.cell_type != "code" or not (cell.source or "").strip():
                            continue
                        src = cell.source or ""
                        m = _TITLE_RE.search(src)
                        title = m.group(1).strip() if m else f"cell-{idx + 1}"
                        self._mark_running_sync(os.path.basename(abs_path), title)
                        self._emit(
                            "exec_event",
                            {
                                "sessionName": self.name,
                                "runId": run_id,
                                "origin": origin,
                                "event": "cell_start",
                                "cellIndex": idx,
                                "title": title,
                                "code": src,
                                "timestamp": now_ms(),
                            },
                        )
                        outs = rt.execute_code(src, allow_stdin=False, output_hook=handle_single_output, timeout=timeout_sec)
                        cell.outputs = [n for o in outs if (n := to_nbformat_output(o)) is not None]
                        if log_history:
                            self.adapter.history.log_event(
                                self.name,
                                "execution",
                                {
                                    "origin": origin,
                                    "run_id": run_id,
                                    "file": abs_path,
                                    "cell": title,
                                    "code": src,
                                    "outputs": [o for o in outs if "data" not in o or "text/plain" in (o.get("data") or {})],
                                },
                            )
                        cell_errs = [o for o in outs if o.get("output_type") == "error"]
                        if cell_errs:
                            last_err = cell_errs[-1]
                            exit_code = _systemexit_code(last_err) if _is_systemexit(last_err) else 1
                            if exit_code != 0:
                                break
                    if output_notebook:
                        base, _ = os.path.splitext(abs_path)
                        output_nb_path = f"{base}_output.ipynb"
                        nbformat.write(nb, output_nb_path)
                else:
                    with open(abs_path, "r", encoding="utf-8") as f:
                        src = f.read()
                    effective_argv = [abs_path, *[str(a) for a in argv]] if argv is not None else [abs_path]
                    full_code = _build_script_runner_code(src, filename=abs_path, env_vars=env_vars, argv=effective_argv)
                    outs = rt.execute_code(full_code, allow_stdin=False, output_hook=handle_single_output, timeout=timeout_sec)
                    errs = [o for o in outs if o.get("output_type") == "error"]
                    if errs:
                        last_err = errs[-1]
                        exit_code = _systemexit_code(last_err) if _is_systemexit(last_err) else 1
                    if log_history:
                        self.adapter.history.log_event(
                            self.name,
                            "execution",
                            {
                                "origin": origin,
                                "run_id": run_id,
                                "file": abs_path,
                                "code": src,
                                "outputs": [o for o in outs if o.get("output_type") in ("stream", "error")],
                            },
                        )
            else:
                if prelude:
                    rt.execute_code(prelude, allow_stdin=False, timeout=timeout_sec)
                src = code or ""
                outs = rt.execute_code(src, allow_stdin=False, output_hook=handle_single_output, timeout=timeout_sec)
                errs = [o for o in outs if o.get("output_type") == "error"]
                if errs:
                    last_err = errs[-1]
                    exit_code = _systemexit_code(last_err) if _is_systemexit(last_err) else 1
                if log_history:
                    self.adapter.history.log_event(
                        self.name,
                        "execution",
                        {
                            "origin": origin,
                            "run_id": run_id,
                            "cell": cell_id,
                            "code": src,
                            "outputs": [o for o in outs if o.get("output_type") in ("stream", "error")],
                        },
                    )

            duration_ms = now_ms() - started_ms
            result = {
                "ok": exit_code == 0,
                "sessionName": self.name,
                "runId": run_id,
                "origin": origin,
                "cellId": cell_id,
                "executionCount": exec_count,
                "exitCode": exit_code,
                "durationMs": duration_ms,
                "stdout": "".join(all_stdout),
                "stderr": "".join(all_stderr),
                "errors": all_errors,
                "outputs": ui_outputs,
                "nbOutputs": nb_outputs,
                "savedImages": saved_images,
                "outputNotebook": output_nb_path,
            }
            self._emit(
                "exec_event",
                {
                    "sessionName": self.name,
                    "runId": run_id,
                    "origin": origin,
                    "cellId": cell_id,
                    "event": "finished",
                    "result": {
                        "ok": result["ok"],
                        "executionCount": exec_count,
                        "exitCode": exit_code,
                        "durationMs": duration_ms,
                        "savedImages": saved_images,
                        "outputNotebook": output_nb_path,
                    },
                    "timestamp": now_ms(),
                },
            )
            return result
        except BaseException as exc:
            self._invalidate_runtime_sync()
            duration_ms = now_ms() - started_ms
            msg = redact_secrets(str(exc))
            self._emit(
                "exec_event",
                {
                    "sessionName": self.name,
                    "runId": run_id,
                    "origin": origin,
                    "cellId": cell_id,
                    "event": "error",
                    "error": msg,
                    "timestamp": now_ms(),
                },
            )
            return {
                "ok": False,
                "sessionName": self.name,
                "runId": run_id,
                "origin": origin,
                "cellId": cell_id,
                "executionCount": exec_count,
                "exitCode": 1,
                "durationMs": duration_ms,
                "stdout": "".join(all_stdout),
                "stderr": "".join(all_stderr),
                "errors": all_errors + [{"type": "error", "ename": "RuntimeError", "evalue": msg, "traceback": []}],
                "outputs": ui_outputs,
                "nbOutputs": nb_outputs,
                "savedImages": saved_images,
                "error": msg,
            }
        finally:
            self._active_run_id = None
            self._mark_running_sync(None)

    async def execute(
        self,
        *,
        run_id: str,
        code: Optional[str] = None,
        file_path: Optional[str] = None,
        origin: str = "sidebar",
        cell_id: Optional[str] = None,
        env_vars: Optional[Dict[str, str]] = None,
        argv: Optional[List[str]] = None,
        timeout_sec: Optional[float] = None,
        output_notebook: bool = True,
        save_images_dir: Optional[str] = None,
        log_history: bool = True,
    ) -> Dict[str, Any]:
        async with self._exec_lock:
            loop = asyncio.get_running_loop()
            return await loop.run_in_executor(
                self._exec_pool,
                lambda: self._execute_sync(
                    run_id=run_id,
                    code=code,
                    file_path=file_path,
                    origin=origin,
                    cell_id=cell_id,
                    env_vars=env_vars,
                    argv=argv,
                    timeout_sec=timeout_sec,
                    output_notebook=output_notebook,
                    save_images_dir=save_images_dir,
                    log_history=log_history,
                ),
            )

    def _interrupt_sync(self) -> Dict[str, Any]:
        with self._runtime_lock:
            rt = self._runtime
        if rt is None:
            return {"ok": False, "error": f"No active kernel connection for '{self.name}'."}
        try:
            rt.kernel_client.interrupt(timeout=10)
            return {"ok": True, "sessionName": self.name}
        except BaseException as exc:
            return {"ok": False, "error": redact_secrets(str(exc))}

    async def interrupt(self) -> Dict[str, Any]:
        loop = asyncio.get_running_loop()
        return await loop.run_in_executor(self._io_pool, self._interrupt_sync)

    def _restart_sync(self) -> Dict[str, Any]:
        rt = self._ensure_runtime_sync()
        rt.restart(timeout=30)
        self.adapter.history.log_event(self.name, "automation", {"op": "restart_kernel"})
        return {"ok": True, "sessionName": self.name}

    async def restart_kernel(self) -> Dict[str, Any]:
        if self._exec_lock.locked():
            await self.interrupt()
        try:
            await asyncio.wait_for(self._exec_lock.acquire(), timeout=15.0)
        except asyncio.TimeoutError:
            return {"ok": False, "error": "Session is busy and did not release lock."}
        try:
            loop = asyncio.get_running_loop()
            return await loop.run_in_executor(self._io_pool, self._restart_sync)
        except BaseException as exc:
            loop = asyncio.get_running_loop()
            await loop.run_in_executor(self._io_pool, self._invalidate_runtime_sync)
            return {"ok": False, "error": redact_secrets(str(exc))}
        finally:
            self._exec_lock.release()

    def shutdown_remote_sync(self) -> None:
        with self._runtime_lock:
            rt = self._runtime
            self._runtime = None
            self._runtime_token = ""
        if rt is not None:
            try:
                rt.stop(shutdown_kernel=True)
            except Exception:
                pass

    def close_local_sync(self) -> None:
        self._invalidate_runtime_sync()
