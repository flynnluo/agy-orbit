"""Shared protocol helpers, redaction, constants, and normalization for Colab Slide."""

from __future__ import annotations

import json
import os
import re
import tempfile
import time
from typing import Any, Dict, List, Optional
import urllib.parse

APP_NAME = "colab-slide"
APP_DISPLAY_NAME = "Colab Slide"

_SECRET_RE = re.compile(
    r"(?i)(token|access_token|refresh_token|client_secret|authorization|cookie)"
    r"([\"']?\s*[:=]\s*[\"']?)((?:bearer\s+)?[^\"'\s&,\r\n]{6,})"
)
_GOOGLE_TOKEN_RE = re.compile(r"\b(?:ya29\.[A-Za-z0-9._-]{10,}|1//[A-Za-z0-9._-]{10,})\b")

HIGH_MEM_ONLY = frozenset({"L4", "V5E1", "V6E1"})
VALID_PROBE_INTERVALS = frozenset({0, 30, 60, 180, 300})
SEVEN_DAYS_MS = 7 * 24 * 60 * 60 * 1000
MAX_CCU_SAMPLES = 2000


def now_ms() -> int:
    return int(time.time() * 1000)


def redact_secrets(text: str) -> str:
    if not text:
        return ""
    out = _SECRET_RE.sub(lambda m: f"{m.group(1)}{m.group(2)}REDACTED", text)
    return _GOOGLE_TOKEN_RE.sub("REDACTED", out)


def safe_slug(raw: str, fallback: str = "session", max_len: int = 40) -> str:
    cleaned = re.sub(r"[^a-zA-Z0-9._-]+", "-", (raw or "").strip()).strip("-._")
    return (cleaned or fallback)[:max_len]


def format_candidate_label(c: Dict[str, Any]) -> str:
    if c.get("cpu") or (not c.get("gpu") and not c.get("tpu")):
        return "CPU-HM" if c.get("highMem") else "CPU"
    base = str(c.get("tpu") or c.get("gpu") or "CPU").upper()
    if c.get("highMem") and base not in HIGH_MEM_ONLY:
        return f"{base}-HM"
    return base


def build_web_url(endpoint: str, host: str = "https://colab.research.google.com") -> str:
    host_clean = host.rstrip("/")
    backend_path = f"/tun/m/{endpoint}"
    dbu_value = urllib.parse.quote(backend_path, safe="")
    return f"{host_clean}/notebooks/empty.ipynb?dbu={dbu_value}#datalabBackendUrl={host_clean}{backend_path}"


def to_nbformat_output(out: Dict[str, Any]) -> Optional[Any]:
    """Convert a Jupyter/history output dict to an nbformat.v4 output node."""
    from nbformat.v4 import new_output

    otype = out.get("output_type")
    if otype == "stream":
        return new_output("stream", name=out.get("name", "stdout"), text=out.get("text", ""))
    if otype == "error":
        return new_output(
            "error",
            ename=out.get("ename", "Error"),
            evalue=out.get("evalue", ""),
            traceback=out.get("traceback", []),
        )
    if "data" in out:
        return new_output(
            otype if otype in ("display_data", "execute_result") else "display_data",
            data=out.get("data", {}),
            metadata=out.get("metadata", {}),
        )
    return None


def normalize_ccu_history(samples: List[Dict[str, Any]], limit: Optional[int] = None) -> List[Dict[str, Any]]:
    """Filter invalid points, sort chronologically, deduplicate timestamps, keep trailing `limit`."""
    by_ts: Dict[int, Dict[str, Any]] = {}
    for s in samples:
        if not isinstance(s, dict):
            continue
        ts = s.get("timestamp")
        bal = s.get("balance")
        rate = s.get("rateHourly")
        if not all(isinstance(v, (int, float)) and v == v for v in (ts, bal, rate)):
            continue
        by_ts[int(ts)] = {
            "timestamp": int(ts),
            "balance": float(bal),
            "rateHourly": float(rate),
            "assignmentsCount": int(s.get("assignmentsCount") or 0),
        }
    ordered = [by_ts[k] for k in sorted(by_ts.keys())]
    return ordered[-limit:] if limit and limit > 0 else ordered


def clamp_num(val: Any, lo: float, hi: float, fallback: float, as_int: bool = False) -> float | int:
    if isinstance(val, bool) or not isinstance(val, (int, float)) or val != val:
        return int(round(fallback)) if as_int else float(fallback)
    clamped = max(lo, min(hi, float(val)))
    return int(round(clamped)) if as_int else clamped


def default_settings_from_env() -> Dict[str, Any]:
    auth_env = (os.environ.get("COLAB_AUTH") or "oauth2").strip().lower()
    pub_env = os.environ.get("COLAB_PUBLIC_API")
    public_api: Optional[bool]
    if pub_env is None or pub_env == "":
        public_api = None
    else:
        public_api = pub_env.strip().lower() in ("1", "true", "yes", "on")
    return {
        "authProvider": "adc" if auth_env == "adc" else "oauth2",
        "publicApi": public_api,
        "probeIntervalSec": 60,
        "preferSshProbe": True,
        "defaultKeepAliveMode": "kernel",
        "defaultKeepAliveIntervalMin": 10,
        "defaultKeepAliveMaxHours": 4,
        "lowCcuWarnThreshold": 10,
        "lowCcuAutoStopEnabled": False,
        "lowCcuAutoStopThreshold": 2,
    }


def normalize_settings_patch(current: Dict[str, Any], patch: Dict[str, Any]) -> Dict[str, Any]:
    nxt = dict(current)
    if patch.get("authProvider") in ("oauth2", "adc"):
        nxt["authProvider"] = patch["authProvider"]
    if "publicApi" in patch and (patch["publicApi"] is None or isinstance(patch["publicApi"], bool)):
        nxt["publicApi"] = patch["publicApi"]
    p_int = patch.get("probeIntervalSec")
    if isinstance(p_int, (int, float)) and not isinstance(p_int, bool) and int(p_int) in VALID_PROBE_INTERVALS:
        nxt["probeIntervalSec"] = int(p_int)
    if isinstance(patch.get("preferSshProbe"), bool):
        nxt["preferSshProbe"] = patch["preferSshProbe"]
    if patch.get("defaultKeepAliveMode") in ("kernel", "ssh"):
        nxt["defaultKeepAliveMode"] = patch["defaultKeepAliveMode"]
    if "defaultKeepAliveIntervalMin" in patch:
        nxt["defaultKeepAliveIntervalMin"] = clamp_num(
            patch["defaultKeepAliveIntervalMin"], 2, 30, current["defaultKeepAliveIntervalMin"], as_int=True
        )
    if "defaultKeepAliveMaxHours" in patch:
        nxt["defaultKeepAliveMaxHours"] = clamp_num(
            patch["defaultKeepAliveMaxHours"], 0.5, 24, current["defaultKeepAliveMaxHours"]
        )
    if "lowCcuWarnThreshold" in patch:
        nxt["lowCcuWarnThreshold"] = clamp_num(patch["lowCcuWarnThreshold"], 0, 10000, current["lowCcuWarnThreshold"])
    if isinstance(patch.get("lowCcuAutoStopEnabled"), bool):
        nxt["lowCcuAutoStopEnabled"] = patch["lowCcuAutoStopEnabled"]
    if "lowCcuAutoStopThreshold" in patch:
        nxt["lowCcuAutoStopThreshold"] = clamp_num(
            patch["lowCcuAutoStopThreshold"], 0, 10000, current["lowCcuAutoStopThreshold"]
        )
    return nxt


def normalize_candidates(raw: Any) -> List[Dict[str, Any]]:
    if not isinstance(raw, list):
        return []
    out: List[Dict[str, Any]] = []
    for item in raw:
        if not isinstance(item, dict):
            continue
        cand: Dict[str, Any] = {}
        gpu = item.get("gpu")
        tpu = item.get("tpu")
        if isinstance(gpu, str) and gpu.strip():
            cand["gpu"] = gpu.strip().upper()
        if isinstance(tpu, str) and tpu.strip():
            cand["tpu"] = tpu.strip().lower()
        if item.get("cpu"):
            cand["cpu"] = True
        if item.get("highMem"):
            cand["highMem"] = True
        if cand.get("gpu") or cand.get("tpu") or cand.get("cpu"):
            out.append(cand)
    return out


def normalize_env_map(raw: Any) -> Optional[Dict[str, str]]:
    if not isinstance(raw, dict):
        return None
    out: Dict[str, str] = {}
    for k, v in raw.items():
        if isinstance(k, str) and re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", k) and isinstance(v, str):
            out[k] = v
    return out or None


def normalize_profile(raw: Dict[str, Any]) -> Dict[str, Any]:
    name = str(raw.get("name") or "").strip()[:48]
    if not name:
        raise ValueError("Profile name is required.")
    pid = safe_slug(str(raw.get("id") or name.lower()), fallback="profile", max_len=48)
    candidates = normalize_candidates(raw.get("candidates")) or [{"gpu": "T4"}, {"cpu": True}]
    mode = "queue" if raw.get("mode") == "queue" else "fallback"
    ka_raw = raw.get("keepAlive") if isinstance(raw.get("keepAlive"), dict) else {}
    keep_alive = {
        "enabled": bool(ka_raw.get("enabled", False)),
        "mode": "ssh" if ka_raw.get("mode") == "ssh" else "kernel",
        "intervalMin": clamp_num(ka_raw.get("intervalMin"), 2, 30, 10, as_int=True),
        "maxHours": clamp_num(ka_raw.get("maxHours"), 0.5, 24, 4),
        "stopOnExpire": bool(ka_raw.get("stopOnExpire", False)),
    }
    uploads = [
        {"localPath": str(u["localPath"]).strip(), "remotePath": str(u["remotePath"]).strip()}
        for u in (raw.get("uploads") or [])
        if isinstance(u, dict) and u.get("localPath") and u.get("remotePath")
    ]
    outputs = [
        {
            "remotePath": str(o["remotePath"]).strip(),
            "localPath": str(o["localPath"]).strip(),
            "tarGz": bool(o.get("tarGz", False)),
        }
        for o in (raw.get("outputs") or [])
        if isinstance(o, dict) and o.get("remotePath") and o.get("localPath")
    ]
    args = [str(a) for a in (raw.get("args") or [])] if isinstance(raw.get("args"), list) else []
    startup_script = str(raw["startupScript"]).strip() if raw.get("startupScript") else None
    ts = now_ms()
    return {
        "id": pid,
        "name": name,
        "description": str(raw.get("description") or "").strip()[:160],
        "candidates": candidates,
        "mode": mode,
        "pollIntervalSec": clamp_num(raw.get("pollIntervalSec"), 10, 300, 45, as_int=True),
        "maxWaitMin": clamp_num(raw.get("maxWaitMin"), 1, 360, 60, as_int=True),
        "keepAlive": keep_alive,
        "startupScript": startup_script,
        "args": args,
        "envVars": normalize_env_map(raw.get("envVars")) or {},
        "uploads": uploads,
        "outputs": outputs,
        "updatedAt": int(raw.get("updatedAt") or ts),
    }


def atomic_write_text(path: str, content: str, mode: int = 0o600) -> None:
    parent = os.path.dirname(os.path.abspath(path))
    os.makedirs(parent, exist_ok=True)
    fd, tmp = tempfile.mkstemp(prefix=".cs-tmp-", dir=parent)
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as f:
            f.write(content)
            f.flush()
            os.fsync(f.fileno())
        os.chmod(tmp, mode)
        os.replace(tmp, path)
    except BaseException:
        try:
            os.unlink(tmp)
        except OSError:
            pass
        raise


def atomic_write_json(path: str, data: Any, mode: int = 0o600) -> None:
    atomic_write_text(path, json.dumps(data, ensure_ascii=False, indent=2) + "\n", mode=mode)
