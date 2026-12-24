"""Single-writer atomic persistence under ~/.config/colab-slide/."""

from __future__ import annotations

from datetime import datetime, timezone
import json
import os
import threading
from typing import Any, Callable, Dict, List, Optional, TypeVar

from protocol import (
    MAX_CCU_SAMPLES,
    SEVEN_DAYS_MS,
    atomic_write_json,
    atomic_write_text,
    default_settings_from_env,
    normalize_ccu_history,
    normalize_profile,
    normalize_settings_patch,
    now_ms,
    redact_secrets,
    safe_slug,
)

T = TypeVar("T")

_COMPACT_LINES_THRESHOLD = 3000
_MAX_LOG_BYTES = 2 * 1024 * 1024


def resolve_slide_home() -> str:
    env = (os.environ.get("COLAB_SLIDE_HOME") or "").strip()
    return os.path.abspath(os.path.expanduser(env)) if env else os.path.expanduser("~/.config/colab-slide")


class _JsonFileStore:
    """Thread-safe atomic JSON file helper with fallback default."""

    def __init__(self, path: str, default_factory: Callable[[], Any]) -> None:
        self.path = path
        self._default_factory = default_factory
        self._lock = threading.Lock()

    def load(self) -> Any:
        with self._lock:
            if not os.path.isfile(self.path):
                return self._default_factory()
            try:
                with open(self.path, "r", encoding="utf-8") as f:
                    return json.load(f)
            except Exception:
                return self._default_factory()

    def save(self, data: Any) -> None:
        with self._lock:
            atomic_write_json(self.path, data)


class SlideStore:
    """Single-writer storage for Colab Slide settings, profiles, history, queues, jobs, images, and logs."""

    def __init__(self, home_dir: Optional[str] = None) -> None:
        self.home_dir = home_dir or resolve_slide_home()
        self.images_dir = os.path.join(self.home_dir, "images")
        self.notebooks_dir = os.path.join(self.home_dir, "notebooks")
        self.ccu_history_path = os.path.join(self.home_dir, "ccu-history.jsonl")
        self.log_path = os.path.join(self.home_dir, "slide.log")

        self._settings = _JsonFileStore(os.path.join(self.home_dir, "settings.json"), default_settings_from_env)
        self._profiles = _JsonFileStore(os.path.join(self.home_dir, "profiles.json"), list)
        self._queues = _JsonFileStore(os.path.join(self.home_dir, "queues.json"), list)
        self._jobs = _JsonFileStore(os.path.join(self.home_dir, "jobs.json"), list)
        self._keepalive = _JsonFileStore(os.path.join(self.home_dir, "keepalive.json"), dict)
        self._bindings = _JsonFileStore(os.path.join(self.home_dir, "notebook-bindings.json"), dict)

        self._log_lock = threading.Lock()
        self._log_bytes: Optional[int] = None
        self._ccu_lock = threading.Lock()
        self.ensure_dirs()

    def ensure_dirs(self) -> None:
        for p in (self.home_dir, self.images_dir, self.notebooks_dir):
            os.makedirs(p, mode=0o700, exist_ok=True)

    def scratch_notebook_path(self, session_name: str) -> str:
        self.ensure_dirs()
        return os.path.join(self.notebooks_dir, f"{safe_slug(session_name, 'scratch')}.ipynb")

    # ---- settings ----
    def load_settings(self) -> Dict[str, Any]:
        defaults = default_settings_from_env()
        raw = self._settings.load()
        if not isinstance(raw, dict):
            return defaults
        return normalize_settings_patch(defaults, raw)

    def save_settings(self, settings: Dict[str, Any]) -> None:
        self._settings.save(settings)

    # ---- profiles ----
    def load_profiles(self) -> List[Dict[str, Any]]:
        raw = self._profiles.load()
        if not isinstance(raw, list):
            return []
        out: List[Dict[str, Any]] = []
        for item in raw:
            if isinstance(item, dict):
                try:
                    out.append(normalize_profile(item))
                except ValueError:
                    continue
        return out

    def save_profiles(self, profiles: List[Dict[str, Any]]) -> None:
        self._profiles.save(profiles)

    def upsert_profile(self, raw: Dict[str, Any]) -> Dict[str, Any]:
        prof = normalize_profile({**raw, "updatedAt": now_ms()})
        items = self.load_profiles()
        replaced = False
        for i, cur in enumerate(items):
            if cur["id"] == prof["id"] or cur["name"].lower() == prof["name"].lower():
                prof["id"] = cur["id"] if not raw.get("id") else prof["id"]
                items[i] = prof
                replaced = True
                break
        if not replaced:
            items.append(prof)
        items.sort(key=lambda p: p["name"].lower())
        self.save_profiles(items)
        return prof

    def delete_profile(self, identifier: str) -> bool:
        key = (identifier or "").strip().lower()
        items = self.load_profiles()
        kept = [p for p in items if p["id"].lower() != key and p["name"].lower() != key]
        if len(kept) == len(items):
            return False
        self.save_profiles(kept)
        return True

    def find_profile(self, identifier: str) -> Optional[Dict[str, Any]]:
        key = (identifier or "").strip().lower()
        for p in self.load_profiles():
            if p["id"].lower() == key or p["name"].lower() == key:
                return p
        return None

    # ---- notebook bindings ----
    def load_bindings(self) -> Dict[str, Dict[str, Any]]:
        raw = self._bindings.load()
        return raw if isinstance(raw, dict) else {}

    def save_bindings(self, bindings: Dict[str, Dict[str, Any]]) -> None:
        self._bindings.save(bindings)

    # ---- queues / jobs / keepalive ----
    def load_queues(self) -> List[Dict[str, Any]]:
        raw = self._queues.load()
        return raw if isinstance(raw, list) else []

    def save_queues(self, queues: List[Dict[str, Any]]) -> None:
        self._queues.save(queues[:30])

    def load_jobs(self) -> List[Dict[str, Any]]:
        raw = self._jobs.load()
        return raw if isinstance(raw, list) else []

    def save_jobs(self, jobs: List[Dict[str, Any]]) -> None:
        self._jobs.save(jobs[-100:])

    def load_keepalive(self) -> Dict[str, Dict[str, Any]]:
        raw = self._keepalive.load()
        return raw if isinstance(raw, dict) else {}

    def save_keepalive(self, data: Dict[str, Dict[str, Any]]) -> None:
        self._keepalive.save(data)

    # ---- CCU history JSONL ----
    def load_ccu_history(self) -> List[Dict[str, Any]]:
        with self._ccu_lock:
            if not os.path.isfile(self.ccu_history_path):
                return []
            cutoff = now_ms() - SEVEN_DAYS_MS
            pts: List[Dict[str, Any]] = []
            lines = 0
            try:
                with open(self.ccu_history_path, "r", encoding="utf-8") as f:
                    for raw_line in f:
                        line = raw_line.strip()
                        if not line:
                            continue
                        lines += 1
                        try:
                            item = json.loads(line)
                            if isinstance(item, dict) and isinstance(item.get("timestamp"), (int, float)):
                                if item["timestamp"] >= cutoff:
                                    pts.append(item)
                        except Exception:
                            continue
                retained = normalize_ccu_history(pts, MAX_CCU_SAMPLES)
                if lines > _COMPACT_LINES_THRESHOLD:
                    payload = "".join(json.dumps(s) + "\n" for s in retained)
                    atomic_write_text(self.ccu_history_path, payload, mode=0o600)
                return retained
            except Exception:
                return []

    def append_ccu_sample(self, sample: Dict[str, Any]) -> None:
        with self._ccu_lock:
            self.ensure_dirs()
            line = json.dumps(sample, separators=(",", ":")) + "\n"
            fd = os.open(self.ccu_history_path, os.O_WRONLY | os.O_CREAT | os.O_APPEND, 0o600)
            try:
                os.write(fd, line.encode("utf-8"))
            finally:
                os.close(fd)

    # ---- redacted rotating log ----
    def append_log(self, level: str, scope: str, message: str) -> None:
        with self._log_lock:
            try:
                self.ensure_dirs()
                if self._log_bytes is None:
                    self._log_bytes = os.path.getsize(self.log_path) if os.path.isfile(self.log_path) else 0
                ts = datetime.now(timezone.utc).isoformat(timespec="milliseconds").replace("+00:00", "Z")
                line = f"{ts} [{level.upper()}] [{scope}] {redact_secrets(message)}\n"
                encoded = line.encode("utf-8")
                if self._log_bytes + len(encoded) > _MAX_LOG_BYTES:
                    try:
                        os.replace(self.log_path, f"{self.log_path}.1")
                    except OSError:
                        pass
                    self._log_bytes = 0
                fd = os.open(self.log_path, os.O_WRONLY | os.O_CREAT | os.O_APPEND, 0o600)
                try:
                    os.write(fd, encoded)
                finally:
                    os.close(fd)
                self._log_bytes += len(encoded)
            except Exception:
                pass
