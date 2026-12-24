//! Git porcelain v2 snapshot & diffing to capture shell/tool edits cleanly.

use crate::shared::run_cmd_with_timeout;
use crate::types::GitSummary;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::UNIX_EPOCH;

const GIT_TIMEOUT_MS: u64 = 5_000;
const GIT_MAX_BUFFER: usize = 1024 * 1024;
const MAX_STAT_FILES: usize = 200;
const MAX_DIFF_PATHS: usize = 50;
const MAX_DIFF_STAT_CHARS: usize = 2_000;

#[derive(Debug, Clone)]
pub struct GitSnapshot {
    pub repo_root: String,
    pub branch: Option<String>,
    pub head_commit: Option<String>,
    pub entries: BTreeMap<String, String>,
    pub stats: BTreeMap<String, String>,
    pub stat_truncated: bool,
}

fn run_git(cwd: &str, args: &[&str]) -> Result<String, String> {
    let mut cmd = Command::new("git");
    cmd.current_dir(cwd)
        .args(args)
        .env("GIT_OPTIONAL_LOCKS", "0");
    let out = run_cmd_with_timeout(cmd, GIT_TIMEOUT_MS, GIT_MAX_BUFFER)?;
    if !out.success {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_owned());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn normalize_xy(xy: &str) -> String {
    let mut chars = xy.chars();
    let x = chars.next().unwrap_or(' ');
    let y = chars.next().unwrap_or(' ');
    format!(
        "{}{}",
        if x == '.' { ' ' } else { x },
        if y == '.' { ' ' } else { y }
    )
}

pub fn parse_porcelain_v2_z(
    output: &str,
) -> (Option<String>, Option<String>, BTreeMap<String, String>) {
    let mut branch = None;
    let mut head_commit = None;
    let mut entries = BTreeMap::new();
    let tokens: Vec<&str> = output.split('\0').collect();
    let mut i = 0usize;
    while i < tokens.len() {
        let token = tokens[i];
        i += 1;
        if token.is_empty() {
            continue;
        }
        if let Some(oid) = token.strip_prefix("# branch.oid ") {
            let trimmed = oid.trim();
            if !trimmed.is_empty() && trimmed != "(initial)" {
                head_commit = Some(trimmed.chars().take(7).collect());
            }
            continue;
        }
        if let Some(head) = token.strip_prefix("# branch.head ") {
            let trimmed = head.trim();
            if !trimmed.is_empty() {
                branch = Some(if trimmed == "(detached)" {
                    "HEAD".to_owned()
                } else {
                    trimmed.to_owned()
                });
            }
            continue;
        }
        if token.starts_with("# ") {
            continue;
        }
        let kind = token.as_bytes()[0];
        if kind == b'?' && token.len() > 2 {
            entries.insert(token[2..].to_owned(), "??".to_owned());
            continue;
        }
        if matches!(kind, b'1' | b'2' | b'u') && token.len() >= 4 {
            let needed_spaces = match kind {
                b'1' => 8,
                b'2' => 9,
                _ => 10,
            };
            let mut spaces = 0usize;
            let mut path_start = None;
            for (j, b) in token.bytes().enumerate() {
                if b == b' ' {
                    spaces += 1;
                    if spaces == needed_spaces {
                        path_start = Some(j + 1);
                        break;
                    }
                }
            }
            if let Some(ps) = path_start {
                if ps < token.len() {
                    let status = normalize_xy(&token[2..4]);
                    entries.insert(token[ps..].to_owned(), status);
                    if kind == b'2' {
                        // Rename/copy carries extra NUL-separated original path.
                        i += 1;
                    }
                }
            }
        }
    }
    (branch, head_commit, entries)
}

fn file_fingerprint(repo_root: &str, rel_path: &str) -> String {
    let full = Path::new(repo_root).join(rel_path);
    match fs::symlink_metadata(&full) {
        Ok(meta) => {
            let mtime_ms = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_millis() as i64);
            format!("{}:{mtime_ms}", meta.len())
        }
        Err(_) => "missing".to_owned(),
    }
}

pub fn capture_git_snapshot(cwd: &str, known_repo_root: Option<&str>) -> Option<GitSnapshot> {
    let repo_root = match known_repo_root {
        Some(r) if !r.is_empty() => r.to_owned(),
        _ => {
            let root = run_git(cwd, &["rev-parse", "--show-toplevel"]).ok()?;
            let trimmed = root.trim().to_owned();
            if trimmed.is_empty() {
                return None;
            }
            trimmed
        }
    };
    let status_raw =
        run_git(&repo_root, &["status", "--porcelain=v2", "-z", "--branch", "-uall"]).ok()?;
    let (branch, head_commit, entries) = parse_porcelain_v2_z(&status_raw);
    let truncated = entries.len() > MAX_STAT_FILES;
    let mut stats = BTreeMap::new();
    for rel in entries.keys().take(MAX_STAT_FILES) {
        stats.insert(rel.clone(), file_fingerprint(&repo_root, rel));
    }
    Some(GitSnapshot {
        repo_root,
        branch,
        head_commit,
        entries,
        stats,
        stat_truncated: truncated,
    })
}

fn is_untracked_or_added(status: &str) -> bool {
    status == "??" || status.contains('A')
}

fn truncate_diff_stat(raw: &str) -> String {
    if raw.chars().count() <= MAX_DIFF_STAT_CHARS {
        return raw.to_owned();
    }
    let head: String = raw.chars().take(MAX_DIFF_STAT_CHARS).collect();
    format!("{head}\n... [diffStat truncated]")
}

pub fn diff_git_snapshots(before: Option<&GitSnapshot>, cwd: &str) -> GitSummary {
    let Some(before) = before else {
        return GitSummary {
            is_git_repo: false,
            repo_root: None,
            branch: None,
            head_commit: None,
            changed_files: Vec::new(),
            added_or_untracked: Vec::new(),
            diff_stat: None,
            warning: None,
        };
    };

    let Some(after) = capture_git_snapshot(cwd, Some(&before.repo_root)) else {
        return GitSummary {
            is_git_repo: true,
            repo_root: Some(before.repo_root.clone()),
            branch: before.branch.clone(),
            head_commit: before.head_commit.clone(),
            changed_files: Vec::new(),
            added_or_untracked: Vec::new(),
            diff_stat: None,
            warning: Some("Unable to read post-run git status.".to_owned()),
        };
    };

    let mut changed_set = BTreeSet::new();
    let mut added_set = BTreeSet::new();

    for (rel, status_after) in &after.entries {
        match before.entries.get(rel) {
            None => {
                changed_set.insert(rel.clone());
                if is_untracked_or_added(status_after) {
                    added_set.insert(rel.clone());
                }
            }
            Some(status_before) if status_before != status_after => {
                changed_set.insert(rel.clone());
                if is_untracked_or_added(status_after) && !is_untracked_or_added(status_before) {
                    added_set.insert(rel.clone());
                }
            }
            Some(_) => {
                if let Some(fp_before) = before.stats.get(rel) {
                    let fp_after = after
                        .stats
                        .get(rel)
                        .cloned()
                        .unwrap_or_else(|| file_fingerprint(&after.repo_root, rel));
                    if fp_before != &fp_after {
                        changed_set.insert(rel.clone());
                    }
                }
            }
        }
    }

    for rel in before.entries.keys() {
        if !after.entries.contains_key(rel) {
            changed_set.insert(rel.clone());
        }
    }

    let changed_files: Vec<String> = changed_set.into_iter().collect();
    let added_or_untracked: Vec<String> = added_set.into_iter().collect();
    let tracked_changed: Vec<&str> = changed_files
        .iter()
        .filter(|p| after.entries.get(*p).map(String::as_str) != Some("??"))
        .map(String::as_str)
        .collect();

    let mut warning = before.stat_truncated.then(|| {
        format!(
            "More than {MAX_STAT_FILES} pre-existing dirty files; edits to those beyond the cap may not be detected in gitSummary."
        )
    });

    let mut diff_stat = None;
    if !tracked_changed.is_empty() {
        let mut args_head = vec!["diff", "HEAD", "--stat", "--"];
        let mut args_plain = vec!["diff", "--stat", "--"];
        for p in tracked_changed.iter().take(MAX_DIFF_PATHS) {
            args_head.push(p);
            args_plain.push(p);
        }
        let raw = run_git(&after.repo_root, &args_head)
            .map(|s| s.trim().to_owned())
            .ok()
            .filter(|s| !s.is_empty())
            .or_else(|| {
                run_git(&after.repo_root, &args_plain)
                    .map(|s| s.trim().to_owned())
                    .ok()
                    .filter(|s| !s.is_empty())
            });
        if let Some(stat_text) = raw {
            let suffix = if tracked_changed.len() > MAX_DIFF_PATHS {
                format!(
                    "\n... ({} more changed files omitted)",
                    tracked_changed.len() - MAX_DIFF_PATHS
                )
            } else {
                String::new()
            };
            diff_stat = Some(truncate_diff_stat(&format!("{stat_text}{suffix}")));
        }
    }

    if let (Some(b), Some(a)) = (&before.head_commit, &after.head_commit) {
        if b != a {
            let note = format!("HEAD moved during run ({b} -> {a}).");
            warning = Some(match warning {
                Some(w) => format!("{w} {note}"),
                None => note,
            });
        }
    }

    GitSummary {
        is_git_repo: true,
        repo_root: Some(after.repo_root),
        branch: after.branch,
        head_commit: after.head_commit,
        changed_files,
        added_or_untracked,
        diff_stat,
        warning,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbit_agy::time::now_nanos;

    #[test]
    fn parses_porcelain_v2_z_entries() {
        let raw = concat!(
            "# branch.oid 1234567890abcdef\0",
            "# branch.head main\0",
            "1 .M N... 100644 100644 100644 aaaaaaa bbbbbbb src/main.rs\0",
            "2 R. N... 100644 100644 100644 aaaaaaa bbbbbbb R100 new.rs\0old.rs\0",
            "? untracked file.txt\0",
        );
        let (branch, oid, entries) = parse_porcelain_v2_z(raw);
        assert_eq!(branch.as_deref(), Some("main"));
        assert_eq!(oid.as_deref(), Some("1234567"));
        assert_eq!(entries.get("src/main.rs").map(String::as_str), Some(" M"));
        assert_eq!(entries.get("new.rs").map(String::as_str), Some("R "));
        assert!(!entries.contains_key("old.rs"));
        assert_eq!(entries.get("untracked file.txt").map(String::as_str), Some("??"));
    }

    #[test]
    fn detects_new_and_edited_files_in_temp_repo() {
        let dir = std::env::temp_dir().join(format!("pi-slice-git-{}-{}", std::process::id(), now_nanos()));
        fs::create_dir_all(&dir).unwrap();
        let dstr = dir.to_str().unwrap();
        assert!(run_git(dstr, &["init"]).is_ok());
        assert!(run_git(dstr, &["config", "user.email", "test@example.com"]).is_ok());
        assert!(run_git(dstr, &["config", "user.name", "Test"]).is_ok());
        fs::write(dir.join("a.txt"), "hello\n").unwrap();
        assert!(run_git(dstr, &["add", "a.txt"]).is_ok());
        assert!(run_git(dstr, &["commit", "-m", "init"]).is_ok());

        let before = capture_git_snapshot(dstr, None).unwrap();
        fs::write(dir.join("a.txt"), "hello world\n").unwrap();
        fs::write(dir.join("b.txt"), "new\n").unwrap();

        let summary = diff_git_snapshots(Some(&before), dstr);
        assert!(summary.is_git_repo);
        assert_eq!(summary.changed_files, vec!["a.txt", "b.txt"]);
        assert_eq!(summary.added_or_untracked, vec!["b.txt"]);
        assert!(summary.diff_stat.is_some());

        let _ = fs::remove_dir_all(&dir);
    }
}
