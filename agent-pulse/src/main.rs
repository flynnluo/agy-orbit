//! Agent Pulse binary: MCP stdio server + `sync` / `statusline` / `maintain` CLI.

mod adapters;
mod db;
mod format;
mod jsonl;
mod kinetics;
mod mcp;
mod mcp_stdio;
mod pricing;
mod proto;
mod sqlite;
mod sync;
mod types;
mod util;

use db::PulseDatabase;
use format::format_statusline;
use mcp::{handle_request, PulseRuntime};
use crate::mcp_stdio::serve_stdio;
use crate::util::{default_plugin_data, default_plugin_root, home_dir, proc_env};
use pricing::PricingEngine;
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::{Arc, Mutex};
use sync::SyncEngine;
use types::{MaintainOptions, APP_VERSION};

struct ParsedCli {
    command: String,
    flags: HashMap<String, Option<String>>,
}

fn parse_cli(args: &[String]) -> ParsedCli {
    let mut command = "mcp".to_owned();
    let mut i = 0usize;
    if let Some(first) = args.first() {
        if !first.starts_with('-') {
            command = first.clone();
            i = 1;
        }
    }
    let mut flags = HashMap::new();
    while i < args.len() {
        let a = &args[i];
        if a == "-h" || a == "--help" {
            flags.insert("help".to_owned(), None);
            i += 1;
            continue;
        }
        if let Some(stripped) = a.strip_prefix("--") {
            if let Some((k, v)) = stripped.split_once('=') {
                flags.insert(k.to_owned(), Some(v.to_owned()));
            } else if args.get(i + 1).is_some_and(|n| !n.starts_with("--")) {
                flags.insert(stripped.to_owned(), Some(args[i + 1].clone()));
                i += 1;
            } else {
                flags.insert(stripped.to_owned(), None);
            }
        }
        i += 1;
    }
    ParsedCli { command, flags }
}

fn flag_str<'a>(cli: &'a ParsedCli, key: &str) -> Option<&'a str> {
    cli.flags
        .get(key)
        .and_then(Option::as_deref)
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with("${"))
}

fn flag_i64(cli: &ParsedCli, key: &str, fallback: i64) -> i64 {
    flag_str(cli, key)
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or(fallback)
}

fn flag_u64(cli: &ParsedCli, key: &str, fallback: u64) -> u64 {
    flag_str(cli, key)
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(fallback)
}

fn print_help() {
    println!("agent-pulse v{APP_VERSION}");
    println!();
    println!("Usage:");
    println!("  agent-pulse [mcp]       Run MCP stdio server (default)");
    println!("  agent-pulse sync        Run incremental local log sync [--budget-ms N] [--throttle-sec N]");
    println!("  agent-pulse statusline  Print today's single-line usage summary [--sync] [--budget-ms N] [--tz-offset-min N]");
    println!("  agent-pulse maintain    Checkpoint WAL and VACUUM [--no-checkpoint] [--no-vacuum] [--prune-days N]");
    println!();
    println!("Common options:");
    println!("  --db-path <path>        Override SQLite DB path");
    println!("  --data-dir <path>       Override data directory (default: $PLUGIN_DATA or ~/.gemini/antigravity/plugin_data/agent-pulse)");
    println!("  --plugin-root <path>    Override root directory for optional schema/pricing files");
    println!("  --home-dir <path>       Override home directory for log discovery");
}

fn run_main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cli = parse_cli(&args);
    if cli.flags.contains_key("help") || cli.command == "help" {
        print_help();
        return Ok(());
    }

    let plugin_root = flag_str(&cli, "plugin-root")
        .map(PathBuf::from)
        .unwrap_or_else(|| default_plugin_root(&proc_env));
    let home = flag_str(&cli, "home-dir")
        .map(PathBuf::from)
        .or_else(home_dir)
        .unwrap_or_else(|| PathBuf::from("."));
    let data_dir = flag_str(&cli, "data-dir")
        .map(PathBuf::from)
        .unwrap_or_else(|| default_plugin_data("agent-pulse", &proc_env));
    let db_path = match flag_str(&cli, "db-path") {
        Some(raw) if raw != "/usage.db" => PathBuf::from(raw),
        _ => data_dir.join("usage.db"),
    };

    let pricing = PricingEngine::load(Some(&plugin_root), Some(&data_dir));
    let mut db = PulseDatabase::open(&db_path.to_string_lossy(), Some(&plugin_root), pricing)
        .map_err(|e| e.to_string())?;
    db.ensure_pricing_version().map_err(|e| e.to_string())?;

    let sync = SyncEngine::new();

    match cli.command.as_str() {
        "sync" => {
            let summary = sync
                .run_incremental_sync(
                    &mut db,
                    &home,
                    flag_u64(&cli, "budget-ms", 15_000),
                    flag_u64(&cli, "throttle-sec", 0),
                    None,
                )
                .map_err(|e| e.to_string())?;
            println!("{}", serde_json::to_string_pretty(&summary).map_err(|e| e.to_string())?);
            Ok(())
        }
        "statusline" => {
            if cli.flags.contains_key("sync") {
                sync.run_incremental_sync(&mut db, &home, flag_u64(&cli, "budget-ms", 2_000), 0, None)
                    .map_err(|e| e.to_string())?;
            }
            let tz = cli
                .flags
                .contains_key("tz-offset-min")
                .then(|| flag_i64(&cli, "tz-offset-min", 0) as i32);
            println!("{}", format_statusline(&db.query_today_statusline(tz)));
            Ok(())
        }
        "maintain" => {
            let res = db
                .maintain(&MaintainOptions {
                    checkpoint: !cli.flags.contains_key("no-checkpoint"),
                    vacuum: !cli.flags.contains_key("no-vacuum"),
                    prune_days: if cli.flags.contains_key("prune-days") {
                        flag_i64(&cli, "prune-days", 0)
                    } else {
                        0
                    },
                })
                .map_err(|e| e.to_string())?;
            println!("{}", serde_json::to_string_pretty(&res).map_err(|e| e.to_string())?);
            Ok(())
        }
        "mcp" => {
            let rt = Arc::new(PulseRuntime {
                db: Mutex::new(db),
                sync,
                pricing_gate: Mutex::new(()),
                plugin_root: Some(plugin_root),
                home_dir: home,
                data_dir,
            });
            serve_stdio(move |req, ctx| handle_request(&rt, req, ctx)).map_err(|e| e.to_string())
        }
        other => Err(format!("Unknown command: {other} (run with --help for usage)")),
    }
}

fn main() -> ExitCode {
    match run_main() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("[agent-pulse] fatal: {err}");
            ExitCode::FAILURE
        }
    }
}
