"""Async remote file operations via colab_cli ContentsClient plus SSH-first tar.gz packing."""

from __future__ import annotations

import asyncio
from concurrent.futures import ThreadPoolExecutor
import json
import os
import shlex
from typing import Any, Dict, List
import uuid

from colab_cli.contents import ContentsClient

from adapter import ColabAdapter
from protocol import redact_secrets
from session_actor import SessionActor
from ssh_runner import detect_ssh_env, run_ssh_command


def _list_dir_sync(adapter: ColabAdapter, session_name: str, remote_path: str) -> Dict[str, Any]:
    try:
        s = adapter.get_session_refreshed(session_name)
        client = ContentsClient(s)
        clean_path = (remote_path or "content").strip() or "content"
        data = client.list_dir(clean_path)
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
        return {"ok": True, "remotePath": remote_path, "localPath": abs_local, "size": os.path.getsize(abs_local) if os.path.exists(abs_local) else 0}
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


async def pack_and_download_dir(
    pool: ThreadPoolExecutor,
    adapter: ColabAdapter,
    actor: SessionActor,
    session_name: str,
    remote_dir: str,
    local_tar_gz: str,
) -> Dict[str, Any]:
    """Archive a remote directory to /content/.colab-slide-pack-*.tar.gz, download, then remove temp archive."""
    norm_remote = "/" + remote_dir.strip("/") if not remote_dir.startswith("/") else remote_dir
    if norm_remote in ("/", ""):
        return {"ok": False, "error": "Refusing to archive root directory '/'."}

    tmp_remote = f"/content/.colab-slide-pack-{uuid.uuid4().hex[:8]}.tar.gz"
    abs_local = os.path.abspath(os.path.expanduser(local_tar_gz))
    os.makedirs(os.path.dirname(abs_local), exist_ok=True)
    parent = os.path.dirname(norm_remote.rstrip("/")) or "/"
    base = os.path.basename(norm_remote.rstrip("/"))
    packed_ok = False
    cfg = adapter.get_config()

    try:
        if detect_ssh_env()["usable"]:
            cmd = f"tar -czf {shlex.quote(tmp_remote)} -C {shlex.quote(parent)} {shlex.quote(base)}"
            sres = await run_ssh_command(
                session_name,
                cmd,
                auth_provider=cfg["authProvider"],
                config_path=adapter.config_path,
                public_api=cfg["publicApiOverride"],
                colab_bin=cfg["colabBin"],
                timeout_sec=120.0,
            )
            packed_ok = bool(sres["ok"])

        if not packed_ok:
            py_pack = (
                "import os, tarfile\n"
                f"src = {json.dumps(norm_remote)}\n"
                f"dst = {json.dumps(tmp_remote)}\n"
                "if not os.path.exists(src): raise FileNotFoundError(src)\n"
                "with tarfile.open(dst, 'w:gz') as tf:\n"
                "    tf.add(src, arcname=os.path.basename(src.rstrip('/')))\n"
                "print('__CS_PACK_OK__')\n"
            )
            kres = await actor.run_silent(py_pack, origin="file_pack", timeout_sec=180.0)
            if not kres.get("ok") or "__CS_PACK_OK__" not in kres.get("stdout", ""):
                return {
                    "ok": False,
                    "error": kres.get("error")
                    or "; ".join(kres.get("errors", []))
                    or ("Session busy while packing directory." if kres.get("skipped") else "Failed to pack remote directory."),
                }
            packed_ok = True

        dl = await download_file(pool, adapter, session_name, tmp_remote.lstrip("/"), abs_local)
        if not dl.get("ok"):
            return dl
        return {"ok": True, "remotePath": norm_remote, "localPath": abs_local, "size": dl.get("size", 0), "packed": True}
    finally:
        if packed_ok:
            await remove_file(pool, adapter, session_name, tmp_remote.lstrip("/"))
