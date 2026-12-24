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

fn print_usage(to_stderr: bool) {
    if to_stderr {
        eprintln!("usage: agy-nudge [status] [--json]");
    } else {
        println!("usage: agy-nudge [status] [--json]");
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        std::process::exit(hook_main());
    }
    if matches!(args[0].as_str(), "help" | "--help" | "-h") && args.len() == 1 {
        print_usage(false);
        std::process::exit(0);
    }
    let mut want_status = false;
    let mut as_json = false;
    for arg in &args {
        match arg.as_str() {
            "status" | "--status" if !want_status => want_status = true,
            "--json" if !as_json => as_json = true,
            _ => {
                print_usage(true);
                std::process::exit(2);
            }
        }
    }
    if !want_status {
        print_usage(true);
        std::process::exit(2);
    }
    std::process::exit(cli::status_main(as_json));
}
