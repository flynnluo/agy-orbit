"""Async VM telemetry probe (SSH-first so BUSY sessions stay observable, Kernel fallback)."""

from __future__ import annotations

import base64
import json
from typing import Any, Dict, Optional

from adapter import ColabAdapter
from protocol import now_ms
from session_actor import SessionActor
from ssh_runner import detect_ssh_env, run_ssh_command

_PROBE_PY = (
    "import json,os,shutil,subprocess,sys\n"
    "d={'gpu':None,'ram':None,'disk':None,'loadAvg':None,'uptimeSec':None,"
    "'driveMounted':os.path.isdir('/content/drive/MyDrive'),'pythonVersion':sys.version.split()[0]}\n"
    "try:\n"
    " r=subprocess.run(['nvidia-smi','--query-gpu=name,memory.used,memory.total,utilization.gpu,temperature.gpu',"
    "'--format=csv,noheader,nounits'],capture_output=True,text=True,timeout=5)\n"
    " if r.returncode==0 and r.stdout.strip():\n"
    "  p=[x.strip() for x in r.stdout.strip().splitlines()[0].split(',')]\n"
    "  if len(p)>=5:\n"
    "   d['gpu']={'name':p[0],'vramUsedMb':float(p[1]),'vramTotalMb':float(p[2]),'utilPct':float(p[3]),'tempC':float(p[4])}\n"
    "except Exception: pass\n"
    "try:\n"
    " m={}\n"
    " for line in open('/proc/meminfo'):\n"
    "  k,v=line.split(':',1); m[k]=int(v.strip().split()[0])\n"
    " tot=m['MemTotal']/1024.0; avail=m.get('MemAvailable',m.get('MemFree',0))/1024.0\n"
    " d['ram']={'usedMb':round(tot-avail,1),'totalMb':round(tot,1)}\n"
    "except Exception: pass\n"
    "try:\n"
    " u=shutil.disk_usage('/content')\n"
    " d['disk']={'path':'/content','usedGb':round(u.used/1e9,2),'totalGb':round(u.total/1e9,2),'freeGb':round(u.free/1e9,2)}\n"
    "except Exception: pass\n"
    "try:\n"
    " d['loadAvg']=[round(x,2) for x in os.getloadavg()]\n"
    "except Exception: pass\n"
    "try:\n"
    " d['uptimeSec']=round(float(open('/proc/uptime').read().split()[0]),1)\n"
    "except Exception: pass\n"
    "print('__CS_PROBE__' + json.dumps(d))\n"
)

_PROBE_B64 = base64.b64encode(_PROBE_PY.encode("utf-8")).decode("ascii")
_SSH_CMD = f"python3 -c \"import base64;exec(base64.b64decode('{_PROBE_B64}').decode())\""


def _parse_probe_json(text: str) -> Optional[Dict[str, Any]]:
    marker = "__CS_PROBE__"
    idx = text.rfind(marker)
    if idx < 0:
        return None
    line = text[idx + len(marker) :].splitlines()[0].strip()
    try:
        return json.loads(line)
    except Exception:
        return None


async def run_probe(
    adapter: ColabAdapter,
    actor: SessionActor,
    session_name: str,
    *,
    prefer_ssh: bool = True,
) -> Dict[str, Any]:
    """Collect GPU/VRAM/RAM/disk/uptime metrics via async SSH (preferred) or idle Kernel."""
    cfg = adapter.get_config()
    ssh_warning: Optional[str] = None
    ssh_error_kind: Optional[str] = None

    if prefer_ssh:
        env = detect_ssh_env()
        if env["usable"]:
            res = await run_ssh_command(
                session_name,
                _SSH_CMD,
                auth_provider=cfg["authProvider"],
                config_path=adapter.config_path,
                public_api=cfg["publicApiOverride"],
                colab_bin=cfg["colabBin"],
                timeout_sec=18.0,
            )
            if res["ok"]:
                parsed = _parse_probe_json(res.get("stdout", ""))
                if parsed is not None:
                    return {
                        "ok": True,
                        "sessionName": session_name,
                        "source": "ssh",
                        "metrics": parsed,
                        "sampledAt": now_ms(),
                    }
                ssh_warning = "SSH probe returned unparseable output; fell back to Kernel probe."
            else:
                ssh_error_kind = res.get("errorKind")
                ssh_warning = "SSH busy (429)" if ssh_error_kind == "ssh_limit_429" else res.get("error")
        else:
            ssh_error_kind = "rsa_unsupported" if env["rsaOnly"] else "missing_key"
            ssh_warning = env["warning"]

    kres = await actor.run_silent(_PROBE_PY, origin="probe", timeout_sec=15.0)
    if kres.get("skipped"):
        return {
            "ok": False,
            "skipped": True,
            "reason": "busy",
            "sessionName": session_name,
            "source": "kernel",
            "sshWarning": ssh_warning,
            "sshErrorKind": ssh_error_kind,
            "sampledAt": now_ms(),
        }
    if not kres.get("ok"):
        return {
            "ok": False,
            "sessionName": session_name,
            "source": "kernel",
            "errorKind": kres.get("errorKind", "error"),
            "error": kres.get("error") or "; ".join(kres.get("errors", [])) or "Kernel probe failed.",
            "sshWarning": ssh_warning,
            "sshErrorKind": ssh_error_kind,
            "sampledAt": now_ms(),
        }
    parsed = _parse_probe_json(kres.get("stdout", ""))
    if parsed is None:
        return {
            "ok": False,
            "sessionName": session_name,
            "source": "kernel",
            "error": "Kernel probe returned unparseable output.",
            "sshWarning": ssh_warning,
            "sshErrorKind": ssh_error_kind,
            "sampledAt": now_ms(),
        }
    return {
        "ok": True,
        "sessionName": session_name,
        "source": "kernel",
        "metrics": parsed,
        "sshWarning": ssh_warning,
        "sshErrorKind": ssh_error_kind,
        "sampledAt": now_ms(),
    }
