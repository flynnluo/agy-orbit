"""Runtime assignment, candidate resolution, and reconciliation helpers."""

from __future__ import annotations

import os
import threading
from typing import Any, Dict, List, Optional, Set, Tuple
import uuid

from colab_cli.client import (
    Accelerator,
    Client,
    ColabRequestError,
    HIGH_MEM_ONLY_ACCELERATORS,
    PostAssignmentResponse,
    Shape,
    TooManyAssignmentsError,
    Variant,
    resolve_assign_shape,
)
from colab_cli.state import SessionState
from colab_cli.utils import get_status_code


import requests
import adapter as adapter_mod


def resolve_candidate(
        *,
    gpu: Optional[str] = None,
    tpu: Optional[str] = None,
    high_mem: bool = False,
) -> Tuple[Variant, Accelerator, Shape, Optional[str]]:
    warning: Optional[str] = None
    if tpu:
        key = tpu.strip().lower()
        if key not in adapter_mod.TPU_MAP:
            raise ValueError(f"Unsupported TPU '{tpu}'. Supported: V5E1, V6E1.")
        variant, accelerator = Variant.TPU, adapter_mod.TPU_MAP[key]
    elif gpu:
        key = gpu.strip().lower()
        if key not in adapter_mod.GPU_MAP:
            raise ValueError(f"Unsupported GPU '{gpu}'. Supported: T4, L4, G4, H100, A100.")
        variant, accelerator = Variant.GPU, adapter_mod.GPU_MAP[key]
    else:
        variant, accelerator = Variant.DEFAULT, Accelerator.NONE

    shape = resolve_assign_shape(accelerator, high_mem=high_mem)
    if high_mem and accelerator in HIGH_MEM_ONLY_ACCELERATORS:
        warning = f"--high-mem ignored for {accelerator.value} (single shape only)."
    return variant, accelerator, shape, warning



def _cleanup_late_cancelled(adapter: Any, client: Client, endpoint: str, name: str) -> bool:
    """Unassign a runtime that finished allocating after the RPC was already cancelled."""
    stopped = False
    try:
        client.unassign(endpoint)
        stopped = True
    except ColabRequestError as exc:
        if get_status_code(exc) == 404:
            stopped = True
    except Exception:
        stopped = False
    try:
        adapter._history.log_event(
            name,
            "session_terminated",
            {"endpoint": endpoint, "reason": "assign_late_cancelled", "auto_stopped": stopped},
        )
    except Exception:
        pass
    return stopped


def try_reconcile_assignment(
    adapter: Any,
    client: Client,
    *,
    name: str,
    known_before: set[str],
    expected_accelerator: str,
    warning: Optional[str],
    reason: str,
    cancel_flag: Optional[threading.Event] = None,
) -> Optional[Dict[str, Any]]:
    try:
        after = client.list_assignments()
        matched: Optional[Tuple[SessionState, str, bool]] = None
        with adapter._lock:
            local_eps = {s.endpoint for s in adapter._store.list().values()}
            new_items = [
                a
                for a in after
                if a.endpoint not in known_before
                and a.endpoint not in local_eps
                and a.accelerator.value == expected_accelerator
            ]
            if len(new_items) == 1:
                a = new_items[0]
                s = SessionState(
                    name=name,
                    token=a.runtime_proxy_info.token,
                    url=a.runtime_proxy_info.url,
                    endpoint=a.endpoint,
                    token_expires_at=a.runtime_proxy_info.expires_at(),
                    variant=a.variant.name,
                    accelerator=a.accelerator.value,
                    machine_shape=a.machine_shape.name,
                )
                late_cancelled = bool(cancel_flag is not None and cancel_flag.is_set())
                if not late_cancelled:
                    adapter._store.add(s)
                adapter._history.log_event(
                    name,
                    "session_created",
                    {
                        "endpoint": a.endpoint,
                        "variant": s.variant,
                        "accelerator": s.accelerator,
                        "machine_shape": s.machine_shape,
                        "reconciled_after": reason,
                        **({"late_cancelled": True} if late_cancelled else {}),
                    },
                )
                matched = (s, a.endpoint, late_cancelled)
        if matched is not None:
            s, ep, late_cancelled = matched
            if late_cancelled:
                stopped = _cleanup_late_cancelled(adapter, client, ep, name)
                return {
                    "ok": False,
                    "errorKind": "cancelled",
                    "error": "Allocation cancelled in flight; late reconciled runtime auto-stopped."
                    if stopped
                    else "Allocation cancelled in flight; failed to auto-stop late reconciled runtime.",
                    "session": adapter._serialize_session(s),
                    "lateCancelled": True,
                    "autoStopped": stopped,
                }
            return {
                "ok": True,
                "session": adapter._serialize_session(s),
                "warning": warning or f"Reconciled assignment after {reason}.",
            }
    except Exception:
        pass
    return None



def assign_once(
    adapter: Any,
    *,
    name: str,
    gpu: Optional[str] = None,
    tpu: Optional[str] = None,
    high_mem: bool = False,
    before_endpoints: Optional[List[str]] = None,
    notebook_hash: Optional[str] = None,
    cancel_flag: Optional[threading.Event] = None,
) -> Dict[str, Any]:
    """Attempt one allocation without internal colab_cli retries."""
    try:
        variant, accelerator, shape, warning = resolve_candidate(gpu=gpu, tpu=tpu, high_mem=high_mem)
    except ValueError as exc:
        return {"ok": False, "errorKind": "invalid", "error": str(exc)}

    prev_retries = os.environ.get("COLAB_CLI_ASSIGN_RETRIES")
    os.environ["COLAB_CLI_ASSIGN_RETRIES"] = "0"
    os.environ.setdefault("COLAB_CLI_REQUEST_TIMEOUT", "60")
    try:
        client = adapter._get_client()
    finally:
        if prev_retries is None:
            os.environ.pop("COLAB_CLI_ASSIGN_RETRIES", None)
        else:
            os.environ["COLAB_CLI_ASSIGN_RETRIES"] = prev_retries

    if notebook_hash:
        try:
            nbh = uuid.UUID(str(notebook_hash))
        except ValueError:
            nbh = uuid.uuid5(uuid.NAMESPACE_URL, f"colab-slide:{notebook_hash}")
    else:
        nbh = uuid.uuid4()

    if before_endpoints is not None:
        known_before = set(before_endpoints)
    else:
        try:
            known_before = {a.endpoint for a in client.list_assignments()}
        except Exception:
            known_before = set()

    def _reconcile(reason: str) -> Optional[Dict[str, Any]]:
        return try_reconcile_assignment(adapter, 
            client,
            name=name,
            known_before=known_before,
            expected_accelerator=accelerator.value,
            warning=warning,
            reason=reason,
            cancel_flag=cancel_flag,
        )

    if cancel_flag is not None and cancel_flag.is_set():
        return {"ok": False, "errorKind": "cancelled", "error": "Allocation cancelled before start."}

    try:
        res = client.assign(nbh, variant=variant, accelerator=accelerator, shape=shape)
    except TooManyAssignmentsError as exc:
        return {
            "ok": False,
            "errorKind": "limit_412",
            "status": 412,
            "error": adapter_mod.redact_secrets(str(exc)) or "Allocation refused (HTTP 412): too many active sessions.",
        }
    except (requests.exceptions.ReadTimeout, requests.exceptions.Timeout):
        if rec := _reconcile("timeout"):
            return rec
        timeout_s = os.environ.get("COLAB_CLI_REQUEST_TIMEOUT", "60")
        return {
            "ok": False,
            "errorKind": "timeout",
            "error": f"{adapter_mod._hw_label(accelerator.value)} allocation timed out ({timeout_s}s).",
        }
    except requests.exceptions.ConnectionError:
        if rec := _reconcile("connection_error"):
            return rec
        return {
            "ok": False,
            "errorKind": "transient",
            "error": f"{adapter_mod._hw_label(accelerator.value)} allocation connection dropped.",
        }
    except ColabRequestError as exc:
        status = get_status_code(exc)
        msg = adapter_mod.redact_secrets(str(exc))
        if status == 400 and accelerator != Accelerator.NONE:
            return {
                "ok": False,
                "errorKind": "ineligible_400",
                "status": 400,
                "error": f"Account has no quota or entitlement for {accelerator.value} (HTTP 400).",
            }
        if status == 412:
            return {"ok": False, "errorKind": "limit_412", "status": 412, "error": msg}
        if status in (401, 403):
            adapter._last_auth_error = msg
            return {"ok": False, "errorKind": "auth", "status": status, "error": msg}
        if status == 429:
            return {
                "ok": False,
                "errorKind": "rate_limit_429",
                "status": 429,
                "error": f"Rate limited while requesting {adapter_mod._hw_label(accelerator.value)} (HTTP 429).",
            }
        if status in (500, 502, 504):
            if rec := _reconcile(f"http_{status}"):
                return rec
            return {
                "ok": False,
                "errorKind": "transient",
                "status": status,
                "error": f"{adapter_mod._hw_label(accelerator.value)} temporarily unavailable (HTTP {status}).",
            }
        if status == 503:
            return {
                "ok": False,
                "errorKind": "transient",
                "status": 503,
                "error": f"{adapter_mod._hw_label(accelerator.value)} temporarily unavailable (HTTP 503).",
            }
        if isinstance(status, int) and 400 <= status < 500:
            return {"ok": False, "errorKind": "invalid", "status": status, "error": msg}
        return {"ok": False, "errorKind": "other", "status": status, "error": msg}
    except BaseException as exc:
        return {"ok": False, "errorKind": "other", "error": adapter_mod.redact_secrets(str(exc))}

    if isinstance(res, PostAssignmentResponse):
        token, url, endpoint = res.runtime_proxy_info.token, res.runtime_proxy_info.url, res.endpoint
        expires_at = res.runtime_proxy_info.expires_at()
        actual_accel, actual_variant = res.accelerator.value, res.variant.name
    else:
        token = res.runtime_proxy_info.token if hasattr(res, "runtime_proxy_info") else getattr(res, "runtime_proxy_token", "")
        url = res.runtime_proxy_info.url if hasattr(res, "runtime_proxy_info") else ""
        endpoint = res.endpoint
        expires_at = res.runtime_proxy_info.expires_at() if hasattr(res, "runtime_proxy_info") else None
        actual_accel, actual_variant = accelerator.value, variant.name

    s = SessionState(
        name=name,
        token=token,
        url=url,
        endpoint=endpoint,
        token_expires_at=expires_at,
        variant=actual_variant,
        accelerator=actual_accel,
        machine_shape=shape.name,
    )
    late_cancelled = bool(cancel_flag is not None and cancel_flag.is_set())
    if not late_cancelled:
        adapter.save_session(s)
    adapter._history.log_event(
        name,
        "session_created",
        {
            "endpoint": endpoint,
            "variant": s.variant,
            "accelerator": s.accelerator,
            "machine_shape": s.machine_shape,
            **({"late_cancelled": True} if late_cancelled else {}),
        },
    )
    if late_cancelled:
        stopped = _cleanup_late_cancelled(adapter, client, endpoint, name)
        return {
            "ok": False,
            "errorKind": "cancelled",
            "error": "Allocation cancelled in flight; late runtime auto-stopped."
            if stopped
            else "Allocation cancelled in flight; failed to auto-stop late runtime.",
            "session": adapter._serialize_session(s),
            "lateCancelled": True,
            "autoStopped": stopped,
        }
    return {"ok": True, "session": adapter._serialize_session(s), "warning": warning}

