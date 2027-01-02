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
    println!(
        "{}",
        serde_json::to_string(&out).unwrap_or_else(|_| "{}".to_owned())
    );
    0
}

fn print_usage(to_stderr: bool) {
    let msg = "usage: agy-nudge [status | prune | tail [N] [--nudges] [--cid <prefix>] | doctor] [--json]";
    if to_stderr {
        eprintln!("{msg}");
    } else {
        println!("{msg}");
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Subcmd {
    Status,
    Prune,
    Tail,
    Doctor,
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
    let mut cmd: Option<Subcmd> = None;
    let mut as_json = false;
    let mut nudges_only = false;
    let mut cid_filter: Option<String> = None;
    let mut tail_limit: Option<usize> = None;
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "status" | "--status" if cmd.is_none() => cmd = Some(Subcmd::Status),
            "prune" | "--prune" if cmd.is_none() => cmd = Some(Subcmd::Prune),
            "tail" | "--tail" if cmd.is_none() => cmd = Some(Subcmd::Tail),
            "doctor" | "--doctor" if cmd.is_none() => cmd = Some(Subcmd::Doctor),
            "--json" if !as_json => as_json = true,
            "--nudges" if cmd == Some(Subcmd::Tail) && !nudges_only => nudges_only = true,
            "--cid" if cmd == Some(Subcmd::Tail) && cid_filter.is_none() => {
                i += 1;
                let Some(val) = args.get(i).filter(|s| !s.is_empty()) else {
                    print_usage(true);
                    std::process::exit(2);
                };
                cid_filter = Some(val.clone());
            }
            s if cmd == Some(Subcmd::Tail) && tail_limit.is_none() => {
                let Ok(n) = s.parse::<usize>() else {
                    print_usage(true);
                    std::process::exit(2);
                };
                if n == 0 {
                    print_usage(true);
                    std::process::exit(2);
                }
                tail_limit = Some(n);
            }
            _ => {
                print_usage(true);
                std::process::exit(2);
            }
        }
        i += 1;
    }
    let code = match cmd {
        Some(Subcmd::Status) => cli::status_main(as_json),
        Some(Subcmd::Prune) => cli::prune_main(as_json),
        Some(Subcmd::Tail) => {
            cli::tail_main(tail_limit.unwrap_or(20), nudges_only, cid_filter.as_deref(), as_json)
        }
        Some(Subcmd::Doctor) => cli::doctor_main(as_json),
        None => {
            print_usage(true);
            2
        }
    };
    std::process::exit(code);
}
