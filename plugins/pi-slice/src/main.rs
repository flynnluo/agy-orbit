//! Pi Slice binary: pure-Rust MCP stdio server managing local `pi --mode rpc` sessions.

mod formatters;
mod git;
mod manager;
mod mcp;
mod models;
mod protocol;
mod rpc_events;
mod rpc_session;
mod sessions;
mod shared;
mod types;

use manager::PiSessionManager;
use mcp::handle_request;
use orbit_mcp::serve_stdio;
use shared::APP_VERSION;
use std::process::ExitCode;
use std::sync::Arc;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "-h" || a == "--help" || a == "help") {
        println!("pi-slice v{APP_VERSION}");
        println!("Usage: pi-slice [mcp]");
        return ExitCode::SUCCESS;
    }
    let mgr = PiSessionManager::new();
    let mgr_handler = Arc::clone(&mgr);
    let res = serve_stdio(move |req, ctx| handle_request(&mgr_handler, req, ctx));
    mgr.shutdown_all();
    match res {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("pi-slice error: {err}");
            ExitCode::FAILURE
        }
    }
}
