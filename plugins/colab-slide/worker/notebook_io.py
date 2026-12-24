"""Unified local/remote .ipynb bidirectional I/O with SHA-256 + mtime optimistic lock and log export."""

from __future__ import annotations

from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import os
import tempfile
from typing import Any, Dict, List, Optional
import uuid

from adapter import ColabAdapter
from files_ops import download_file, upload_file
from protocol import atomic_write_text, now_ms, redact_secrets, to_nbformat_output


def _sha256_text(text: str) -> str:
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def _source_to_str(src: Any) -> str:
    return "".join(str(x) for x in src) if isinstance(src, list) else str(src or "")


def _source_to_lines(src: str) -> List[str]:
    if not src:
        return []
    return src.splitlines(keepends=True)


def _normalize_cell(raw: Dict[str, Any], idx: int) -> Dict[str, Any]:
    ctype = raw.get("cell_type") or raw.get("type") or "code"
    if ctype not in ("code", "markdown", "raw"):
        ctype = "code"
    cid = str(raw.get("id") or f"cell-{uuid.uuid4().hex[:8]}")
    meta = raw.get("metadata") if isinstance(raw.get("metadata"), dict) else {}
    cell: Dict[str, Any] = {
        "id": cid,
        "type": ctype,
        "source": _source_to_str(raw.get("source", "")),
        "metadata": meta,
        "collapsed": bool(meta.get("colab_slide_collapsed", False)),
    }
    if ctype == "code":
        ec = raw.get("execution_count", raw.get("executionCount"))
        cell["executionCount"] = int(ec) if isinstance(ec, int) else None
        cell["outputs"] = _nb_outputs_to_ui(raw.get("outputs") or [])
    return cell


def _nb_outputs_to_ui(outputs: List[Any]) -> List[Dict[str, Any]]:
    ui: List[Dict[str, Any]] = []
    for o in outputs:
        if not isinstance(o, dict):
            continue
        otype = o.get("output_type") or o.get("type")
        if otype == "stream":
            ui.append({"type": "stream", "name": o.get("name", "stdout"), "text": _source_to_str(o.get("text", ""))})
        elif otype == "error":
            ui.append(
                {
                    "type": "error",
                    "ename": str(o.get("ename", "Error")),
                    "evalue": str(o.get("evalue", "")),
                    "traceback": [str(x) for x in (o.get("traceback") or [])],
                }
            )
        elif "data" in o and isinstance(o["data"], dict):
            data = o["data"]
            entry: Dict[str, Any] = {"type": "display_data"}
            if "text/plain" in data:
                entry["text"] = _source_to_str(data["text/plain"])
            for mime in ("image/png", "image/jpeg"):
                if mime in data and data[mime]:
                    entry["imageMime"] = mime
                    entry["imageData"] = _source_to_str(data[mime]).strip()
                    break
            if "text" in entry or "imageData" in entry:
                ui.append(entry)
        elif otype in ("display_data",):
            ui.append(dict(o))
    return ui


def _ui_outputs_to_nb(outputs: List[Dict[str, Any]]) -> List[Dict[str, Any]]:
    nb_outs: List[Dict[str, Any]] = []
    for o in outputs:
        if not isinstance(o, dict):
            continue
        otype = o.get("type") or o.get("output_type")
        if otype == "stream":
            nb_outs.append({"output_type": "stream", "name": o.get("name", "stdout"), "text": _source_to_lines(str(o.get("text", "")))})
        elif otype == "error":
            nb_outs.append(
                {
                    "output_type": "error",
                    "ename": str(o.get("ename", "Error")),
                    "evalue": str(o.get("evalue", "")),
                    "traceback": [str(x) for x in (o.get("traceback") or [])],
                }
            )
        elif otype == "display_data":
            data: Dict[str, Any] = {}
            if o.get("text") is not None:
                data["text/plain"] = _source_to_lines(str(o["text"]))
            if o.get("imageMime") and o.get("imageData"):
                data[str(o["imageMime"])] = str(o["imageData"])
            if data:
                nb_outs.append({"output_type": "display_data", "data": data, "metadata": {}})
        elif o.get("output_type"):
            nb_outs.append(o)
    return nb_outs


def parse_ipynb_text(raw_text: str) -> Dict[str, Any]:
    doc = json.loads(raw_text)
    if not isinstance(doc, dict):
        raise ValueError("Invalid notebook JSON root.")
    cells_raw = doc.get("cells") or []
    return {
        "nbformat": int(doc.get("nbformat", 4)),
        "nbformatMinor": int(doc.get("nbformat_minor", 5)),
        "metadata": doc.get("metadata") if isinstance(doc.get("metadata"), dict) else {},
        "cells": [_normalize_cell(c, i) for i, c in enumerate(cells_raw) if isinstance(c, dict)],
    }


def serialize_ipynb(nb: Dict[str, Any]) -> str:
    cells_out: List[Dict[str, Any]] = []
    for c in nb.get("cells") or []:
        if not isinstance(c, dict):
            continue
        ctype = c.get("type") if c.get("type") in ("code", "markdown", "raw") else "code"
        meta = dict(c.get("metadata") or {}) if isinstance(c.get("metadata"), dict) else {}
        if c.get("collapsed"):
            meta["colab_slide_collapsed"] = True
        else:
            meta.pop("colab_slide_collapsed", None)
        node: Dict[str, Any] = {
            "cell_type": ctype,
            "id": str(c.get("id") or f"cell-{uuid.uuid4().hex[:8]}"),
            "metadata": meta,
            "source": _source_to_lines(str(c.get("source", ""))),
        }
        if ctype == "code":
            ec = c.get("executionCount")
            node["execution_count"] = int(ec) if isinstance(ec, int) else None
            node["outputs"] = _ui_outputs_to_nb(c.get("outputs") or [])
        cells_out.append(node)
    doc = {
        "nbformat": 4,
        "nbformat_minor": 5,
        "metadata": nb.get("metadata") if isinstance(nb.get("metadata"), dict) else {
            "kernelspec": {"display_name": "Python 3", "language": "python", "name": "python3"},
            "language_info": {"name": "python"},
        },
        "cells": cells_out,
    }
    return json.dumps(doc, ensure_ascii=False, indent=2) + "\n"


def _default_scratch_nb(session_name: str) -> Dict[str, Any]:
    return {
        "nbformat": 4,
        "nbformatMinor": 5,
        "metadata": {
            "kernelspec": {"display_name": "Python 3", "language": "python", "name": "python3"},
            "language_info": {"name": "python"},
        },
        "cells": [
            {
                "id": f"cell-{uuid.uuid4().hex[:8]}",
                "type": "markdown",
                "source": f"# Colab Slide · `{session_name}`\n\nEdit cells, run individually, or bind any local/remote `.ipynb` file.",
                "metadata": {},
                "collapsed": False,
            },
            {
                "id": f"cell-{uuid.uuid4().hex[:8]}",
                "type": "code",
                "source": "import sys, platform\nprint(sys.version)\nprint(platform.platform())",
                "metadata": {},
                "collapsed": False,
                "executionCount": None,
                "outputs": [],
            },
        ],
    }


def read_local_notebook(path: str, *, create_if_missing: bool = False, session_name: str = "scratch") -> Dict[str, Any]:
    abs_path = os.path.abspath(os.path.expanduser(path))
    if not os.path.isfile(abs_path):
        if create_if_missing:
            nb = _default_scratch_nb(session_name)
            text = serialize_ipynb(nb)
            atomic_write_text(abs_path, text, mode=0o600)
            st = os.stat(abs_path)
            return {
                "ok": True,
                "location": "local",
                "path": abs_path,
                "hash": _sha256_text(text),
                "mtimeMs": int(st.st_mtime * 1000),
                "notebook": nb,
            }
        return {"ok": False, "error": f"Notebook file not found: {abs_path}"}
    try:
        with open(abs_path, "r", encoding="utf-8") as f:
            raw = f.read()
        st = os.stat(abs_path)
        return {
            "ok": True,
            "location": "local",
            "path": abs_path,
            "hash": _sha256_text(raw),
            "mtimeMs": int(st.st_mtime * 1000),
            "notebook": parse_ipynb_text(raw),
        }
    except BaseException as exc:
        return {"ok": False, "error": redact_secrets(str(exc))}


def write_local_notebook(
    path: str,
    notebook: Dict[str, Any],
    *,
    expected_hash: Optional[str] = None,
    force: bool = False,
) -> Dict[str, Any]:
    abs_path = os.path.abspath(os.path.expanduser(path))
    try:
        if not force and expected_hash and os.path.isfile(abs_path):
            with open(abs_path, "r", encoding="utf-8") as f:
                disk_raw = f.read()
            disk_hash = _sha256_text(disk_raw)
            if disk_hash != expected_hash:
                st = os.stat(abs_path)
                return {
                    "ok": False,
                    "conflict": True,
                    "location": "local",
                    "path": abs_path,
                    "diskHash": disk_hash,
                    "diskMtimeMs": int(st.st_mtime * 1000),
                    "diskNotebook": parse_ipynb_text(disk_raw),
                    "error": "Notebook changed on disk since last load.",
                }
        text = serialize_ipynb(notebook)
        atomic_write_text(abs_path, text, mode=0o600)
        st = os.stat(abs_path)
        return {
            "ok": True,
            "location": "local",
            "path": abs_path,
            "hash": _sha256_text(text),
            "mtimeMs": int(st.st_mtime * 1000),
        }
    except BaseException as exc:
        return {"ok": False, "error": redact_secrets(str(exc))}


async def read_remote_notebook(
    pool: ThreadPoolExecutor,
    adapter: ColabAdapter,
    session_name: str,
    remote_path: str,
) -> Dict[str, Any]:
    norm = remote_path.lstrip("/")
    with tempfile.TemporaryDirectory(prefix="cs-nb-") as td:
        tmp_local = os.path.join(td, "nb.ipynb")
        dl = await download_file(pool, adapter, session_name, norm, tmp_local)
        if not dl.get("ok"):
            return dl
        try:
            with open(tmp_local, "r", encoding="utf-8") as f:
                raw = f.read()
            return {
                "ok": True,
                "location": "remote",
                "path": norm,
                "hash": _sha256_text(raw),
                "mtimeMs": now_ms(),
                "notebook": parse_ipynb_text(raw),
            }
        except BaseException as exc:
            return {"ok": False, "error": redact_secrets(str(exc))}


async def write_remote_notebook(
    pool: ThreadPoolExecutor,
    adapter: ColabAdapter,
    session_name: str,
    remote_path: str,
    notebook: Dict[str, Any],
    *,
    expected_hash: Optional[str] = None,
    force: bool = False,
) -> Dict[str, Any]:
    norm = remote_path.lstrip("/")
    with tempfile.TemporaryDirectory(prefix="cs-nb-") as td:
        if not force and expected_hash:
            check_local = os.path.join(td, "check.ipynb")
            dl = await download_file(pool, adapter, session_name, norm, check_local)
            if dl.get("ok") and os.path.isfile(check_local):
                with open(check_local, "r", encoding="utf-8") as f:
                    disk_raw = f.read()
                disk_hash = _sha256_text(disk_raw)
                if disk_hash != expected_hash:
                    return {
                        "ok": False,
                        "conflict": True,
                        "location": "remote",
                        "path": norm,
                        "diskHash": disk_hash,
                        "diskMtimeMs": now_ms(),
                        "diskNotebook": parse_ipynb_text(disk_raw),
                        "error": "Remote notebook changed since last load.",
                    }
        text = serialize_ipynb(notebook)
        tmp_local = os.path.join(td, "save.ipynb")
        atomic_write_text(tmp_local, text, mode=0o600)
        up = await upload_file(pool, adapter, session_name, tmp_local, norm)
        if not up.get("ok"):
            return up
        return {"ok": True, "location": "remote", "path": norm, "hash": _sha256_text(text), "mtimeMs": now_ms()}


def export_session_log(
    adapter: ColabAdapter,
    name: str,
    output_path: str,
    *,
    lines: Optional[int] = None,
    event_type: Optional[str] = None,
) -> Dict[str, Any]:
    events = adapter.history.get_history(name)
    if event_type:
        events = [e for e in events if e.get("event_type") == event_type]
    if lines and lines > 0:
        events = events[-lines:]

    out_abs = os.path.abspath(os.path.expanduser(output_path))
    os.makedirs(os.path.dirname(out_abs), exist_ok=True)
    lower = out_abs.lower()

    if lower.endswith(".jsonl"):
        content = "\n".join(json.dumps(e, ensure_ascii=False) for e in events) + ("\n" if events else "")
    elif lower.endswith(".ipynb"):
        import nbformat
        from nbformat.v4 import new_code_cell, new_markdown_cell, new_notebook

        cells = [new_markdown_cell(f"# Colab Slide Session Log: `{name}`")]
        for ev in events:
            if ev.get("event_type") != "execution":
                continue
            cell = new_code_cell(ev.get("code", ""))
            for out in ev.get("outputs", []):
                node = to_nbformat_output(out)
                if node is not None:
                    cell.outputs.append(node)
            cells.append(cell)
        content = nbformat.writes(new_notebook(cells=cells))
    elif lower.endswith(".md"):
        parts = [f"# Colab Slide Session Log: `{name}`", ""]
        for ev in events:
            ts, et = ev.get("timestamp", ""), ev.get("event_type", "event")
            parts.append(f"## [{ts}] `{et}`")
            if et == "execution":
                parts.extend(["```python", str(ev.get("code", "")).rstrip(), "```"])
                for out in ev.get("outputs", []):
                    if out.get("output_type") == "stream":
                        parts.extend(["```text", str(out.get("text", "")).rstrip(), "```"])
                    elif out.get("output_type") == "error":
                        tb = "".join(out.get("traceback", [])) or f"{out.get('ename')}: {out.get('evalue')}"
                        parts.extend(["```text", tb.rstrip(), "```"])
            else:
                parts.extend(["```json", json.dumps(ev, ensure_ascii=False, indent=2), "```"])
            parts.append("")
        content = "\n".join(parts)
    else:
        content = "\n".join(
            f"[{ev.get('timestamp', '')}] {ev.get('event_type', 'event')}: {json.dumps(ev, ensure_ascii=False)}"
            for ev in events
        ) + ("\n" if events else "")

    atomic_write_text(out_abs, content, mode=0o600)
    return {"ok": True, "path": out_abs, "count": len(events)}
