"""Thin async wrapper over colab_cli ContentsClient (ls/upload/download/rm)."""

from __future__ import annotations

import asyncio
from concurrent.futures import ThreadPoolExecutor
import os
from typing import Any, Dict, List

from colab_cli.contents import ContentsClient

from adapter import ColabAdapter, redact_secrets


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


async def list_dir(pool: ThreadPoolExecutor, adapter: ColabAdapter, session_name: str, remote_path: str = "content") -> Dict[str, Any]:
    return await asyncio.get_running_loop().run_in_executor(pool, _list_dir_sync, adapter, session_name, remote_path)


async def upload_file(pool: ThreadPoolExecutor, adapter: ColabAdapter, session_name: str, local_path: str, remote_path: str) -> Dict[str, Any]:
    return await asyncio.get_running_loop().run_in_executor(pool, _upload_sync, adapter, session_name, local_path, remote_path)


async def download_file(pool: ThreadPoolExecutor, adapter: ColabAdapter, session_name: str, remote_path: str, local_path: str) -> Dict[str, Any]:
    return await asyncio.get_running_loop().run_in_executor(pool, _download_sync, adapter, session_name, remote_path, local_path)


async def remove_file(pool: ThreadPoolExecutor, adapter: ColabAdapter, session_name: str, remote_path: str) -> Dict[str, Any]:
    return await asyncio.get_running_loop().run_in_executor(pool, _remove_sync, adapter, session_name, remote_path)
