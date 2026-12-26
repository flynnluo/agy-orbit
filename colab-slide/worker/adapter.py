"""Thread-safe adapter over colab_cli internal APIs (single isolation layer for version drift)."""

from __future__ import annotations

from datetime import datetime, timezone
import importlib.metadata
import os
from pathlib import Path
import re
import shutil
import sys
import threading
import time
from typing import Any, Callable, Dict, List, Optional, Set, Tuple
import urllib.parse
import uuid

from colab_cli.auth import AuthProvider, get_credentials
from colab_cli.client import (
    Accelerator,
    Client,
    ColabRequestError,
    Prod,
    Shape,
    Variant,
    shape_display_label,
)
from colab_cli.common import TOKEN_REFRESH_MARGIN
from colab_cli.history import HistoryLogger
from colab_cli.state import SessionState, SettingsStore, StateStore
from colab_cli.utils import get_status_code

_SECRET_RE = re.compile(
    r"(?i)(token|access_token|refresh_token|client_secret|authorization|cookie)"
    r"([\"']?\s*[:=]\s*[\"']?)((?:bearer\s+)?[^\"'\s&,\r\n]{6,})"
)
_GOOGLE_TOKEN_RE = re.compile(r"\b(?:ya29\.[A-Za-z0-9._-]{10,}|1//[A-Za-z0-9._-]{10,})\b")


def now_ms() -> int:
    return int(time.time() * 1000)


def redact_secrets(text: str) -> str:
    if not text:
        return ""
    out = _SECRET_RE.sub(lambda m: f"{m.group(1)}{m.group(2)}REDACTED", text)
    return _GOOGLE_TOKEN_RE.sub("REDACTED", out)


def build_web_url(endpoint: str, host: str = "https://colab.research.google.com") -> str:
    host_clean = host.rstrip("/")
    backend_path = f"/tun/m/{endpoint}"
    dbu_value = urllib.parse.quote(backend_path, safe="")
    return f"{host_clean}/notebooks/empty.ipynb?dbu={dbu_value}#datalabBackendUrl={host_clean}{backend_path}"


def resolve_colab_bin(explicit: Optional[str] = None) -> Optional[str]:
    for candidate in (
        explicit,
        os.environ.get("COLAB_BIN"),
        shutil.which("colab"),
        str(Path(sys.executable).with_name("colab")),
    ):
        cand = candidate.strip() if isinstance(candidate, str) else ""
        if cand and os.path.isfile(cand) and os.access(cand, os.X_OK):
            return cand
    return None

GPU_MAP: Dict[str, Accelerator] = {
    "t4": Accelerator.T4,
    "l4": Accelerator.L4,
    "g4": Accelerator.G4,
    "h100": Accelerator.H100,
    "a100": Accelerator.A100,
}
TPU_MAP: Dict[str, Accelerator] = {
    "v5e1": Accelerator.V5E1,
    "v6e1": Accelerator.V6E1,
}


def _pkg_version(name: str) -> str:
    try:
        return importlib.metadata.version(name)
    except Exception:
        return "unknown"


def _hw_label(accelerator: str) -> str:
    return "CPU" if accelerator == "NONE" else accelerator


class ColabAdapter:
    """Thread-safe wrapper around colab_cli Client, StateStore, SettingsStore, and HistoryLogger."""

    def __init__(self) -> None:
        self._lock = threading.RLock()
        self.config_path: Optional[str] = os.environ.get("COLAB_CONFIG_PATH") or None
        default_cli_dir = os.path.expanduser("~/.config/colab-cli")
        cli_dir = os.path.dirname(os.path.abspath(os.path.expanduser(self.config_path))) if self.config_path else default_cli_dir
        os.makedirs(cli_dir, mode=0o700, exist_ok=True)
        if os.path.abspath(cli_dir) != os.path.abspath(default_cli_dir):
            os.makedirs(default_cli_dir, mode=0o700, exist_ok=True)
        self.client_oauth_config = os.path.expanduser("~/.colab-cli-oauth-config.json")
        self.colab_bin: Optional[str] = resolve_colab_bin()

        auth_env = (os.environ.get("COLAB_AUTH") or "oauth2").strip().lower()
        self.auth_provider = AuthProvider.ADC if auth_env == "adc" else AuthProvider.OAUTH2

        pub_env = os.environ.get("COLAB_PUBLIC_API")
        self.public_api_override: Optional[bool] = (
            None
            if pub_env is None or pub_env == ""
            else pub_env.strip().lower() in ("1", "true", "yes", "on")
        )

        self._store = StateStore(self.config_path)
        self._settings_store = SettingsStore()
        self._history = HistoryLogger()
        self._client: Optional[Client] = None
        self._creds: Any = None
        self._last_auth_error: Optional[str] = None

    def configure(
        self,
        *,
        auth_provider: Optional[str] = None,
        public_api: Optional[bool] = None,
        config_path: Optional[str] = None,
    ) -> Dict[str, Any]:
        with self._lock:
            changed = False
            if auth_provider is not None:
                ap = AuthProvider.ADC if auth_provider.strip().lower() == "adc" else AuthProvider.OAUTH2
                if ap != self.auth_provider:
                    self.auth_provider = ap
                    changed = True
            if public_api is not None and public_api != self.public_api_override:
                self.public_api_override = public_api
                changed = True
            if config_path is not None:
                norm = config_path.strip() or None
                if norm != self.config_path:
                    self.config_path = norm
                    self._store = StateStore(self.config_path)
                    changed = True
            if changed:
                self._client = None
                self._creds = None
                self._last_auth_error = None
            return self.get_config()

    def get_config(self) -> Dict[str, Any]:
        settings = self._settings_store.load()
        effective_public = (
            self.public_api_override
            if self.public_api_override is not None
            else bool(settings.use_public_api)
        )
        return {
            "authProvider": self.auth_provider.value,
            "publicApi": effective_public,
            "publicApiOverride": self.public_api_override,
            "configPath": self._store.path,
            "colabBin": self.colab_bin,
        }

    def effective_public_api(self) -> bool:
        if self.public_api_override is not None:
            return self.public_api_override
        return bool(self._settings_store.load().use_public_api)

    def _get_client(self, force_reauth: bool = False) -> Client:
        with self._lock:
            if self._client is None or force_reauth:
                creds = get_credentials(self.client_oauth_config, provider=self.auth_provider)
                self._creds = creds
                self._client = Client(
                    Prod(),
                    creds,
                    use_public_api=self.effective_public_api(),
                    settings_store=self._settings_store,
                )
                self._last_auth_error = None
            return self._client

    @property
    def store(self) -> StateStore:
        return self._store

    @property
    def history(self) -> HistoryLogger:
        return self._history

    def get_session(self, name: str) -> Optional[SessionState]:
        with self._lock:
            return self._store.get(name)

    def list_sessions_local(self) -> Dict[str, SessionState]:
        with self._lock:
            return dict(self._store.list())

    def save_session(self, s: SessionState) -> None:
        with self._lock:
            self._store.add(s)

    def update_session(self, name: str, mutator: Callable[[SessionState], None]) -> Optional[SessionState]:
        with self._lock:
            cur = self._store.get(name)
            if cur is None:
                return None
            mutator(cur)
            self._store.add(cur)
            return cur

    def remove_session(self, name: str) -> None:
        with self._lock:
            self._store.remove(name)

    def health(self) -> Dict[str, Any]:
        return {
            "ok": True,
            "pythonVersion": sys.version.split()[0],
            "colabCliVersion": _pkg_version("google-colab-cli"),
            "jkcVersion": _pkg_version("jupyter-kernel-client"),
            "config": self.get_config(),
        }

    def get_usage(self) -> Dict[str, Any]:
        try:
            client = self._get_client()
            eligible_gpus: Optional[List[str]] = None
            eligible_tpus: Optional[List[str]] = None
            try:
                url = f"{client.colab_domain.rstrip('/')}/tun/m/ccu-info"
                raw = client._issue_request(url, schema=dict)
                if isinstance(raw, dict) and "currentBalance" in raw:
                    balance = float(raw["currentBalance"])
                    rate = float(raw.get("consumptionRateHourly", 0.0))
                    count = int(raw.get("assignmentsCount", 0))
                    if isinstance(raw.get("eligibleGpus"), list):
                        eligible_gpus = [str(g).upper() for g in raw["eligibleGpus"]]
                    if isinstance(raw.get("eligibleTpus"), list):
                        eligible_tpus = [str(t).upper() for t in raw["eligibleTpus"]]
                else:
                    raise ValueError("Unexpected ccu-info payload")
            except Exception:
                info = client.get_consumption_user_info()
                balance = float(info.paid_compute_units_balance)
                rate = float(info.consumption_rate_hourly)
                count = int(info.assignments_count)

            est_hours = (balance / rate) if rate > 0 else None
            out: Dict[str, Any] = {
                "ok": True,
                "balance": balance,
                "rateHourly": rate,
                "assignmentsCount": count,
                "estimatedHours": est_hours,
                "sampledAt": now_ms(),
            }
            if eligible_gpus is not None:
                out["eligibleGpus"] = eligible_gpus
            if eligible_tpus is not None:
                out["eligibleTpus"] = eligible_tpus
            return out
        except BaseException as exc:
            msg = redact_secrets(str(exc))
            if "401" in msg or "403" in msg or "auth" in msg.lower():
                self._last_auth_error = msg
            return {"ok": False, "error": msg}

    def list_endpoints(self) -> Dict[str, Any]:
        try:
            client = self._get_client()
            return {"ok": True, "endpoints": [a.endpoint for a in client.list_assignments()]}
        except BaseException as exc:
            return {"ok": False, "error": redact_secrets(str(exc)), "endpoints": []}

    def _serialize_session(
        self,
        s: SessionState,
        *,
        is_orphan: bool = False,
        busy_label: Optional[str] = None,
    ) -> Dict[str, Any]:
        last_exec = None
        if s.last_execution:
            f, cell, ts = s.last_execution
            last_exec = {"file": f, "cell": cell, "time": ts}
        return {
            "name": s.name,
            "endpoint": s.endpoint,
            "variant": s.variant,
            "accelerator": s.accelerator,
            "hardwareLabel": _hw_label(s.accelerator),
            "machineShape": s.machine_shape,
            "shapeLabel": shape_display_label(s.machine_shape),
            "status": "busy" if (busy_label or s.running) else "idle",
            "running": busy_label or s.running,
            "kernelId": s.kernel_id,
            "sessionId": s.session_id,
            "tokenExpiresAt": s.token_expires_at.isoformat() if s.token_expires_at else None,
            "lastExecution": last_exec,
            "isOrphan": is_orphan,
            "webUrl": build_web_url(s.endpoint),
        }

    @staticmethod
    def _apply_proxy_info(s: SessionState, info: Any) -> None:
        s.token = info.token
        s.url = info.url
        s.token_expires_at = info.expires_at()

    def sync_sessions(self) -> Dict[str, Any]:
        """Reconcile local StateStore with backend assignments; surface [?] orphans."""
        local_sessions = self.list_sessions_local()
        pruned: List[str] = []
        try:
            client = self._get_client()
            assignments = client.list_assignments()
        except BaseException as exc:
            auth_error = redact_secrets(str(exc))
            self._last_auth_error = auth_error
            return {
                "ok": False,
                "error": auth_error,
                "sessions": [self._serialize_session(s) for s in local_sessions.values()],
                "orphans": [],
                "pruned": [],
            }

        by_endpoint = {a.endpoint: a for a in assignments}
        active_sessions: List[Dict[str, Any]] = []
        known_endpoints = set()

        with self._lock:
            current_local = dict(self._store.list())
            for name, s in list(current_local.items()):
                if s.endpoint not in by_endpoint:
                    # Only prune sessions that existed before snapshot to avoid racing new assigns.
                    if name in local_sessions and local_sessions[name].endpoint == s.endpoint:
                        self._store.remove(name)
                        self._history.log_event(name, "session_terminated", {"reason": "pruned"})
                        pruned.append(name)
                    else:
                        known_endpoints.add(s.endpoint)
                        active_sessions.append(self._serialize_session(s))
                else:
                    a = by_endpoint[s.endpoint]
                    self._apply_proxy_info(s, a.runtime_proxy_info)
                    s.accelerator = a.accelerator.value
                    s.variant = a.variant.name
                    s.machine_shape = a.machine_shape.name
                    self._store.add(s)
                    known_endpoints.add(s.endpoint)
                    active_sessions.append(self._serialize_session(s))

        orphans = [
            {
                "name": "?",
                "endpoint": a.endpoint,
                "variant": a.variant.name,
                "accelerator": a.accelerator.value,
                "hardwareLabel": _hw_label(a.accelerator.value),
                "machineShape": a.machine_shape.name,
                "shapeLabel": shape_display_label(a.machine_shape.name),
                "status": "idle",
                "running": None,
                "kernelId": None,
                "sessionId": None,
                "tokenExpiresAt": a.runtime_proxy_info.expires_at().isoformat(),
                "lastExecution": None,
                "isOrphan": True,
                "webUrl": build_web_url(a.endpoint),
            }
            for a in assignments
            if a.endpoint not in known_endpoints
        ]
        return {"ok": True, "sessions": active_sessions, "orphans": orphans, "pruned": pruned}

    def get_session_refreshed(self, name: str) -> SessionState:
        s = self.get_session(name)
        if s is None:
            raise KeyError(f"Session '{name}' not found locally.")
        now = datetime.now(timezone.utc)
        needs_refresh = (
            not s.token
            or not s.url
            or s.token_expires_at is None
            or (s.token_expires_at - now) <= TOKEN_REFRESH_MARGIN
        )
        if needs_refresh:
            client = self._get_client()
            by_endpoint = {a.endpoint: a for a in client.list_assignments()}
            with self._lock:
                cur = self._store.get(name)
                if cur is None:
                    raise FileNotFoundError(f"Session '{name}' no longer exists locally.")
                if cur.endpoint not in by_endpoint:
                    self._store.remove(name)
                    self._history.log_event(name, "session_terminated", {"reason": "pruned"})
                    raise FileNotFoundError(f"Session '{name}' no longer exists on server.")
                self._apply_proxy_info(cur, by_endpoint[cur.endpoint].runtime_proxy_info)
                self._store.add(cur)
                return cur
        return s

    def _auto_web_name(self, accelerator: str) -> str:
        hw_slug = re.sub(r"[^a-z0-9]+", "", _hw_label(accelerator).lower()) or "vm"
        existing = set(self.list_sessions_local().keys())
        n = 1
        while f"web-{hw_slug}-{n}" in existing:
            n += 1
        return f"web-{hw_slug}-{n}"

    def adopt_orphan(self, endpoint: str, name: Optional[str] = None) -> Dict[str, Any]:
        client = self._get_client()
        assignments = client.list_assignments()
        target = next((a for a in assignments if a.endpoint == endpoint), None)
        if target is None:
            return {"ok": False, "error": f"Server assignment '{endpoint}' not found."}
        requested = name.strip() if isinstance(name, str) else ""
        chosen_name = requested[:48] if requested else self._auto_web_name(target.accelerator.value)
        s = SessionState(
            name=chosen_name,
            token=target.runtime_proxy_info.token,
            url=target.runtime_proxy_info.url,
            endpoint=target.endpoint,
            token_expires_at=target.runtime_proxy_info.expires_at(),
            variant=target.variant.name,
            accelerator=target.accelerator.value,
            machine_shape=target.machine_shape.name,
        )
        self.save_session(s)
        self._history.log_event(
            chosen_name,
            "session_created",
            {
                "endpoint": target.endpoint,
                "variant": s.variant,
                "accelerator": s.accelerator,
                "machine_shape": s.machine_shape,
                "adopted": True,
            },
        )
        return {"ok": True, "session": self._serialize_session(s)}

    def rename_session(self, old_name: str, new_name: str) -> Dict[str, Any]:
        old = (old_name or "").strip()
        nxt = (new_name or "").strip()[:48]
        if not old or not nxt:
            return {"ok": False, "error": "Both old and new session names are required."}
        with self._lock:
            cur = self._store.get(old)
            if cur is None:
                return {"ok": False, "error": f"Session '{old}' not found locally."}
            if old == nxt:
                return {"ok": True, "oldName": old, "session": self._serialize_session(cur)}
            if self._store.get(nxt) is not None:
                return {"ok": False, "error": f"Session '{nxt}' already exists."}
            self._store.remove(old)
            cur.name = nxt
            self._store.add(cur)
        self._history.log_event(
            nxt,
            "session_renamed",
            {"from": old, "to": nxt, "endpoint": cur.endpoint},
        )
        return {"ok": True, "oldName": old, "session": self._serialize_session(cur)}

    def _resolve_candidate(
        self,
        gpu: Optional[str] = None,
        tpu: Optional[str] = None,
        high_mem: bool = False,
    ) -> Tuple[Variant, Accelerator, Shape, Optional[str]]:
        from assign_ops import resolve_candidate
        return resolve_candidate(gpu=gpu, tpu=tpu, high_mem=high_mem)

    def _try_reconcile_assignment(
        self,
        client: Client,
        *,
        name: str,
        known_before: Set[str],
        expected_accelerator: str,
        warning: Optional[str],
        reason: str,
        cancel_flag: Optional[threading.Event] = None,
    ) -> Optional[Dict[str, Any]]:
        from assign_ops import try_reconcile_assignment
        return try_reconcile_assignment(
            self,
            client,
            name=name,
            known_before=known_before,
            expected_accelerator=expected_accelerator,
            warning=warning,
            reason=reason,
            cancel_flag=cancel_flag,
        )

    def assign_once(
        self,
        *,
        name: str,
        gpu: Optional[str] = None,
        tpu: Optional[str] = None,
        high_mem: bool = False,
        before_endpoints: Optional[List[str]] = None,
        notebook_hash: Optional[str] = None,
        cancel_flag: Optional[threading.Event] = None,
    ) -> Dict[str, Any]:
        from assign_ops import assign_once as _assign_once
        return _assign_once(
            self,
            name=name,
            gpu=gpu,
            tpu=tpu,
            high_mem=high_mem,
            before_endpoints=before_endpoints,
            notebook_hash=notebook_hash,
            cancel_flag=cancel_flag,
        )

    def stop_session(
        self,
        *,
        name: Optional[str] = None,
        endpoint: Optional[str] = None,
        shutdown_kernel_fn: Optional[Any] = None,
        reason: str = "user_requested",
    ) -> Dict[str, Any]:
        client = self._get_client()
        s = self.get_session(name) if name else None
        if s is not None:
            if shutdown_kernel_fn:
                try:
                    shutdown_kernel_fn(name, s)
                except Exception:
                    pass
            try:
                client.unassign(s.endpoint)
            except ColabRequestError as exc:
                if get_status_code(exc) != 404:
                    raise
            self.remove_session(s.name)
            self._history.log_event(s.name, "session_terminated", {"reason": reason})
            return {"ok": True, "name": s.name, "endpoint": s.endpoint}

        if not endpoint:
            return {"ok": True, "name": name, "alreadyGone": True} if name else {"ok": False, "error": "Provide session name or endpoint."}
        try:
            client.unassign(endpoint)
        except ColabRequestError as exc:
            if get_status_code(exc) != 404:
                return {"ok": False, "error": redact_secrets(str(exc))}

        with self._lock:
            for local_name, local_s in list(self._store.list().items()):
                if local_s.endpoint == endpoint:
                    if shutdown_kernel_fn:
                        try:
                            shutdown_kernel_fn(local_name, local_s)
                        except Exception:
                            pass
                    self._store.remove(local_name)
        self._history.log_event(endpoint, "session_terminated", {"reason": reason})
        return {"ok": True, "name": None, "endpoint": endpoint}

    def get_web_url(self, *, name: Optional[str] = None, endpoint: Optional[str] = None) -> Dict[str, Any]:
        if endpoint:
            return {"ok": True, "url": build_web_url(endpoint), "endpoint": endpoint}
        if not name:
            return {"ok": False, "error": "Provide session name or endpoint."}
        s = self.get_session(name)
        if not s:
            return {"ok": False, "error": f"Session '{name}' not found."}
        return {"ok": True, "url": build_web_url(s.endpoint), "endpoint": s.endpoint}

    def get_history(self, name: str, limit: int = 80) -> List[Dict[str, Any]]:
        events = self._history.get_history(name)
        return events[-limit:] if limit > 0 else events

    def diagnostics(self, check_tokeninfo: bool = True) -> Dict[str, Any]:
        from diagnostics_ops import run_diagnostics
        return run_diagnostics(self, check_tokeninfo=check_tokeninfo)
