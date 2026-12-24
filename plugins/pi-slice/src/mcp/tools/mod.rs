//! Tool handlers for Pi Slice MCP server.

mod model_tools;
mod ui_tools;

use super::*;

pub(crate) fn handle_tool_call(
    mgr: &Arc<PiSessionManager>,
    name: &str,
    args: &Map<String, Value>,
    ctx: &RequestContext,
) -> Result<Value, RpcError> {
    if name.starts_with("ui_") {
        return ui_tools::handle(mgr, name, args, ctx);
    }
    model_tools::handle(mgr, name, args, ctx)
}
