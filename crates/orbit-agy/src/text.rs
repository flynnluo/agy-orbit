//! Zero-dependency text truncation, safe slugging, and secret redaction.

pub fn truncate_chars(text: &str, limit: usize) -> (String, bool) {
    let char_count = text.chars().count();
    if char_count <= limit {
        return (text.to_owned(), false);
    }
    let head: String = text.chars().take(limit).collect();
    let dropped = char_count - limit;
    (format!("{head}\n... [truncated {dropped} chars]"), true)
}

pub fn cap_head_tail<F: FnOnce(usize) -> String>(
    text: &str,
    max_chars: usize,
    head_chars: usize,
    tail_chars: usize,
    marker: F,
) -> String {
    let char_count = text.chars().count();
    if char_count <= max_chars {
        return text.to_owned();
    }
    let dropped = char_count.saturating_sub(head_chars + tail_chars);
    let head: String = text.chars().take(head_chars).collect();
    let tail: String = text.chars().skip(head_chars + dropped).collect();
    format!("{head}{}{tail}", marker(dropped))
}

pub fn safe_slug(raw: &str, fallback: &str, max_len: usize) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() || ch == '.' || ch == '_' || ch == '-' {
            out.push(ch);
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    let trimmed = out.trim_matches(|c| c == '-' || c == '.' || c == '_');
    let base = if trimmed.is_empty() { fallback } else { trimmed };
    base.chars().take(max_len).collect()
}

const SECRET_KEYS: &[&str] = &[
    "access_token",
    "refresh_token",
    "client_secret",
    "authorization",
    "cookie",
    "token",
];

fn is_token_ident_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn is_secret_val_char(b: u8) -> bool {
    !matches!(b, b'"' | b'\'' | b' ' | b'\t' | b'&' | b',' | b'\r' | b'\n')
}

fn is_google_token_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-')
}

fn match_secret_key(lower: &[u8], pos: usize) -> Option<usize> {
    if pos > 0 && is_token_ident_char(lower[pos - 1]) {
        return None;
    }
    for &key in SECRET_KEYS {
        let kb = key.as_bytes();
        if lower.len() >= pos + kb.len() && &lower[pos..pos + kb.len()] == kb {
            return Some(kb.len());
        }
    }
    None
}

fn redact_kv_secrets(text: &str) -> String {
    let bytes = text.as_bytes();
    let lower: Vec<u8> = bytes.iter().map(u8::to_ascii_lowercase).collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    let mut copied = 0usize;

    while i < bytes.len() {
        if let Some(klen) = match_secret_key(&lower, i) {
            let mut j = i + klen;
            if matches!(bytes.get(j), Some(b'"' | b'\'')) {
                j += 1;
            }
            while j < bytes.len() && matches!(bytes[j], b' ' | b'\t') {
                j += 1;
            }
            if matches!(bytes.get(j), Some(b':' | b'=')) {
                j += 1;
                while j < bytes.len() && matches!(bytes[j], b' ' | b'\t') {
                    j += 1;
                }
                if matches!(bytes.get(j), Some(b'"' | b'\'')) {
                    j += 1;
                }
                let val_start = j;
                // Optional "bearer " prefix
                if lower.len() >= j + 7 && &lower[j..j + 7] == b"bearer " {
                    j += 7;
                    while j < bytes.len() && bytes[j] == b' ' {
                        j += 1;
                    }
                }
                let token_start = j;
                while j < bytes.len() && is_secret_val_char(bytes[j]) {
                    j += 1;
                }
                if j - token_start >= 6 {
                    out.push_str(&text[copied..val_start]);
                    out.push_str("REDACTED");
                    copied = j;
                    i = j;
                    continue;
                }
            }
        }
        i += 1;
    }
    out.push_str(&text[copied..]);
    out
}

fn redact_google_tokens(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    let mut copied = 0usize;

    while i < bytes.len() {
        let matched_prefix = if bytes[i..].starts_with(b"ya29.") {
            Some(5usize)
        } else if bytes[i..].starts_with(b"1//") {
            Some(3usize)
        } else {
            None
        };
        if let Some(plen) = matched_prefix {
            let boundary_ok = i == 0 || !is_token_ident_char(bytes[i - 1]);
            if boundary_ok {
                let mut j = i + plen;
                while j < bytes.len() && is_google_token_char(bytes[j]) {
                    j += 1;
                }
                if j - (i + plen) >= 10 {
                    out.push_str(&text[copied..i]);
                    out.push_str("REDACTED");
                    copied = j;
                    i = j;
                    continue;
                }
            }
        }
        i += 1;
    }
    out.push_str(&text[copied..]);
    out
}

pub fn redact_secrets(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    redact_google_tokens(&redact_kv_secrets(text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slug_and_truncation_work() {
        assert_eq!(safe_slug("  My GPU / Run #1  ", "session", 40), "My-GPU-Run-1");
        assert_eq!(safe_slug("...", "fallback", 10), "fallback");
        let (t, cut) = truncate_chars("abcdef", 3);
        assert!(cut);
        assert!(t.starts_with("abc") && t.contains("truncated 3 chars"));
        assert_eq!(truncate_chars("abc", 3), ("abc".to_owned(), false));
        let capped = cap_head_tail("0123456789", 6, 2, 2, |n| format!("<{n}>"));
        assert_eq!(capped, "01<6>89");
    }

    #[test]
    fn redacts_tokens_and_google_oauth_strings() {
        let raw = "access_token=abcdef123456 Authorization: Bearer xyz987654321 ya29.a0AfH6SMCxyz123456 1//0gAbCdEfGhIjKlMn";
        let clean = redact_secrets(raw);
        assert!(!clean.contains("abcdef123456"));
        assert!(!clean.contains("xyz987654321"));
        assert!(!clean.contains("ya29.a0AfH6SMCxyz123456"));
        assert!(!clean.contains("1//0gAbCdEfGhIjKlMn"));
        assert_eq!(clean.matches("REDACTED").count(), 4);
        assert_eq!(redact_secrets("token=short"), "token=short");
        assert_eq!(redact_secrets("{\"client_secret\":\"topsecretvalue\"}"), "{\"client_secret\":\"REDACTED\"}");
    }
}
