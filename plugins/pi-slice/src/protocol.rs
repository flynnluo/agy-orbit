//! Pi RPC CLI flag building, bash guard, and image attachment validation.

use crate::models::{is_thinking_level, split_model_and_thinking};
use crate::types::{ImageAttachment, SessionMode};

pub const MAX_STDERR_BYTES: usize = 16 * 1024;
pub const MAX_ITEMS_IN_MEMORY: usize = 400;
pub const MAX_RECENT_RUNS: usize = 20;
pub const CMD_TIMEOUT_MS: u64 = 20_000;
pub const BASH_TIMEOUT_MS: u64 = 120_000;
pub const STATUS_GIT_THROTTLE_MS: i64 = 1_500;
pub const MAX_IMAGE_ATTACHMENTS: usize = 4;
pub const MAX_IMAGE_BASE64_BYTES: usize = 7 * 1024 * 1024;

pub fn assert_bash_allowed(mode: Option<SessionMode>) -> Result<(), String> {
    if mode == Some(SessionMode::Readonly) {
        return Err("Shell execution (!cmd) is disabled in readonly sessions.".to_owned());
    }
    Ok(())
}

pub fn sanitize_image_attachments(
    images: Option<&[ImageAttachment]>,
) -> Result<Option<Vec<ImageAttachment>>, String> {
    let Some(images) = images else {
        return Ok(None);
    };
    if images.is_empty() {
        return Ok(None);
    }
    if images.len() > MAX_IMAGE_ATTACHMENTS {
        return Err(format!(
            "Too many images ({}). Maximum is {MAX_IMAGE_ATTACHMENTS}.",
            images.len()
        ));
    }
    let mut out = Vec::with_capacity(images.len());
    for img in images {
        if !img.mime_type.starts_with("image/") {
            return Err(format!("Unsupported attachment MIME type: {}", img.mime_type));
        }
        if img.data.is_empty() || img.data.len() > MAX_IMAGE_BASE64_BYTES {
            return Err("Image attachment exceeds the 5 MiB limit.".to_owned());
        }
        out.push(img.clone());
    }
    Ok(Some(out))
}

pub fn validate_session_id(id: &str) -> bool {
    let b = id.as_bytes();
    if b.is_empty() || !b[0].is_ascii_alphanumeric() {
        return false;
    }
    if b.len() == 1 {
        return true;
    }
    if !b[b.len() - 1].is_ascii_alphanumeric() {
        return false;
    }
    b.iter()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
}

pub fn build_pi_start_args(
    requested_session_file: Option<&str>,
    session_id: Option<&str>,
    requested_model: Option<&str>,
    requested_thinking: Option<&str>,
    session_name: Option<&str>,
    mode: Option<SessionMode>,
    cwd: &str,
) -> Vec<String> {
    let mut args = vec!["--mode".to_owned(), "rpc".to_owned()];
    if let Some(file) = requested_session_file {
        args.push("--session".to_owned());
        args.push(file.to_owned());
    } else if let Some(sid) = session_id {
        if validate_session_id(sid) {
            args.push("--session-id".to_owned());
            args.push(sid.to_owned());
        }
    }

    let (model_spec, thinking_suffix) = split_model_and_thinking(requested_model);
    let effective_thinking = requested_thinking
        .map(str::to_owned)
        .or_else(|| thinking_suffix.map(|l| l.as_str().to_owned()));
    if let Some(m) = model_spec {
        args.push("--model".to_owned());
        args.push(m);
    }
    if let Some(t) = effective_thinking {
        if is_thinking_level(&t) {
            args.push("--thinking".to_owned());
            args.push(t.to_ascii_lowercase());
        }
    }
    if let Some(name) = session_name {
        args.push("--name".to_owned());
        args.push(name.to_owned());
    }
    match mode {
        Some(SessionMode::Readonly) => {
            args.extend([
                "--no-mcp".to_owned(),
                "--tools".to_owned(),
                "read,grep,find,ls".to_owned(),
                "--exclude-tools".to_owned(),
                "bash,powershell,edit,write".to_owned(),
                "--append-system-prompt".to_owned(),
                format!("Mode: READ-ONLY. Inspect the workspace at {cwd}. External MCP servers are disabled for read-only isolation. Do not modify files, run side-effecting commands, or bypass read-only tool limits. Report evidence-grounded findings concisely."),
            ]);
        }
        Some(SessionMode::Write) => {
            args.extend([
                "--append-system-prompt".to_owned(),
                format!("Mode: WRITE. Your target workspace is {cwd}. Keep edits scoped to this directory and avoid modifying unrelated paths outside it."),
            ]);
        }
        None => {}
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_readonly_and_write_start_args() {
        let ro = build_pi_start_args(
            None,
            Some("sess-1"),
            Some("anthropic/claude:high"),
            None,
            Some("Audit"),
            Some(SessionMode::Readonly),
            "/tmp/repo",
        );
        assert!(ro.contains(&"--no-mcp".to_owned()));
        assert!(ro.contains(&"read,grep,find,ls".to_owned()));
        assert!(ro.contains(&"anthropic/claude".to_owned()));
        assert!(ro.contains(&"high".to_owned()));
        assert!(ro.contains(&"Audit".to_owned()));

        let wr = build_pi_start_args(None, Some("../bad"), None, Some("low"), None, Some(SessionMode::Write), "/tmp/repo");
        assert!(!wr.contains(&"--session-id".to_owned()));
        assert!(wr.iter().any(|a| a.contains("Mode: WRITE")));
    }

    #[test]
    fn validates_bash_guard_and_images() {
        assert!(assert_bash_allowed(Some(SessionMode::Readonly)).is_err());
        assert!(assert_bash_allowed(Some(SessionMode::Write)).is_ok());
        assert!(sanitize_image_attachments(Some(&[ImageAttachment {
            data: "abc".to_owned(),
            mime_type: "text/plain".to_owned(),
        }]))
        .is_err());
        assert!(sanitize_image_attachments(Some(&[ImageAttachment {
            data: "abc".to_owned(),
            mime_type: "image/png".to_owned(),
        }]))
        .unwrap()
        .is_some());
    }
}
