//! Colab Slide binary: Rust RuntimeEngine + MCP stdio gateway with lazy Python `colab_cli` shim.

mod event_bus;
mod formatters;
mod mcp;
mod mcp_stdio;
mod notebook;
mod probe;
mod schedulers;
mod shim;
mod ssh;
mod store;
mod types;
mod util;

use mcp::{handle_request, GatewayState};
use crate::mcp_stdio::serve_stdio;
use std::process::ExitCode;
use std::sync::Arc;
use types::APP_VERSION;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "-h" || a == "--help" || a == "help") {
        println!("colab-slide v{APP_VERSION}");
        println!("Usage: colab-slide [mcp]");
        return ExitCode::SUCCESS;
    }
    let gateway = GatewayState::new();
    let gw_handler = Arc::clone(&gateway);
    let res = serve_stdio(move |req, ctx| handle_request(&gw_handler, req, ctx));
    gateway.shutdown();
    match res {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("colab-slide error: {err}");
            ExitCode::FAILURE
        }
    }
}
