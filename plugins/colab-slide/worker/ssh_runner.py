"""Async SSH key discovery (60s TTL cache) and native asyncio `colab ssh` runner."""

from __future__ import annotations

import asyncio
import os
from pathlib import Path
import shutil
import sys
import threading
import time
from typing import Any, Dict, List, Optional

_ED_OR_ECDSA_KEYS = ("id_ed25519.pub", "id_ecdsa.pub")
_SSH_ENV_TTL_SEC = 60.0
_SSH_ENV_LOCK = threading.Lock()
_SSH_ENV_CACHE: Optional[Dict[str, Any]] = None
_SSH_ENV_CACHE_TS = 0.0


def _is_executable_file(path: Optional[str]) -> bool:
    return bool(path and os.path.isfile(path) and os.access(path, os.X_OK))


def resolve_colab_bin(explicit: Optional[str] = None) -> Optional[str]:
    """Resolve executable `colab` CLI path from explicit arg, COLAB_BIN, PATH, or sys.executable dir."""
    for candidate in (
        explicit,
        os.environ.get("COLAB_BIN"),
        shutil.which("colab"),
        str(Path(sys.executable).with_name("colab")),
    ):
        cand = candidate.strip() if isinstance(candidate, str) else ""
        if cand and _is_executable_file(cand):
            return cand
    return None


def detect_ssh_env(force_refresh: bool = False) -> Dict[str, Any]:
    """Inspect local ssh binary and Ed25519/ECDSA public keys with 60s TTL cache."""
    global _SSH_ENV_CACHE, _SSH_ENV_CACHE_TS
    now = time.monotonic()
    with _SSH_ENV_LOCK:
        if not force_refresh and _SSH_ENV_CACHE is not None and (now - _SSH_ENV_CACHE_TS) < _SSH_ENV_TTL_SEC:
            return dict(_SSH_ENV_CACHE, keys=list(_SSH_ENV_CACHE["keys"]))

    ssh_bin = shutil.which("ssh")
    ssh_dir = Path(os.path.expanduser("~/.ssh"))
    found_keys: List[str] = []
    rsa_only = False
    if ssh_dir.is_dir():
        for name in _ED_OR_ECDSA_KEYS:
            if (ssh_dir / name).is_file():
                found_keys.append(str(ssh_dir / name))
        if not found_keys and ((ssh_dir / "id_rsa.pub").is_file() or (ssh_dir / "id_rsa").is_file()):
            rsa_only = True

    usable = bool(ssh_bin and found_keys)
    warning: Optional[str] = None
    if not ssh_bin:
        warning = "Local 'ssh' binary not found on PATH."
    elif rsa_only:
        warning = (
            "Only RSA key found in ~/.ssh/. Google Colab SSH rejects ssh-rsa; "
            "run `ssh-keygen -t ed25519` to enable SSH probes and keep-alive."
        )
    elif not found_keys:
        warning = (
            "No id_ed25519.pub or id_ecdsa.pub found in ~/.ssh/. "
            "Run `ssh-keygen -t ed25519` to enable SSH probes and keep-alive."
        )

    result: Dict[str, Any] = {
        "sshBin": ssh_bin,
        "keys": found_keys,
        "rsaOnly": rsa_only,
        "usable": usable,
        "warning": warning,
        "maxConcurrent": 5,
    }
    with _SSH_ENV_LOCK:
        _SSH_ENV_CACHE = dict(result, keys=list(found_keys))
        _SSH_ENV_CACHE_TS = now
    return result


def _classify_ssh_error(stderr_text: str, returncode: int) -> str:
    low = (stderr_text or "").lower()
    if "429" in low or "already-active-session" in low or "ssh session limit" in low:
        return "ssh_limit_429"
    if "unsupported key type" in low or "ssh-rsa" in low:
        return "rsa_unsupported"
    if "no ssh public key found" in low or "missing pubkey" in low:
        return "missing_key"
    if "401" in low or "authentication failed" in low:
        return "auth"
    if "404" in low or "not found" in low or "does not expose" in low:
        return "not_found"
    if "502" in low or "unreachable" in low:
        return "bad_gateway"
    return "ok" if returncode == 0 else "error"


async def run_ssh_command(
    session_name: str,
    remote_cmd: str,
    *,
    auth_provider: str = "oauth2",
    config_path: Optional[str] = None,
    public_api: Optional[bool] = None,
    colab_bin: Optional[str] = None,
    timeout_sec: float = 20.0,
) -> Dict[str, Any]:
    """Execute a one-shot remote command via native asyncio subprocess (`colab ssh -s <name> -- <cmd>`)."""
    env_info = detect_ssh_env()
    if not env_info["usable"]:
        return {
            "ok": False,
            "errorKind": "rsa_unsupported" if env_info["rsaOnly"] else "missing_key",
            "error": env_info["warning"] or "SSH is not available locally.",
            "stdout": "",
            "stderr": "",
        }

    binary = resolve_colab_bin(colab_bin)
    if not binary:
        return {
            "ok": False,
            "errorKind": "missing_colab_bin",
            "error": "colab CLI binary not found (set COLAB_BIN or add colab to PATH).",
            "stdout": "",
            "stderr": "",
        }

    argv: List[str] = [binary]
    if config_path:
        argv.extend(["--config", config_path])
    if auth_provider:
        argv.extend(["--auth", auth_provider])
    if public_api is True:
        argv.append("--public-api")
    elif public_api is False:
        argv.append("--no-public-api")
    argv.extend(["ssh", "-s", session_name, "--", remote_cmd])

    proc: Optional[asyncio.subprocess.Process] = None
    try:
        proc = await asyncio.create_subprocess_exec(
            *argv,
            stdin=asyncio.subprocess.DEVNULL,
            stdout=asyncio.subprocess.PIPE,
            stderr=asyncio.subprocess.PIPE,
        )
        stdout_b, stderr_b = await asyncio.wait_for(proc.communicate(), timeout=timeout_sec)
        stdout = stdout_b.decode("utf-8", errors="replace")
        stderr = stderr_b.decode("utf-8", errors="replace")
    except asyncio.TimeoutError:
        if proc is not None and proc.returncode is None:
            proc.kill()
            await proc.wait()
        return {
            "ok": False,
            "errorKind": "timeout",
            "error": f"SSH command timed out after {timeout_sec:.0f}s.",
            "stdout": "",
            "stderr": "",
        }
    except asyncio.CancelledError:
        if proc is not None and proc.returncode is None:
            proc.kill()
            await proc.wait()
        raise
    except Exception as exc:
        return {"ok": False, "errorKind": "error", "error": str(exc), "stdout": "", "stderr": ""}

    rc = proc.returncode if proc.returncode is not None else -1
    if rc == 0:
        return {"ok": True, "errorKind": "ok", "stdout": stdout, "stderr": stderr}

    err_text = (stderr or stdout or "").strip()
    return {
        "ok": False,
        "errorKind": _classify_ssh_error(err_text, rc),
        "returncode": rc,
        "error": err_text[:400] or f"SSH exited with code {rc}",
        "stdout": stdout,
        "stderr": stderr,
    }
