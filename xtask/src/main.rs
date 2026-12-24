//! Unified workspace CLI for agy-orbit: list | build | install | bump | test | check | bench.

mod registry;

use registry::{
    find_plugin, installed_dir_for, read_cargo_version, read_json_version, rewrite_cargo_version,
    rewrite_json_version, workspace_root, PluginSpec, PLUGINS,
};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, ExitCode, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

const SKIP_FILES: &[&str] = &[".DS_Store"];
const ROOT_COPY_FILES: &[&str] = &["plugin.json", "hooks.json", "mcp_config.json"];
const ROOT_COPY_DIRS: &[&str] = &["assets", "rules", "skills"];

fn is_valid_semver(raw: &str) -> bool {
    let parts: Vec<&str> = raw.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

fn resolve_targets(target: Option<&str>) -> Result<Vec<&'static PluginSpec>, String> {
    match target {
        None | Some("all") => Ok(PLUGINS.iter().collect()),
        Some(name) => find_plugin(name)
            .map(|p| vec![p])
            .ok_or_else(|| format!("unknown plugin: {name} (known: {})", PLUGINS.iter().map(|p| p.id).collect::<Vec<_>>().join(", "))),
    }
}

fn should_skip(path: &Path) -> bool {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    SKIP_FILES.contains(&name)
        || name == "__pycache__"
        || name.starts_with("._")
        || name.ends_with(".pyc")
        || name.ends_with(".pyo")
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), String> {
    fs::create_dir_all(dst).map_err(|e| format!("mkdir {}: {e}", dst.display()))?;
    let entries = fs::read_dir(src).map_err(|e| format!("read_dir {}: {e}", src.display()))?;
    for ent in entries {
        let ent = ent.map_err(|e| format!("dir entry {}: {e}", src.display()))?;
        let sp = ent.path();
        if should_skip(&sp) {
            continue;
        }
        let dp = dst.join(ent.file_name());
        if sp.is_dir() {
            copy_dir_recursive(&sp, &dp)?;
        } else if sp.is_file() {
            fs::copy(&sp, &dp).map_err(|e| format!("copy {} -> {}: {e}", sp.display(), dp.display()))?;
        }
    }
    Ok(())
}

fn ensure_real_install_dir(dest: &Path) -> Result<(), String> {
    if let Ok(meta) = fs::symlink_metadata(dest) {
        if meta.file_type().is_symlink() {
            fs::remove_file(dest)
                .map_err(|e| format!("remove symlink {}: {e}", dest.display()))?;
            println!("replaced symlink {} with real directory", dest.display());
        }
    }
    fs::create_dir_all(dest).map_err(|e| format!("mkdir {}: {e}", dest.display()))
}

fn atomic_install_binary(src: &Path, dst: &Path) -> Result<u64, String> {
    let parent = dst
        .parent()
        .ok_or_else(|| format!("invalid binary destination {}", dst.display()))?;
    fs::create_dir_all(parent).map_err(|e| format!("mkdir {}: {e}", parent.display()))?;
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp = parent.join(format!(
        ".{}.{}.{}.tmp",
        dst.file_name().and_then(|n| n.to_str()).unwrap_or("bin"),
        std::process::id(),
        nanos
    ));
    fs::copy(src, &tmp).map_err(|e| format!("copy {} -> {}: {e}", src.display(), tmp.display()))?;
    #[cfg(unix)]
    {
        if let Err(e) = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o755)) {
            let _ = fs::remove_file(&tmp);
            return Err(format!("chmod {}: {e}", tmp.display()));
        }
    }
    if let Err(e) = fs::rename(&tmp, dst) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("rename {} -> {}: {e}", tmp.display(), dst.display()));
    }
    let bytes = fs::metadata(dst).map(|m| m.len()).unwrap_or(0);
    Ok(bytes)
}

fn run_status(cmd: &mut Command, label: &str) -> Result<(), String> {
    let status = cmd.status().map_err(|e| format!("failed to execute {label}: {e}"))?;
    if !status.success() {
        return Err(format!("{label} exited with status {status}"));
    }
    Ok(())
}

fn cmd_list() -> Result<(), String> {
    let root = workspace_root();
    println!(
        "{:<14} {:<8} {:<10} {:<10} {:<6} {}",
        "ID", "KIND", "CARGO", "MANIFEST", "SYNC", "INSTALL_DIR"
    );
    for spec in PLUGINS {
        let pdir = root.join(spec.rel_dir);
        let cargo_ver = read_cargo_version(&pdir.join("Cargo.toml"))?;
        let manifest_ver = read_json_version(&pdir.join("plugin/plugin.json"))?;
        let sync = if cargo_ver == manifest_ver { "ok" } else { "DRIFT" };
        let dest = installed_dir_for(spec, false);
        println!(
            "{:<14} {:<8} {:<10} {:<10} {:<6} {}",
            spec.id,
            spec.kind.as_str(),
            cargo_ver,
            manifest_ver,
            sync,
            dest.display()
        );
    }
    Ok(())
}

fn build_one(root: &Path, spec: &PluginSpec, release: bool, skip_ui: bool) -> Result<(), String> {
    if spec.has_ui && !skip_ui {
        let ui_dir = root.join(spec.rel_dir).join("ui");
        if ui_dir.join("package.json").is_file() {
            let mut npm = Command::new("npm");
            npm.current_dir(&ui_dir).arg("run").arg("build");
            run_status(&mut npm, &format!("npm run build ({})", spec.id))?;
        }
    }
    let mut cargo = Command::new("cargo");
    cargo
        .current_dir(root)
        .args(["build", "-p", spec.pkg_name, "--offline"]);
    if release {
        cargo.arg("--release");
    }
    run_status(&mut cargo, &format!("cargo build -p {}", spec.pkg_name))
}

fn should_skip_ui(args: &[String]) -> bool {
    args.iter().any(|a| a == "--skip-ui")
        || std::env::var("ORBIT_SKIP_UI").is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
}

fn cmd_build(args: &[String]) -> Result<(), String> {
    let root = workspace_root();
    let release = args.iter().any(|a| a == "--release");
    let skip_ui = should_skip_ui(args);
    let target = args.iter().find(|a| !a.starts_with('-')).map(String::as_str);
    let specs = resolve_targets(target)?;
    for spec in specs {
        build_one(&root, spec, release, skip_ui)?;
    }
    Ok(())
}

fn cmd_install(args: &[String]) -> Result<(), String> {
    let root = workspace_root();
    let force = args.iter().any(|a| a == "--force");
    let skip_ui = should_skip_ui(args);
    let target = args.iter().find(|a| !a.starts_with('-')).map(String::as_str);
    let single = target.is_some() && target != Some("all");
    let specs = resolve_targets(target)?;

    for spec in specs {
        let pdir = root.join(spec.rel_dir);
        let cargo_ver = read_cargo_version(&pdir.join("Cargo.toml"))?;
        let manifest_ver = read_json_version(&pdir.join("plugin/plugin.json"))?;
        if cargo_ver != manifest_ver {
            return Err(format!(
                "version mismatch for {}: Cargo.toml ({cargo_ver}) != plugin/plugin.json ({manifest_ver})",
                spec.id
            ));
        }

        build_one(&root, spec, true, skip_ui)?;

        let src_plugin = pdir.join("plugin");
        let dest = installed_dir_for(spec, single);
        ensure_real_install_dir(&dest)?;

        for file in ROOT_COPY_FILES {
            let sp = src_plugin.join(file);
            if sp.is_file() {
                let dp = dest.join(file);
                fs::copy(&sp, &dp)
                    .map_err(|e| format!("copy {} -> {}: {e}", sp.display(), dp.display()))?;
            }
        }
        for file in spec.preserve_files {
            let sp = src_plugin.join(file);
            let dp = dest.join(file);
            if sp.is_file() && (force || !dp.exists()) {
                fs::copy(&sp, &dp)
                    .map_err(|e| format!("copy {} -> {}: {e}", sp.display(), dp.display()))?;
            } else if dp.exists() {
                println!("preserved existing {}", dp.display());
            }
        }
        for dir in ROOT_COPY_DIRS {
            let sd = src_plugin.join(dir);
            if sd.is_dir() {
                copy_dir_recursive(&sd, &dest.join(dir))?;
            }
        }
        for dir in spec.extra_copy_dirs {
            let sd = pdir.join(dir);
            if sd.is_dir() {
                let dd = dest.join(dir);
                if dd.exists() {
                    let _ = fs::remove_dir_all(&dd);
                }
                copy_dir_recursive(&sd, &dd)?;
            }
        }

        let bin_src = root.join("target/release").join(spec.pkg_name);
        let bin_dst = dest.join("bin").join(spec.pkg_name);
        let size_bytes = atomic_install_binary(&bin_src, &bin_dst)?;
        println!(
            "installed {} v{cargo_ver} -> {} ({:.1} KiB)",
            spec.id,
            dest.display(),
            size_bytes as f64 / 1024.0
        );
    }
    Ok(())
}

fn cmd_bump(args: &[String]) -> Result<(), String> {
    if args.len() != 2 {
        return Err("usage: cargo xtask bump <plugin> <X.Y.Z>".to_owned());
    }
    let name = &args[0];
    let version = &args[1];
    if !is_valid_semver(version) {
        return Err(format!("invalid semver version: {version} (expected X.Y.Z)"));
    }
    let spec = find_plugin(name).ok_or_else(|| format!("unknown plugin: {name}"))?;
    let pdir = workspace_root().join(spec.rel_dir);

    let cargo_path = pdir.join("Cargo.toml");
    let cargo_raw = fs::read_to_string(&cargo_path)
        .map_err(|e| format!("read {}: {e}", cargo_path.display()))?;
    let cargo_new = rewrite_cargo_version(&cargo_raw, version)?;
    fs::write(&cargo_path, cargo_new)
        .map_err(|e| format!("write {}: {e}", cargo_path.display()))?;

    let manifest_path = pdir.join("plugin/plugin.json");
    let manifest_raw = fs::read_to_string(&manifest_path)
        .map_err(|e| format!("read {}: {e}", manifest_path.display()))?;
    let manifest_new = rewrite_json_version(&manifest_raw, version)?;
    fs::write(&manifest_path, manifest_new)
        .map_err(|e| format!("write {}: {e}", manifest_path.display()))?;

    let ui_pkg = pdir.join("ui/package.json");
    if ui_pkg.is_file() {
        let raw = fs::read_to_string(&ui_pkg)
            .map_err(|e| format!("read {}: {e}", ui_pkg.display()))?;
        let updated = rewrite_json_version(&raw, version)?;
        fs::write(&ui_pkg, updated).map_err(|e| format!("write {}: {e}", ui_pkg.display()))?;
    }

    println!("bumped {} -> v{version}", spec.id);
    println!("next: git tag {}@v{version}", spec.id);
    Ok(())
}

fn cmd_test(args: &[String]) -> Result<(), String> {
    let root = workspace_root();
    let target = args.iter().find(|a| !a.starts_with('-')).map(String::as_str);
    let mut cargo = Command::new("cargo");
    cargo.current_dir(&root).arg("test").arg("--offline");
    match target {
        None | Some("all") => {
            cargo.arg("--workspace");
        }
        Some(name) => {
            let spec = find_plugin(name).ok_or_else(|| format!("unknown plugin: {name}"))?;
            cargo.args(["-p", "orbit-agy", "-p", "orbit-mcp", "-p", spec.pkg_name]);
        }
    }
    run_status(&mut cargo, "cargo test")
}

fn cmd_check(args: &[String]) -> Result<(), String> {
    let root = workspace_root();
    let skip_ui = should_skip_ui(args);

    println!("=== 1. VERSION SYNC ===");
    let mut drifts = Vec::new();
    for spec in PLUGINS {
        let pdir = root.join(spec.rel_dir);
        let cargo_ver = read_cargo_version(&pdir.join("Cargo.toml"))?;
        let manifest_ver = read_json_version(&pdir.join("plugin/plugin.json"))?;
        if cargo_ver != manifest_ver {
            drifts.push(format!("{}: Cargo.toml ({cargo_ver}) != plugin.json ({manifest_ver})", spec.id));
        }
        let ui_pkg = pdir.join("ui/package.json");
        if ui_pkg.is_file() {
            let ui_ver = read_json_version(&ui_pkg)?;
            if cargo_ver != ui_ver {
                drifts.push(format!("{}: Cargo.toml ({cargo_ver}) != ui/package.json ({ui_ver})", spec.id));
            }
        }
    }
    if !drifts.is_empty() {
        return Err(format!("version drift detected:\n  {}", drifts.join("\n  ")));
    }
    println!("all {} plugin versions synced", PLUGINS.len());

    println!("\n=== 2. RUST WORKSPACE TESTS ===");
    let mut cargo = Command::new("cargo");
    cargo.current_dir(&root).args(["test", "--workspace", "--offline"]);
    run_status(&mut cargo, "cargo test --workspace --offline")?;

    println!("\n=== 3. COLAB-SLIDE PYTHON SHIM TESTS ===");
    let mut py = Command::new("python3");
    py.current_dir(&root)
        .args(["-m", "unittest", "discover", "-s", "plugins/colab-slide/tests/python", "-v"]);
    run_status(&mut py, "python3 unittest (colab-slide)")?;

    if !skip_ui {
        println!("\n=== 4. UI TYPECHECK & BUILD ===");
        let mut tc = Command::new("npm");
        tc.current_dir(&root).args(["run", "typecheck"]);
        run_status(&mut tc, "npm run typecheck")?;

        let mut bui = Command::new("npm");
        bui.current_dir(&root).args(["run", "build:ui"]);
        run_status(&mut bui, "npm run build:ui")?;
    } else {
        println!("\n=== 4. UI TYPECHECK & BUILD (skipped) ===");
    }

    println!("\ncheck passed");
    Ok(())
}

fn percentile_sorted(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((sorted.len() - 1) as f64 * p).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

fn print_usage() {
    println!("usage: cargo xtask <command>");
    println!("  list");
    println!("  build [name|all] [--release] [--skip-ui]");
    println!("  install [name|all] [--force] [--skip-ui]");
    println!("  bump <name> <X.Y.Z>");
    println!("  test [name|all]");
    println!("  check [--skip-ui]");
    println!("  bench");
}

struct BenchMcp {
    child: Child,
    stdin: Option<ChildStdin>,
    reader: BufReader<ChildStdout>,
    next_id: u64,
}

impl BenchMcp {
    fn spawn(bin: &Path, envs: &[(&str, String)]) -> Result<Self, String> {
        let mut cmd = Command::new(bin);
        cmd.arg("mcp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        for (k, v) in envs {
            cmd.env(k, v);
        }
        let mut child = cmd.spawn().map_err(|e| format!("spawn {}: {e}", bin.display()))?;
        let stdin = child.stdin.take().ok_or("missing stdin")?;
        let stdout = child.stdout.take().ok_or("missing stdout")?;
        Ok(Self {
            child,
            stdin: Some(stdin),
            reader: BufReader::new(stdout),
            next_id: 1,
        })
    }

    fn send(&mut self, msg: serde_json::Value) -> Result<(), String> {
        let stdin = self.stdin.as_mut().ok_or("stdin closed")?;
        writeln!(stdin, "{msg}").map_err(|e| format!("write: {e}"))?;
        stdin.flush().map_err(|e| format!("flush: {e}"))
    }

    fn wait_id(&mut self, target_id: u64) -> Result<(), String> {
        let mut line = String::new();
        loop {
            line.clear();
            let n = self.reader.read_line(&mut line).map_err(|e| format!("read: {e}"))?;
            if n == 0 {
                return Err(format!("EOF waiting for id={target_id}"));
            }
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let val: serde_json::Value =
                serde_json::from_str(trimmed).map_err(|e| format!("bad json: {e}"))?;
            if val.get("id").and_then(serde_json::Value::as_u64) == Some(target_id) {
                return Ok(());
            }
        }
    }

    fn call(&mut self, method: &str, params: serde_json::Value) -> Result<f64, String> {
        let id = self.next_id;
        self.next_id += 1;
        let t0 = Instant::now();
        self.send(serde_json::json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        }))?;
        self.wait_id(id)?;
        Ok(t0.elapsed().as_secs_f64() * 1000.0)
    }

    fn bench_cancel_poll(&mut self) -> Result<f64, String> {
        let id = 100u64;
        self.send(serde_json::json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "tools/call",
            "params": { "name": "ui_poll_events", "arguments": { "cursor": 0, "waitMs": 10000 } },
        }))?;
        std::thread::sleep(Duration::from_millis(80));
        let t0 = Instant::now();
        self.send(serde_json::json!({
            "jsonrpc": "2.0",
            "method": "notifications/cancelled",
            "params": { "requestId": id },
        }))?;
        self.wait_id(id)?;
        Ok(t0.elapsed().as_secs_f64() * 1000.0)
    }

    fn close_timed(mut self) -> Result<f64, String> {
        let t0 = Instant::now();
        drop(self.stdin.take());
        let status = self.child.wait().map_err(|e| format!("wait: {e}"))?;
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        if !status.success() {
            return Err(format!("exited with status {status}"));
        }
        Ok(ms)
    }
}

fn cmd_bench() -> Result<(), String> {
    let root = workspace_root();
    println!("=== ARTIFACT SIZES ===");
    for spec in PLUGINS {
        let bin = root.join("target/release").join(spec.pkg_name);
        if let Ok(meta) = fs::metadata(&bin) {
            println!("bin {:<12} {:>9} B ({:>6.1} KiB)", spec.id, meta.len(), meta.len() as f64 / 1024.0);
        } else {
            println!("bin {:<12} missing", spec.id);
        }
    }
    let showcase = root.join("packages/orbit-ui/dist/showcase.html");
    if let Ok(meta) = fs::metadata(&showcase) {
        println!("ui  {:<12} {:>9} B ({:>6.1} KiB)", "showcase", meta.len(), meta.len() as f64 / 1024.0);
    }
    for spec in PLUGINS.iter().filter(|p| p.has_ui) {
        let html = root.join(spec.rel_dir).join("dist/app.html");
        if let Ok(meta) = fs::metadata(&html) {
            println!("ui  {:<12} {:>9} B ({:>6.1} KiB)", spec.id, meta.len(), meta.len() as f64 / 1024.0);
        } else {
            println!("ui  {:<12} missing", spec.id);
        }
    }

    println!("\n=== LATENCY & CONCURRENCY ===");
    let nudge_bin = root.join("target/release/agy-nudge");
    if nudge_bin.is_file() {
        // Warm up page-in / macOS signature cache before sampling.
        for _ in 0..2 {
            let mut child = Command::new(&nudge_bin)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| format!("spawn agy-nudge warmup: {e}"))?;
            if let Some(mut s) = child.stdin.take() {
                let _ = s.write_all(b"{}");
            }
            let _ = child.wait();
        }
        let mut samples = Vec::with_capacity(20);
        for _ in 0..20 {
            let t0 = Instant::now();
            let mut child = Command::new(&nudge_bin)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| format!("spawn agy-nudge: {e}"))?;
            if let Some(mut s) = child.stdin.take() {
                let _ = s.write_all(b"{}");
            }
            let _ = child.wait();
            samples.push(t0.elapsed().as_secs_f64() * 1000.0);
        }
        let avg = samples.iter().sum::<f64>() / samples.len() as f64;
        samples.sort_by(|a, b| a.total_cmp(b));
        let p50 = percentile_sorted(&samples, 0.50);
        let p95 = percentile_sorted(&samples, 0.95);
        let min = samples[0];
        let max = samples[samples.len() - 1];
        println!(
            "agy-nudge    20x warm: avg={avg:>5.2}ms p50={p50:>5.2}ms p95={p95:>5.2}ms min={min:>5.2}ms max={max:>5.2}ms"
        );
    }

    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let tmp = std::env::temp_dir().join(format!("orbit-bench-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&tmp).map_err(|e| format!("mkdir tmp: {e}"))?;

    // agent-pulse
    let pulse_bin = root.join("target/release/agent-pulse");
    if pulse_bin.is_file() {
        let pdata = tmp.join("pulse-data");
        fs::create_dir_all(&pdata).ok();
        let mut c = BenchMcp::spawn(&pulse_bin, &[("AGENT_PULSE_DATA_DIR", pdata.to_string_lossy().into_owned())])?;
        let init_ms = c.call("initialize", serde_json::json!({ "protocolVersion": "2025-06-18" }))?;
        let mut ping_sum = 0.0;
        for _ in 0..10 {
            ping_sum += c.call("ping", serde_json::json!({}))?;
        }
        let tools_ms = c.call("tools/list", serde_json::json!({}))?;
        let res_ms = c.call("resources/read", serde_json::json!({ "uri": "ui://agent-pulse/app.html" }))?;
        let eof_ms = c.close_timed()?;
        println!(
            "agent-pulse  init={init_ms:>5.2}ms ping_avg={:>5.2}ms tools={tools_ms:>5.2}ms res={res_ms:>5.2}ms eof={eof_ms:>6.2}ms",
            ping_sum / 10.0
        );
    }

    // pi-slice
    let pi_bin = root.join("target/release/pi-slice");
    if pi_bin.is_file() {
        let mut c = BenchMcp::spawn(&pi_bin, &[])?;
        let init_ms = c.call("initialize", serde_json::json!({ "protocolVersion": "2025-06-18" }))?;
        let mut ping_sum = 0.0;
        for _ in 0..10 {
            ping_sum += c.call("ping", serde_json::json!({}))?;
        }
        let tools_ms = c.call("tools/list", serde_json::json!({}))?;
        let res_ms = c.call("resources/read", serde_json::json!({ "uri": "ui://pi-slice/app.html" }))?;
        let cancel_ms = c.bench_cancel_poll()?;
        let eof_ms = c.close_timed()?;
        println!(
            "pi-slice     init={init_ms:>5.2}ms ping_avg={:>5.2}ms tools={tools_ms:>5.2}ms res={res_ms:>5.2}ms cancel={cancel_ms:>6.2}ms eof={eof_ms:>6.2}ms",
            ping_sum / 10.0
        );
    }

    // colab-slide
    let colab_bin = root.join("target/release/colab-slide");
    if colab_bin.is_file() {
        let mock_py = tmp.join("mock_colab_worker.py");
        fs::write(
            &mock_py,
            "import json, os, sys\nout = os.fdopen(os.dup(sys.stdout.fileno()), 'wb', buffering=0)\nfor raw in sys.stdin.buffer:\n    r = json.loads(raw)\n    rid, m = r.get('id'), r.get('method')\n    out.write((json.dumps({'id': rid, 'ok': True, 'result': {'ok': True}}) + '\\n').encode())\n    if m == 'shutdown': break\n",
        ).map_err(|e| format!("write mock py: {e}"))?;
        let mut c = BenchMcp::spawn(
            &colab_bin,
            &[
                ("COLAB_SLIDE_WORKER_SCRIPT", mock_py.to_string_lossy().into_owned()),
                ("COLAB_PYTHON_BIN", "python3".to_owned()),
            ],
        )?;
        let init_ms = c.call("initialize", serde_json::json!({ "protocolVersion": "2025-06-18" }))?;
        let mut ping_sum = 0.0;
        for _ in 0..10 {
            ping_sum += c.call("ping", serde_json::json!({}))?;
        }
        let tools_ms = c.call("tools/list", serde_json::json!({}))?;
        let res_ms = c.call("resources/read", serde_json::json!({ "uri": "ui://colab-slide/app.html" }))?;
        let cancel_ms = c.bench_cancel_poll()?;
        let eof_ms = c.close_timed()?;
        println!(
            "colab-slide  init={init_ms:>5.2}ms ping_avg={:>5.2}ms tools={tools_ms:>5.2}ms res={res_ms:>5.2}ms cancel={cancel_ms:>6.2}ms eof={eof_ms:>6.2}ms",
            ping_sum / 10.0
        );
    }

    let _ = fs::remove_dir_all(&tmp);
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        print_usage();
        return ExitCode::from(2);
    }
    let res = match args[0].as_str() {
        "list" => cmd_list(),
        "build" => cmd_build(&args[1..]),
        "install" => cmd_install(&args[1..]),
        "bump" => cmd_bump(&args[1..]),
        "test" => cmd_test(&args[1..]),
        "check" => cmd_check(&args[1..]),
        "bench" => cmd_bench(),
        "help" | "--help" | "-h" => {
            print_usage();
            Ok(())
        }
        other => Err(format!("unknown command: {other}")),
    };
    match res {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_percentiles_on_sorted_samples() {
        let xs = vec![1.0, 2.0, 3.0, 4.0, 10.0];
        assert_eq!(percentile_sorted(&[], 0.5), 0.0);
        assert_eq!(percentile_sorted(&xs, 0.5), 3.0);
        assert_eq!(percentile_sorted(&xs, 0.95), 10.0);
    }

    #[test]
    fn validates_strict_semver() {
        assert!(is_valid_semver("0.0.0"));
        assert!(is_valid_semver("1.12.3"));
        for bad in ["", "v1.0.0", "1.0", "1.0.0-alpha", "1..2", "a.b.c"] {
            assert!(!is_valid_semver(bad), "expected invalid: {bad}");
        }
    }

    #[test]
    fn parses_and_rewrites_cargo_package_version_only() {
        let input = "[package]\nname = \"demo\"\nversion = \"0.0.0\"\n\n[dependencies]\nserde = { version = \"1\" }\n";
        assert_eq!(parse_version_helper(input).as_deref(), Some("0.0.0"));
        let out = rewrite_cargo_version(input, "0.1.0").unwrap();
        assert!(out.contains("version = \"0.1.0\""));
        assert!(out.contains("serde = { version = \"1\" }"));
        assert!(out.ends_with('\n'));
    }

    fn parse_version_helper(input: &str) -> Option<String> {
        registry::parse_cargo_version(input)
    }

    #[test]
    fn rewrites_json_version_preserving_order() {
        let input = "{\n  \"name\": \"agy-nudge\",\n  \"version\": \"0.0.0\",\n  \"description\": \"hi\"\n}\n";
        let out = rewrite_json_version(input, "1.2.3").unwrap();
        let expected = "{\n  \"name\": \"agy-nudge\",\n  \"version\": \"1.2.3\",\n  \"description\": \"hi\"\n}\n";
        assert_eq!(out, expected);
    }

    #[test]
    fn atomic_install_binary_replaces_existing_file() {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("xtask-bin-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let src = dir.join("src_bin");
        let dst = dir.join("bin/demo");
        fs::write(&src, b"new-bin").unwrap();
        let sz = atomic_install_binary(&src, &dst).unwrap();
        assert_eq!(sz, 7);
        assert_eq!(fs::read(&dst).unwrap(), b"new-bin");
        #[cfg(unix)]
        {
            let mode = fs::metadata(&dst).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o755);
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn skips_python_cache_and_metadata_files() {
        assert!(should_skip(Path::new("/a/b/__pycache__")));
        assert!(should_skip(Path::new("/a/b/main.pyc")));
        assert!(should_skip(Path::new("/a/b/main.pyo")));
        assert!(should_skip(Path::new("/a/b/.DS_Store")));
        assert!(should_skip(Path::new("/a/b/._main.py")));
        assert!(!should_skip(Path::new("/a/b/main.py")));
        assert!(!should_skip(Path::new("/a/b/requirements.txt")));
    }

    #[cfg(unix)]
    #[test]
    fn ensure_real_install_dir_replaces_symlink_without_touching_target() {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("xtask-sym-{}-{nanos}", std::process::id()));
        let target = root.join("legacy");
        let dest = root.join("installed");
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("keep.txt"), b"legacy").unwrap();
        std::os::unix::fs::symlink(&target, &dest).unwrap();

        ensure_real_install_dir(&dest).unwrap();
        assert!(!fs::symlink_metadata(&dest).unwrap().file_type().is_symlink());
        assert!(dest.is_dir());
        assert_eq!(fs::read(target.join("keep.txt")).unwrap(), b"legacy");
        assert!(!target.join("new.txt").exists());
        let _ = fs::remove_dir_all(&root);
    }
}
