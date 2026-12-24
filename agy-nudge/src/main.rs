//! Antigravity PreInvocation hook binary: agy-nudge.

mod cli;
mod config;
mod engine;
mod util;

use engine::{log_error, resolve_data_dir, run, HookPayload};
use std::io::{self, Read};
use util::{now_epoch, proc_env};

fn hook_main() -> i32 {
    let mut raw = String::with_capacity(4096);
    if io::stdin().read_to_string(&mut raw).is_err() {
        println!("{{}}");
        return 0;
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "{}" {
        println!("{{}}");
        return 0;
    }
    let payload: HookPayload = match serde_json::from_str(trimmed) {
        Ok(p) => p,
        Err(err) => {
            let (dd, _) = resolve_data_dir(&HookPayload::default(), &proc_env);
            log_error(dd.as_deref(), &format!("invalid payload JSON: {err}"));
            println!("{{}}");
            return 0;
        }
    };
    let (out, _) = run(&payload, now_epoch(), &proc_env, None, None);
    println!("{}", serde_json::to_string(&out).unwrap_or_else(|_| "{}".to_owned()));
    0
}

fn print_usage() {
    println!("usage: agy-nudge [status] [--json]");
}

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(first) = args.next() else {
        std::process::exit(hook_main());
    };
    let as_json = args.any(|a| a == "--json");
    let code = match first.as_str() {
        "status" | "--status" => cli::status_main(as_json),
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
