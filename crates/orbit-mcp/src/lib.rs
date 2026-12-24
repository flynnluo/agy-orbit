//! Shared MCP stdio transport and MCP App metadata helpers for `agy-orbit` plugins.

pub mod app;
pub mod error;
pub mod event_log;
pub mod transport;

pub use app::{
    negotiate_protocol_version, tool_meta_app_only, tool_meta_with_ui, tool_result, Entrypoint,
    UiResourceSpec, MCP_APP_MIME, MCP_PROTOCOL_VERSION, SUPPORTED_PROTOCOL_VERSIONS,
};
pub use error::{
    RpcError, INTERNAL_ERROR, INVALID_PARAMS, INVALID_REQUEST, METHOD_NOT_FOUND, PARSE_ERROR,
};
pub use event_log::RingEventLog;
pub use transport::{
    serve_io, serve_stdio, CancelGuard, CancelToken, FramingMode, JsonRpcRequest, RequestContext,
    MAX_BUFFER_BYTES, MAX_CONTENT_LENGTH, MAX_HEADER_BYTES,
};
