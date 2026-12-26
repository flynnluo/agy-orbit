//! VM telemetry probe (SSH-first so busy kernels stay observable, kernel `run_silent` fallback).

use crate::ssh::{detect_ssh_env, run_ssh_command, SshCmdOpts};
use crate::types::now_ms;
use serde_json::{json, Value};

pub const PROBE_PY: &str = concat!(
    "import glob,json,os,shutil,subprocess,sys\n",
    "d={'gpu':None,'tpu':None,'cpu':{'cores':os.cpu_count()},'ram':None,'disk':None,'loadAvg':None,'uptimeSec':None,",
    "'driveMounted':os.path.isdir('/content/drive/MyDrive'),'pythonVersion':sys.version.split()[0]}\n",
    "try:\n",
    " r=subprocess.run(['nvidia-smi','--query-gpu=name,memory.used,memory.total,utilization.gpu,temperature.gpu',",
    "'--format=csv,noheader,nounits'],capture_output=True,text=True,timeout=5)\n",
    " if r.returncode==0 and r.stdout.strip():\n",
    "  p=[x.strip() for x in r.stdout.strip().splitlines()[0].split(',')]\n",
    "  if len(p)>=5:\n",
    "   d['gpu']={'name':p[0],'vramUsedMb':float(p[1]),'vramTotalMb':float(p[2]),'utilPct':float(p[3]),'tempC':float(p[4])}\n",
    "except Exception: pass\n",
    "try:\n",
    " tn=os.environ.get('TPU_NAME') or os.environ.get('COLAB_TPU_ADDR') or ''\n",
    " devs=glob.glob('/dev/accel*')\n",
    " if tn or devs:\n",
    "  d['tpu']={'name':tn or 'TPU','devices':len(devs) or 1}\n",
    "except Exception: pass\n",
    "try:\n",
    " m={}\n",
    " for line in open('/proc/meminfo'):\n",
    "  k,v=line.split(':',1); m[k]=int(v.strip().split()[0])\n",
    " tot=m['MemTotal']/1024.0; avail=m.get('MemAvailable',m.get('MemFree',0))/1024.0\n",
    " d['ram']={'usedMb':round(tot-avail,1),'totalMb':round(tot,1)}\n",
    "except Exception: pass\n",
    "try:\n",
    " u=shutil.disk_usage('/content')\n",
    " d['disk']={'path':'/content','usedGb':round(u.used/1e9,2),'totalGb':round(u.total/1e9,2),'freeGb':round(u.free/1e9,2)}\n",
    "except Exception: pass\n",
    "try:\n",
    " d['loadAvg']=[round(x,2) for x in os.getloadavg()]\n",
    "except Exception: pass\n",
    "try:\n",
    " d['uptimeSec']=round(float(open('/proc/uptime').read().split()[0]),1)\n",
    "except Exception: pass\n",
    "print('__CS_PROBE__' + json.dumps(d))\n",
);

fn b64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((input.len() + 2) / 3 * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        out.push(if chunk.len() > 1 { TABLE[((n >> 6) & 0x3f) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[(n & 0x3f) as usize] as char } else { '=' });
    }
    out
}

pub fn probe_ssh_cmd() -> String {
    let b64 = b64_encode(PROBE_PY.as_bytes());
    format!("python3 -c \"import base64;exec(base64.b64decode('{b64}').decode())\"")
}

pub fn parse_probe_json(text: &str) -> Option<Value> {
    let marker = "__CS_PROBE__";
    let idx = text.rfind(marker)?;
    let line = text[idx + marker.len()..].lines().next()?.trim();
    serde_json::from_str(line).ok()
}

pub struct ProbeConfig<'a> {
    pub auth_provider: &'a str,
    pub config_path: Option<&'a str>,
    pub public_api: Option<bool>,
    pub colab_bin: Option<&'a str>,
    pub python_bin: Option<&'a str>,
}

pub fn run_probe<F: FnOnce(&str) -> Value>(
    session_name: &str,
    prefer_ssh: bool,
    cfg: ProbeConfig<'_>,
    kernel_run_silent: F,
) -> Value {
    let mut ssh_warning: Option<String> = None;
    let mut ssh_error_kind: Option<String> = None;

    if prefer_ssh {
        let env = detect_ssh_env(false);
        if env.get("usable").and_then(Value::as_bool) == Some(true) {
            let cmd = probe_ssh_cmd();
            let res = run_ssh_command(SshCmdOpts {
                session_name,
                remote_cmd: &cmd,
                auth_provider: cfg.auth_provider,
                config_path: cfg.config_path,
                public_api: cfg.public_api,
                colab_bin: cfg.colab_bin,
                python_bin: cfg.python_bin,
                timeout_ms: 18_000,
            });
            if res.get("ok").and_then(Value::as_bool) == Some(true) {
                if let Some(parsed) = parse_probe_json(res.get("stdout").and_then(Value::as_str).unwrap_or("")) {
                    return json!({
                        "ok": true,
                        "sessionName": session_name,
                        "source": "ssh",
                        "metrics": parsed,
                        "sampledAt": now_ms(),
                    });
                }
                ssh_warning = Some("SSH probe returned unparseable output; fell back to Kernel probe.".to_owned());
            } else {
                let kind = res.get("errorKind").and_then(Value::as_str).unwrap_or("error");
                ssh_error_kind = Some(kind.to_owned());
                ssh_warning = Some(if kind == "ssh_limit_429" {
                    "SSH busy (429)".to_owned()
                } else {
                    res.get("error").and_then(Value::as_str).unwrap_or("SSH probe failed").to_owned()
                });
            }
        } else {
            let rsa = env.get("rsaOnly").and_then(Value::as_bool) == Some(true);
            ssh_error_kind = Some(if rsa { "rsa_unsupported" } else { "missing_key" }.to_owned());
            ssh_warning = env.get("warning").and_then(Value::as_str).map(str::to_owned);
        }
    }

    let kres = kernel_run_silent(PROBE_PY);
    if kres.get("skipped").and_then(Value::as_bool) == Some(true) {
        return json!({
            "ok": false,
            "skipped": true,
            "reason": "busy",
            "sessionName": session_name,
            "source": "kernel",
            "sshWarning": ssh_warning,
            "sshErrorKind": ssh_error_kind,
            "sampledAt": now_ms(),
        });
    }
    if kres.get("ok").and_then(Value::as_bool) != Some(true) {
        let errs = kres
            .get("errors")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("; "))
            .unwrap_or_default();
        let err = kres
            .get("error")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .or_else(|| (!errs.is_empty()).then_some(errs))
            .unwrap_or_else(|| "Kernel probe failed.".to_owned());
        return json!({
            "ok": false,
            "sessionName": session_name,
            "source": "kernel",
            "errorKind": kres.get("errorKind").and_then(Value::as_str).unwrap_or("error"),
            "error": err,
            "sshWarning": ssh_warning,
            "sshErrorKind": ssh_error_kind,
            "sampledAt": now_ms(),
        });
    }
    match parse_probe_json(kres.get("stdout").and_then(Value::as_str).unwrap_or("")) {
        Some(parsed) => json!({
            "ok": true,
            "sessionName": session_name,
            "source": "kernel",
            "metrics": parsed,
            "sshWarning": ssh_warning,
            "sshErrorKind": ssh_error_kind,
            "sampledAt": now_ms(),
        }),
        None => json!({
            "ok": false,
            "sessionName": session_name,
            "source": "kernel",
            "error": "Kernel probe returned unparseable output.",
            "sshWarning": ssh_warning,
            "sshErrorKind": ssh_error_kind,
            "sampledAt": now_ms(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_base64_and_parses_probe_marker() {
        assert_eq!(b64_encode(b"foobar"), "Zm9vYmFy");
        assert_eq!(b64_encode(b"f"), "Zg==");
        assert!(probe_ssh_cmd().contains("base64.b64decode("));
        let parsed = parse_probe_json("noise\n__CS_PROBE__{\"uptimeSec\":12.5,\"cpu\":{\"cores\":8},\"tpu\":{\"name\":\"v5e1\",\"devices\":1}}\n").unwrap();
        assert_eq!(parsed["uptimeSec"], 12.5);
        assert_eq!(parsed["cpu"]["cores"], 8);
        assert_eq!(parsed["tpu"]["devices"], 1);
        assert!(parse_probe_json("no marker").is_none());
    }
}
