//! Shared MCP stdio transport, request router, arg helpers, and MCP App metadata for `agy-orbit`.

pub mod app;
pub mod args;
pub mod error;
pub mod event_log;
pub mod router;
pub mod transport;

pub use app::{
    negotiate_protocol_version, tool_meta_app_only, tool_meta_with_ui, tool_result, Entrypoint,
    UiResourceSpec, MCP_APP_MIME, MCP_PROTOCOL_VERSION, SUPPORTED_PROTOCOL_VERSIONS,
};
pub use args::{
    check_allowed, opt_bool, opt_bool_or, opt_f64, opt_f64_or, tool_fail, tool_fail_plain, tool_ok,
    trim_opt,
};
pub use error::{
    RpcError, INTERNAL_ERROR, INVALID_PARAMS, INVALID_REQUEST, METHOD_NOT_FOUND, PARSE_ERROR,
};
pub use event_log::RingEventLog;
pub use router::{dispatch_mcp, ServerInfo};
pub use transport::{
    serve_io, serve_stdio, CancelGuard, CancelToken, FramingMode, JsonRpcRequest, RequestContext,
    MAX_BUFFER_BYTES, MAX_CONTENT_LENGTH, MAX_HEADER_BYTES,
};
