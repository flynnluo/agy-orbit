//! Standalone manifest-driven manager for agy-orbit plugins:
//!   list | build | install | bump | test | sync-spec | check | bench

mod manifest;

use manifest::{
    find_plugin, installed_dir_for, load_plugins, read_cargo_version, read_json_version, repo_root,
    rewrite_cargo_version, rewrite_json_version, PluginSpec,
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

fn resolve_targets<'a>(
    plugins: &'a [PluginSpec],
    target: Option<&str>,
) -> Result<Vec<&'a PluginSpec>, String> {
    match target {
        None | Some("all") => Ok(plugins.iter().collect()),
        Some(name) => find_plugin(plugins, name).map(|p| vec![p]).ok_or_else(|| {
            let known = plugins
                .iter()
                .map(|p| p.id.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            format!("unknown plugin: {name} (known: {known})")
        }),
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
            fs::copy(&sp, &dp)
                .map_err(|e| format!("copy {} -> {}: {e}", sp.display(), dp.display()))?;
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
    Ok(fs::metadata(dst).map(|m| m.len()).unwrap_or(0))
}

fn run_status(cmd: &mut Command, label: &str) -> Result<(), String> {
    let status = cmd
        .status()
        .map_err(|e| format!("failed to execute {label}: {e}"))?;
    if !status.success() {
        return Err(format!("{label} exited with status {status}"));
    }
    Ok(())
}

fn should_skip_ui(args: &[String]) -> bool {
    args.iter().any(|a| a == "--skip-ui")
        || std::env::var("ORBIT_SKIP_UI").is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
}

fn check_decoupling(root: &Path, plugins: &[PluginSpec]) -> Result<(), String> {
    let mut violations = Vec::new();
    for spec in plugins {
        let pdir = root.join(&spec.dir);
        let cargo_path = pdir.join("Cargo.toml");
        let cargo_raw = fs::read_to_string(&cargo_path)
            .map_err(|e| format!("read {}: {e}", cargo_path.display()))?;
        for forbidden in ["../", "orbit-agy", "orbit-mcp", ".workspace = true", ".workspace=true"] {
            if cargo_raw.contains(forbidden) {
                violations.push(format!("{}: Cargo.toml contains '{forbidden}'", spec.id));
            }
        }
        if spec.has_ui {
            for rel in ["ui/package.json", "ui/build.mjs", "ui/tsconfig.json"] {
                let path = pdir.join(rel);
                if !path.is_file() {
                    continue;
                }
                let raw = fs::read_to_string(&path)
                    .map_err(|e| format!("read {}: {e}", path.display()))?;
                for forbidden in ["@agy-orbit/ui", "../../../packages/", "../../packages/", "tsconfig.base.json"] {
                    if raw.contains(forbidden) {
                        violations.push(format!("{}: {rel} contains '{forbidden}'", spec.id));
                    }
                }
            }
        }
    }
    if !violations.is_empty() {
        return Err(format!("decoupling violation(s):\n  {}", violations.join("\n  ")));
    }
    Ok(())
}

fn check_spec_sync(root: &Path, plugins: &[PluginSpec]) -> Result<(), String> {
    let spec_path = root.join("spec/design-tokens.css");
    let canonical = fs::read_to_string(&spec_path)
        .map_err(|e| format!("read {}: {e}", spec_path.display()))?;
    let mut drifts = Vec::new();
    for spec in plugins.iter().filter(|p| p.has_ui) {
        let target = root.join(&spec.dir).join("ui/src/styles/00-tokens.css");
        match fs::read_to_string(&target) {
            Ok(raw) if raw == canonical => {}
            Ok(_) => drifts.push(format!("{}: ui/src/styles/00-tokens.css differs from spec/design-tokens.css", spec.id)),
            Err(e) => drifts.push(format!("{}: missing ui/src/styles/00-tokens.css ({e})", spec.id)),
        }
    }
    if !drifts.is_empty() {
        return Err(format!(
            "spec drift detected (run `./orbit sync-spec`):\n  {}",
            drifts.join("\n  ")
        ));
    }
    Ok(())
}

fn cmd_sync_spec(root: &Path, plugins: &[PluginSpec]) -> Result<(), String> {
    let spec_path = root.join("spec/design-tokens.css");
    let canonical = fs::read_to_string(&spec_path)
        .map_err(|e| format!("read {}: {e}", spec_path.display()))?;
    for spec in plugins.iter().filter(|p| p.has_ui) {
        let target = root.join(&spec.dir).join("ui/src/styles/00-tokens.css");
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("mkdir {}: {e}", parent.display()))?;
        }
        fs::write(&target, &canonical)
            .map_err(|e| format!("write {}: {e}", target.display()))?;
        println!("synced spec/design-tokens.css -> {}", target.display());
    }
    Ok(())
}

fn cmd_list(root: &Path, plugins: &[PluginSpec]) -> Result<(), String> {
    println!(
        "{:<14} {:<8} {:<10} {:<10} {:<6} {}",
        "ID", "KIND", "CARGO", "MANIFEST", "SYNC", "INSTALL_DIR"
    );
    for spec in plugins {
        let pdir = root.join(&spec.dir);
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
    let pdir = root.join(&spec.dir);
    if spec.has_ui && !skip_ui {
        let ui_dir = pdir.join("ui");
        if ui_dir.join("package.json").is_file() {
            let mut npm = Command::new("npm");
            npm.current_dir(&ui_dir).args(["run", "build"]);
            run_status(&mut npm, &format!("npm run build ({})", spec.id))?;
        }
    }
    let mut cargo = Command::new("cargo");
    cargo.current_dir(&pdir).args(["build", "--offline"]);
    if release {
        cargo.arg("--release");
    }
    run_status(&mut cargo, &format!("cargo build ({})", spec.id))
}

fn cmd_build(root: &Path, plugins: &[PluginSpec], args: &[String]) -> Result<(), String> {
    let release = args.iter().any(|a| a == "--release");
    let skip_ui = should_skip_ui(args);
    let target = args.iter().find(|a| !a.starts_with('-')).map(String::as_str);
    for spec in resolve_targets(plugins, target)? {
        build_one(root, spec, release, skip_ui)?;
    }
    Ok(())
}

fn cmd_install(root: &Path, plugins: &[PluginSpec], args: &[String]) -> Result<(), String> {
    let force = args.iter().any(|a| a == "--force");
    let skip_ui = should_skip_ui(args);
    let target = args.iter().find(|a| !a.starts_with('-')).map(String::as_str);
    let single = target.is_some() && target != Some("all");
    let specs = resolve_targets(plugins, target)?;

    for spec in specs {
        let pdir = root.join(&spec.dir);
        let cargo_ver = read_cargo_version(&pdir.join("Cargo.toml"))?;
        let manifest_ver = read_json_version(&pdir.join("plugin/plugin.json"))?;
        if cargo_ver != manifest_ver {
            return Err(format!(
                "version mismatch for {}: Cargo.toml ({cargo_ver}) != plugin/plugin.json ({manifest_ver})",
                spec.id
            ));
        }
        build_one(root, spec, true, skip_ui)?;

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
        for file in &spec.preserve_files {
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
        for dir in &spec.extra_copy_dirs {
            let sd = pdir.join(dir);
            if sd.is_dir() {
                let dd = dest.join(dir);
                if dd.exists() {
                    let _ = fs::remove_dir_all(&dd);
                }
                copy_dir_recursive(&sd, &dd)?;
            }
        }

        let bin_src = pdir.join("target/release").join(&spec.id);
        let bin_dst = dest.join("bin").join(&spec.id);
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

fn cmd_bump(root: &Path, plugins: &[PluginSpec], args: &[String]) -> Result<(), String> {
    if args.len() != 2 {
        return Err("usage: orbit bump <plugin> <X.Y.Z>".to_owned());
    }
    let name = &args[0];
    let version = &args[1];
    if !is_valid_semver(version) {
        return Err(format!("invalid semver version: {version} (expected X.Y.Z)"));
    }
    let spec = find_plugin(plugins, name).ok_or_else(|| format!("unknown plugin: {name}"))?;
    let pdir = root.join(&spec.dir);

    let cargo_path = pdir.join("Cargo.toml");
    let cargo_raw = fs::read_to_string(&cargo_path)
        .map_err(|e| format!("read {}: {e}", cargo_path.display()))?;
    fs::write(&cargo_path, rewrite_cargo_version(&cargo_raw, version)?)
        .map_err(|e| format!("write {}: {e}", cargo_path.display()))?;

    let manifest_path = pdir.join("plugin/plugin.json");
    let manifest_raw = fs::read_to_string(&manifest_path)
        .map_err(|e| format!("read {}: {e}", manifest_path.display()))?;
    fs::write(&manifest_path, rewrite_json_version(&manifest_raw, version)?)
        .map_err(|e| format!("write {}: {e}", manifest_path.display()))?;

    let ui_pkg = pdir.join("ui/package.json");
    if ui_pkg.is_file() {
        let raw = fs::read_to_string(&ui_pkg)
            .map_err(|e| format!("read {}: {e}", ui_pkg.display()))?;
        fs::write(&ui_pkg, rewrite_json_version(&raw, version)?)
            .map_err(|e| format!("write {}: {e}", ui_pkg.display()))?;
    }

    println!("bumped {} -> v{version}", spec.id);
    println!("next: git tag {}@v{version}", spec.id);
    Ok(())
}

fn test_one(root: &Path, spec: &PluginSpec) -> Result<(), String> {
    let pdir = root.join(&spec.dir);
    let mut cargo = Command::new("cargo");
    cargo.current_dir(&pdir).args(["test", "--offline"]);
    run_status(&mut cargo, &format!("cargo test ({})", spec.id))?;
    if let Some(py_dir) = &spec.python_tests {
        let mut py = Command::new("python3");
        py.current_dir(&pdir)
            .args(["-m", "unittest", "discover", "-s", py_dir, "-v"]);
        run_status(&mut py, &format!("python3 unittest ({})", spec.id))?;
    }
    Ok(())
}

fn cmd_test(root: &Path, plugins: &[PluginSpec], args: &[String]) -> Result<(), String> {
    let target = args.iter().find(|a| !a.starts_with('-')).map(String::as_str);
    for spec in resolve_targets(plugins, target)? {
        test_one(root, spec)?;
    }
    Ok(())
}

fn cmd_check(root: &Path, plugins: &[PluginSpec], args: &[String]) -> Result<(), String> {
    let skip_ui = should_skip_ui(args);

    println!("=== 1. DECOUPLING GATE ===");
    check_decoupling(root, plugins)?;
    println!("all {} plugins have zero cross-directory dependencies", plugins.len());

    println!("\n=== 2. SPEC SYNC ===");
    check_spec_sync(root, plugins)?;
    println!("all UI plugins match spec/design-tokens.css");

    println!("\n=== 3. VERSION SYNC ===");
    let mut drifts = Vec::new();
    for spec in plugins {
        let pdir = root.join(&spec.dir);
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
    println!("all {} plugin versions synced", plugins.len());

    println!("\n=== 4. UI TYPECHECK & BUILD ===");
    if !skip_ui {
        for spec in plugins.iter().filter(|p| p.has_ui) {
            let ui_dir = root.join(&spec.dir).join("ui");
            let mut tc = Command::new("npm");
            tc.current_dir(&ui_dir).args(["run", "typecheck"]);
            run_status(&mut tc, &format!("npm run typecheck ({})", spec.id))?;
            let mut bui = Command::new("npm");
            bui.current_dir(&ui_dir).args(["run", "build"]);
            run_status(&mut bui, &format!("npm run build ({})", spec.id))?;
        }
    } else {
        println!("(skipped)");
    }

    println!("\n=== 5. ORBIT-CLI & PLUGIN TESTS ===");
    let mut cli_test = Command::new("cargo");
    cli_test
        .current_dir(root.join("orbit-cli"))
        .args(["test", "--offline"]);
    run_status(&mut cli_test, "cargo test (orbit-cli)")?;
    for spec in plugins {
        test_one(root, spec)?;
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
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("spawn {}: {e}", bin.display()))?;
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
            let n = self
                .reader
                .read_line(&mut line)
                .map_err(|e| format!("read: {e}"))?;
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

fn cmd_bench(root: &Path, plugins: &[PluginSpec]) -> Result<(), String> {
    println!("=== ARTIFACT SIZES ===");
    for spec in plugins {
        let bin = root.join(&spec.dir).join("target/release").join(&spec.id);
        if let Ok(meta) = fs::metadata(&bin) {
            println!(
                "bin {:<12} {:>9} B ({:>6.1} KiB)",
                spec.id,
                meta.len(),
                meta.len() as f64 / 1024.0
            );
        } else {
            println!("bin {:<12} missing", spec.id);
        }
    }
    for spec in plugins.iter().filter(|p| p.has_ui) {
        let html = root.join(&spec.dir).join("dist/app.html");
        if let Ok(meta) = fs::metadata(&html) {
            println!(
                "ui  {:<12} {:>9} B ({:>6.1} KiB)",
                spec.id,
                meta.len(),
                meta.len() as f64 / 1024.0
            );
        } else {
            println!("ui  {:<12} missing", spec.id);
        }
    }

    println!("\n=== LATENCY & CONCURRENCY ===");
    let nudge_bin = root.join("agy-nudge/target/release/agy-nudge");
    if nudge_bin.is_file() {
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
        samples.sort_by(f64::total_cmp);
        let p50 = percentile_sorted(&samples, 0.50);
        let p95 = percentile_sorted(&samples, 0.95);
        println!(
            "agy-nudge    20x warm: avg={avg:>5.2}ms p50={p50:>5.2}ms p95={p95:>5.2}ms min={:>5.2}ms max={:>5.2}ms",
            samples[0],
            samples[samples.len() - 1]
        );
    }

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp = std::env::temp_dir().join(format!("orbit-bench-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&tmp).map_err(|e| format!("mkdir tmp: {e}"))?;

    let pulse_bin = root.join("agent-pulse/target/release/agent-pulse");
    if pulse_bin.is_file() {
        let pdata = tmp.join("pulse-data");
        fs::create_dir_all(&pdata).ok();
        let mut c = BenchMcp::spawn(
            &pulse_bin,
            &[("AGENT_PULSE_DATA_DIR", pdata.to_string_lossy().into_owned())],
        )?;
        let init_ms =
            c.call("initialize", serde_json::json!({ "protocolVersion": "2025-06-18" }))?;
        let mut ping_sum = 0.0;
        for _ in 0..10 {
            ping_sum += c.call("ping", serde_json::json!({}))?;
        }
        let tools_ms = c.call("tools/list", serde_json::json!({}))?;
        let res_ms = c.call(
            "resources/read",
            serde_json::json!({ "uri": "ui://agent-pulse/app.html" }),
        )?;
        let eof_ms = c.close_timed()?;
        println!(
            "agent-pulse  init={init_ms:>5.2}ms ping_avg={:>5.2}ms tools={tools_ms:>5.2}ms res={res_ms:>5.2}ms eof={eof_ms:>6.2}ms",
            ping_sum / 10.0
        );
    }

    let colab_bin = root.join("colab-slide/target/release/colab-slide");
    if colab_bin.is_file() {
        let mock_py = tmp.join("mock_colab_worker.py");
        fs::write(
            &mock_py,
            "import json, os, sys\nout = os.fdopen(os.dup(sys.stdout.fileno()), 'wb', buffering=0)\nfor raw in sys.stdin.buffer:\n    r = json.loads(raw)\n    rid, m = r.get('id'), r.get('method')\n    out.write((json.dumps({'id': rid, 'ok': True, 'result': {'ok': True}}) + '\\n').encode())\n    if m == 'shutdown': break\n",
        )
        .map_err(|e| format!("write mock py: {e}"))?;
        let mut c = BenchMcp::spawn(
            &colab_bin,
            &[
                (
                    "COLAB_SLIDE_WORKER_SCRIPT",
                    mock_py.to_string_lossy().into_owned(),
                ),
                ("COLAB_PYTHON_BIN", "python3".to_owned()),
            ],
        )?;
        let init_ms =
            c.call("initialize", serde_json::json!({ "protocolVersion": "2025-06-18" }))?;
        let mut ping_sum = 0.0;
        for _ in 0..10 {
            ping_sum += c.call("ping", serde_json::json!({}))?;
        }
        let tools_ms = c.call("tools/list", serde_json::json!({}))?;
        let res_ms = c.call(
            "resources/read",
            serde_json::json!({ "uri": "ui://colab-slide/app.html" }),
        )?;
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

fn print_usage() {
    println!("usage: ./orbit <command>");
    println!("  list");
    println!("  build [name|all] [--release] [--skip-ui]");
    println!("  install [name|all] [--force] [--skip-ui]");
    println!("  bump <name> <X.Y.Z>");
    println!("  test [name|all]");
    println!("  sync-spec");
    println!("  check [--skip-ui]");
    println!("  bench");
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        print_usage();
        return ExitCode::from(2);
    }
    let root = repo_root();
    let plugins = match load_plugins(&root) {
        Ok(p) => p,
        Err(err) => {
            eprintln!("error: {err}");
            return ExitCode::FAILURE;
        }
    };
    let res = match args[0].as_str() {
        "list" => cmd_list(&root, &plugins),
        "build" => cmd_build(&root, &plugins, &args[1..]),
        "install" => cmd_install(&root, &plugins, &args[1..]),
        "bump" => cmd_bump(&root, &plugins, &args[1..]),
        "test" => cmd_test(&root, &plugins, &args[1..]),
        "sync-spec" => cmd_sync_spec(&root, &plugins),
        "check" => cmd_check(&root, &plugins, &args[1..]),
        "bench" => cmd_bench(&root, &plugins),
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
    fn parses_plugins_toml_manifest() {
        let raw = r#"
# comment
[[plugin]]
id = "agy-nudge"
dir = "agy-nudge"
kind = "hook"
has_ui = false
preserve_files = ["settings.json"]
extra_copy_dirs = []
python_tests = ""

[[plugin]]
id = "colab-slide"
dir = "colab-slide"
kind = "mcp-app"
has_ui = true
preserve_files = []
extra_copy_dirs = ["worker"]
python_tests = "tests/python"
"#;
        let specs = manifest::parse_plugins_toml(raw).unwrap();
        assert_eq!(specs.len(), 2);
        assert_eq!(specs[0].id, "agy-nudge");
        assert_eq!(specs[0].preserve_files, vec!["settings.json"]);
        assert_eq!(specs[0].python_tests, None);
        assert_eq!(specs[1].id, "colab-slide");
        assert!(specs[1].has_ui);
        assert_eq!(specs[1].extra_copy_dirs, vec!["worker"]);
        assert_eq!(specs[1].python_tests.as_deref(), Some("tests/python"));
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
        assert_eq!(manifest::parse_cargo_version(input).as_deref(), Some("0.0.0"));
        let out = rewrite_cargo_version(input, "0.1.0").unwrap();
        assert!(out.contains("version = \"0.1.0\""));
        assert!(out.contains("serde = { version = \"1\" }"));
        assert!(out.ends_with('\n'));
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
        let dir = std::env::temp_dir().join(format!("orbit-cli-bin-{}-{nanos}", std::process::id()));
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
        let root = std::env::temp_dir().join(format!("orbit-cli-sym-{}-{nanos}", std::process::id()));
        let target = root.join("legacy");
        let dest = root.join("installed");
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("keep.txt"), b"legacy").unwrap();
        std::os::unix::fs::symlink(&target, &dest).unwrap();

        ensure_real_install_dir(&dest).unwrap();
        assert!(!fs::symlink_metadata(&dest).unwrap().file_type().is_symlink());
        assert!(dest.is_dir());
        assert_eq!(fs::read(target.join("keep.txt")).unwrap(), b"legacy");
        let _ = fs::remove_dir_all(&root);
    }
}
