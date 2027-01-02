"""Runtime environment, auth tokeninfo, and SSH diagnostics helper."""

from __future__ import annotations

import json
import sys
from typing import Any, Dict, Optional
import urllib.error
import urllib.parse
import urllib.request

from colab_cli.auth import AuthProvider, get_credentials
import adapter as adapter_mod


def run_diagnostics(adapter: Any, check_tokeninfo: bool = True) -> Dict[str, Any]:
    cfg = adapter.get_config()
    auth_info: Dict[str, Any] = {
        "provider": adapter.auth_provider.value,
        "ok": False,
        "email": None,
        "audience": None,
        "expiresInMin": None,
        "scopes": [],
        "error": None,
        "lastAuthError": adapter._last_auth_error,
        "fixHint": (
            "gcloud auth application-default login "
            "--scopes=openid,https://www.googleapis.com/auth/cloud-platform,"
            "https://www.googleapis.com/auth/userinfo.email,"
            "https://www.googleapis.com/auth/colaboratory"
            if adapter.auth_provider == AuthProvider.ADC
            else f"{adapter.colab_bin or 'colab'} sessions"
        ),
    }
    try:
        with adapter._lock:
            sess = adapter._creds
            auth_provider = adapter.auth_provider
            oauth_cfg = adapter.client_oauth_config
        if sess is None:
            sess = get_credentials(oauth_cfg, provider=auth_provider)
            with adapter._lock:
                adapter._creds = sess
        creds = getattr(sess, "credentials", sess)
        token = getattr(creds, "token", None)
        if not token and hasattr(creds, "refresh"):
            from google.auth.transport.requests import Request

            creds.refresh(Request())
            token = getattr(creds, "token", None)

        if check_tokeninfo and token:
            # POST form body so access_token is never leaked in URL query params.
            data = urllib.parse.urlencode({"access_token": token}).encode("utf-8")
            req = urllib.request.Request(
                "https://oauth2.googleapis.com/tokeninfo",
                data=data,
                headers={"Content-Type": "application/x-www-form-urlencoded"},
                method="POST",
            )
            with urllib.request.urlopen(req, timeout=10) as resp:
                info = json.loads(resp.read().decode("utf-8"))
            try:
                expires_min: Optional[int] = int(info.get("expires_in")) // 60
            except (TypeError, ValueError):
                expires_min = None
            auth_info.update(
                {
                    "ok": True,
                    "email": info.get("email") or "<missing userinfo.email scope>",
                    "audience": info.get("audience") or info.get("aud"),
                    "expiresInMin": expires_min,
                    "scopes": sorted((info.get("scope") or "").split()),
                }
            )
        elif token:
            auth_info["ok"] = True
        else:
            auth_info["error"] = "No access token obtained from auth provider."
    except urllib.error.HTTPError as exc:
        body = exc.read().decode("utf-8", errors="replace")[:240]
        auth_info["error"] = f"tokeninfo HTTP {exc.code}: {adapter_mod.redact_secrets(body or str(exc.reason))}"
    except BaseException as exc:
        auth_info["error"] = adapter_mod.redact_secrets(str(exc))

    return {
        "ok": True,
        "pythonVersion": sys.version.split()[0],
        "colabCliVersion": adapter_mod._pkg_version("google-colab-cli"),
        "jkcVersion": adapter_mod._pkg_version("jupyter-kernel-client"),
        "config": cfg,
        "auth": auth_info,
    }
