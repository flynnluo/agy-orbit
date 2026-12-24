//! Antigravity PreInvocation hook binary: agy-nudge (agy-orbit).

mod cli;
mod config;
mod engine;

use engine::{log_error, resolve_data_dir, run, HookPayload};
use orbit_agy::paths::proc_env;
use orbit_agy::time;
use std::io::{self, Read};

fn hook_main() -> i32 {
    let mut raw = String::new();
    if io::stdin().read_to_string(&mut raw).is_err() || raw.trim().is_empty() {
        println!("{{}}");
        return 0;
    }
    let payload: HookPayload = match serde_json::from_str(&raw) {
        Ok(p) => p,
        Err(err) => {
            let (dd, _) = resolve_data_dir(&HookPayload::default(), &proc_env);
            log_error(dd.as_deref(), &format!("invalid payload JSON: {err}"));
            println!("{{}}");
            return 0;
        }
    };
    let (out, _) = run(&payload, time::now_epoch(), &proc_env, None, None);
    println!("{}", serde_json::to_string(&out).unwrap_or_else(|_| "{}".to_owned()));
    0
}

fn print_usage() {
    println!("usage: agy-nudge [status | audit] [--json]");
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        std::process::exit(hook_main());
    }

    let as_json = args.iter().any(|a| a == "--json");
    let code = match args[0].as_str() {
        "status" | "--status" => cli::status_main(as_json),
        "audit" | "--audit" => cli::audit_main(as_json),
        "help" | "--help" | "-h" => {
            print_usage();
            0
        }
        _ => {
            print_usage();
            2
        }
    };
    std::process::exit(code);
}
