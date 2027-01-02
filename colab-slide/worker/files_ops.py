"""Thin async wrapper over colab_cli ContentsClient (ls/upload/download/rm/mkdir/preview)."""

from __future__ import annotations

import asyncio
from concurrent.futures import ThreadPoolExecutor
import os
import tempfile
from typing import Any, Dict, List

from colab_cli.contents import ContentsClient

from adapter import ColabAdapter, redact_secrets

MAX_PREVIEW_BYTES = 64 * 1024


def _list_dir_sync(adapter: ColabAdapter, session_name: str, remote_path: str) -> Dict[str, Any]:
    try:
        s = adapter.get_session_refreshed(session_name)
        clean_path = (remote_path or "content").strip() or "content"
        data = ContentsClient(s).list_dir(clean_path)
        adapter.history.log_event(session_name, "file_operation", {"op": "ls", "path": clean_path})
        raw_items = data.get("content") or [] if data.get("type") == "directory" else [data]
        items: List[Dict[str, Any]] = [
            {
                "name": item.get("name"),
                "path": item.get("path"),
                "type": item.get("type"),
                "size": item.get("size"),
                "lastModified": item.get("last_modified"),
            }
            for item in sorted(
                raw_items,
                key=lambda x: (x.get("type") != "directory", str(x.get("name", "")).lower()),
            )
        ]
        return {"ok": True, "path": clean_path, "type": data.get("type"), "items": items}
    except BaseException as exc:
        return {"ok": False, "error": redact_secrets(str(exc))}


def _upload_sync(adapter: ColabAdapter, session_name: str, local_path: str, remote_path: str) -> Dict[str, Any]:
    abs_local = os.path.abspath(os.path.expanduser(local_path))
    if not os.path.isfile(abs_local):
        return {"ok": False, "error": f"Local file not found: {abs_local}"}
    try:
        s = adapter.get_session_refreshed(session_name)
        ContentsClient(s).upload(abs_local, remote_path)
        adapter.history.log_event(session_name, "file_operation", {"op": "upload", "local": abs_local, "remote": remote_path})
        return {"ok": True, "localPath": abs_local, "remotePath": remote_path}
    except BaseException as exc:
        return {"ok": False, "error": redact_secrets(str(exc))}


def _download_sync(adapter: ColabAdapter, session_name: str, remote_path: str, local_path: str) -> Dict[str, Any]:
    abs_local = os.path.abspath(os.path.expanduser(local_path))
    os.makedirs(os.path.dirname(abs_local), exist_ok=True)
    try:
        s = adapter.get_session_refreshed(session_name)
        ContentsClient(s).download(remote_path, abs_local)
        adapter.history.log_event(session_name, "file_operation", {"op": "download", "remote": remote_path, "local": abs_local})
        return {
            "ok": True,
            "remotePath": remote_path,
            "localPath": abs_local,
            "size": os.path.getsize(abs_local) if os.path.exists(abs_local) else 0,
        }
    except BaseException as exc:
        return {"ok": False, "error": redact_secrets(str(exc))}


def _remove_sync(adapter: ColabAdapter, session_name: str, remote_path: str) -> Dict[str, Any]:
    try:
        s = adapter.get_session_refreshed(session_name)
        ContentsClient(s).rm(remote_path)
        adapter.history.log_event(session_name, "file_operation", {"op": "rm", "path": remote_path})
        return {"ok": True, "remotePath": remote_path}
    except BaseException as exc:
        return {"ok": False, "error": redact_secrets(str(exc))}


def _mkdir_sync(adapter: ColabAdapter, session_name: str, remote_path: str) -> Dict[str, Any]:
    clean_path = (remote_path or "").strip().strip("/")
    if not clean_path:
        return {"ok": False, "error": "Folder path is required."}
    try:
        s = adapter.get_session_refreshed(session_name)
        ContentsClient(s)._request("PUT", clean_path, json_data={"type": "directory"})
        adapter.history.log_event(session_name, "file_operation", {"op": "mkdir", "path": clean_path})
        return {"ok": True, "remotePath": clean_path}
    except BaseException as exc:
        return {"ok": False, "error": redact_secrets(str(exc))}


def _preview_sync(
    adapter: ColabAdapter,
    session_name: str,
    remote_path: str,
    max_bytes: int = MAX_PREVIEW_BYTES,
) -> Dict[str, Any]:
    clean_path = (remote_path or "").strip().lstrip("/")
    if not clean_path:
        return {"ok": False, "error": "Remote path is required."}
    cap = max(1024, min(int(max_bytes or MAX_PREVIEW_BYTES), 256 * 1024))
    try:
        s = adapter.get_session_refreshed(session_name)
        with tempfile.TemporaryDirectory(prefix="cs-prev-") as tmp_dir:
            tmp_file = os.path.join(tmp_dir, "preview.bin")
            ContentsClient(s).download(clean_path, tmp_file)
            total_size = os.path.getsize(tmp_file) if os.path.exists(tmp_file) else 0
            with open(tmp_file, "rb") as f:
                raw = f.read(cap + 1)
        truncated = len(raw) > cap or total_size > cap
        chunk = raw[:cap]
        if b"\x00" in chunk[:4096]:
            return {"ok": False, "error": "Binary file cannot be previewed as text.", "size": total_size}
        content = chunk.decode("utf-8", errors="replace")
        return {
            "ok": True,
            "remotePath": clean_path,
            "content": content,
            "truncated": truncated,
            "size": total_size,
        }
    except BaseException as exc:
        return {"ok": False, "error": redact_secrets(str(exc))}


async def list_dir(pool: ThreadPoolExecutor, adapter: ColabAdapter, session_name: str, remote_path: str = "content") -> Dict[str, Any]:
    return await asyncio.get_running_loop().run_in_executor(pool, _list_dir_sync, adapter, session_name, remote_path)


async def upload_file(pool: ThreadPoolExecutor, adapter: ColabAdapter, session_name: str, local_path: str, remote_path: str) -> Dict[str, Any]:
    return await asyncio.get_running_loop().run_in_executor(pool, _upload_sync, adapter, session_name, local_path, remote_path)


async def download_file(pool: ThreadPoolExecutor, adapter: ColabAdapter, session_name: str, remote_path: str, local_path: str) -> Dict[str, Any]:
    return await asyncio.get_running_loop().run_in_executor(pool, _download_sync, adapter, session_name, remote_path, local_path)


async def remove_file(pool: ThreadPoolExecutor, adapter: ColabAdapter, session_name: str, remote_path: str) -> Dict[str, Any]:
    return await asyncio.get_running_loop().run_in_executor(pool, _remove_sync, adapter, session_name, remote_path)


async def mkdir_dir(pool: ThreadPoolExecutor, adapter: ColabAdapter, session_name: str, remote_path: str) -> Dict[str, Any]:
    return await asyncio.get_running_loop().run_in_executor(pool, _mkdir_sync, adapter, session_name, remote_path)


async def preview_file(
    pool: ThreadPoolExecutor,
    adapter: ColabAdapter,
    session_name: str,
    remote_path: str,
    max_bytes: int = MAX_PREVIEW_BYTES,
) -> Dict[str, Any]:
    return await asyncio.get_running_loop().run_in_executor(
        pool, _preview_sync, adapter, session_name, remote_path, max_bytes
    )
