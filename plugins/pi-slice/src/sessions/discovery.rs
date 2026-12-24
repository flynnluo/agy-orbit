//! Historical session directory discovery and metadata caching.

use super::*;

pub(super) struct ParsedBranch {
    pub(super) session_id: String,
    pub(super) cwd: String,
    pub(super) session_timestamp: i64,
    pub(super) active_branch: Vec<Value>,
    pub(super) usage_totals: UsageTotals,
}

pub(super) fn read_active_branch(file_path: &str, default_ts: i64, collect_usage: bool) -> Result<ParsedBranch, String> {
    let file = File::open(file_path).map_err(|e| format!("open failed: {e}"))?;
    let mut session_id = String::new();
    let mut cwd = String::new();
    let mut session_timestamp = default_ts;
    let mut entries: Vec<Value> = Vec::new();
    let mut by_id: HashMap<String, usize> = HashMap::new();
    let mut leaf_idx: Option<usize> = None;
    let mut usage_totals = UsageTotals::default();

    for line in BufReader::new(file).lines().map_while(Result::ok) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(rec) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        let Some(obj) = rec.as_object() else {
            continue;
        };
        match obj.get("type").and_then(Value::as_str) {
            Some("session") => {
                if let Some(id) = obj.get("id").and_then(Value::as_str) {
                    session_id = id.to_owned();
                }
                if let Some(c) = obj.get("cwd").and_then(Value::as_str) {
                    cwd = c.to_owned();
                }
                session_timestamp = parse_ts_ms(obj.get("timestamp"), session_timestamp);
            }
            Some("usage") => {
                if collect_usage {
                    add_usage_to_totals(&mut usage_totals, obj.get("usage"));
                }
            }
            _ => {
                let idx = entries.len();
                if let Some(id) = obj.get("id").and_then(Value::as_str) {
                    by_id.insert(id.to_owned(), idx);
                }
                entries.push(rec);
                leaf_idx = Some(idx);
            }
        }
    }

    let active_branch = match leaf_idx {
        Some(li)
            if entries[li].get("id").and_then(Value::as_str).is_some()
                && entries[li].as_object().is_some_and(|o| o.contains_key("parentId")) =>
        {
            let mut branch = Vec::new();
            let mut seen = HashSet::new();
            let mut cur = Some(li);
            while let Some(idx) = cur {
                let rec = &entries[idx];
                let id = rec.get("id").and_then(Value::as_str).unwrap_or("");
                if !id.is_empty() && !seen.insert(id.to_owned()) {
                    break;
                }
                branch.push(rec.clone());
                let pid = rec.get("parentId").and_then(Value::as_str);
                cur = pid.and_then(|p| by_id.get(p).copied());
            }
            branch.reverse();
            branch
        }
        _ => entries,
    };

    Ok(ParsedBranch {
        session_id,
        cwd,
        session_timestamp,
        active_branch,
        usage_totals,
    })
}

pub(super) fn infer_session_id(file_path: &str) -> String {
    if let Some(idx) = file_path.rfind('_') {
        if let Some(stem) = file_path[idx + 1..].strip_suffix(".jsonl") {
            if !stem.is_empty() && !stem.contains('/') {
                return stem.to_owned();
            }
        }
    }
    file_path.to_owned()
}

fn scan_session_meta(file_path: &str, mtime_ms: i64, size: u64) -> Option<HistoricalSessionInfo> {
    if let Ok(mut g) = caches().lock() {
        if let Some(hit) = g.meta.get(file_path) {
            if hit.mtime_ms == mtime_ms && hit.size == size {
                let info = hit.info.clone();
                g.meta_order.retain(|k| k != file_path);
                g.meta_order.push_back(file_path.to_owned());
                return Some(info);
            }
        }
    }

    let parsed = read_active_branch(file_path, mtime_ms, false).ok()?;
    let mut session_id = parsed.session_id;
    let mut session_name = None;
    let mut model = None;
    let mut thinking_level = None;
    let mut first_user = String::new();
    let mut message_count = 0u64;

    for rec in &parsed.active_branch {
        let Some(obj) = rec.as_object() else {
            continue;
        };
        match obj.get("type").and_then(Value::as_str) {
            Some("session_info") => {
                session_name = obj
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
            }
            Some("model_change") => {
                if let (Some(p), Some(m)) = (
                    obj.get("provider").and_then(Value::as_str),
                    obj.get("modelId").and_then(Value::as_str),
                ) {
                    model = Some(format!("{p}/{m}"));
                }
            }
            Some("thinking_level_change") => {
                if let Some(lvl) = obj.get("thinkingLevel").and_then(Value::as_str) {
                    thinking_level = Some(lvl.to_owned());
                }
            }
            Some("message") => {
                let Some(msg) = obj.get("message").and_then(Value::as_object) else {
                    continue;
                };
                match msg.get("role").and_then(Value::as_str) {
                    Some("user") => {
                        message_count += 1;
                        if first_user.is_empty() {
                            let text = extract_text_from_content(msg.get("content"));
                            let clean: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
                            if !clean.is_empty() {
                                first_user = clean.chars().take(120).collect();
                            }
                        }
                    }
                    Some("assistant") => {
                        message_count += 1;
                        if model.is_none() {
                            if let (Some(p), Some(m)) = (
                                msg.get("provider").and_then(Value::as_str),
                                msg.get("model").and_then(Value::as_str),
                            ) {
                                model = Some(format!("{p}/{m}"));
                            }
                        }
                        if thinking_level.is_none() {
                            if let Some(lvl) = msg.get("thinkingLevel").and_then(Value::as_str) {
                                thinking_level = Some(lvl.to_owned());
                            }
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    if session_id.is_empty() {
        session_id = infer_session_id(file_path);
    }
    let title = session_name
        .clone()
        .or_else(|| (!first_user.is_empty()).then_some(first_user))
        .unwrap_or_else(|| session_id.chars().take(16).collect());

    let info = HistoricalSessionInfo {
        file_path: file_path.to_owned(),
        session_id,
        cwd: parsed.cwd,
        timestamp: parsed.session_timestamp,
        mtime_ms,
        size,
        session_name,
        title,
        model,
        thinking_level,
        message_count,
        active_session_key: None,
    };

    if let Ok(mut g) = caches().lock() {
        let SessionCaches { meta, meta_order, .. } = &mut *g;
        bounded_insert(
            meta,
            meta_order,
            file_path.to_owned(),
            CachedMeta { mtime_ms, size, info: info.clone() },
            MAX_META_CACHE_ENTRIES,
        );
    }
    Some(info)
}

pub(super) fn file_mtime_size(path: &Path) -> Option<(i64, u64)> {
    let m = fs::metadata(path).ok()?;
    let mtime_ms = m
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as i64);
    Some((mtime_ms, m.len()))
}

pub fn list_historical_sessions(
    limit: usize,
    active_by_file: &HashMap<String, String>,
) -> Vec<HistoricalSessionInfo> {
    let root = get_sessions_root();
    let Ok(rd) = fs::read_dir(&root) else {
        return Vec::new();
    };
    let mut candidates: Vec<(String, i64, u64)> = Vec::new();

    for ent in rd.flatten() {
        let name = ent.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let path = ent.path();
        let Ok(meta) = fs::metadata(&path) else {
            continue;
        };
        let mtime_ms = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_millis() as i64);
        if meta.is_file() && name.ends_with(".jsonl") {
            candidates.push((path.to_string_lossy().into_owned(), mtime_ms, meta.len()));
            continue;
        }
        if !meta.is_dir() {
            continue;
        }
        let dir_key = path.to_string_lossy().into_owned();
        let files = {
            let cached = caches().lock().ok().and_then(|mut g| {
                if let Some(hit) = g.dirs.get(&dir_key) {
                    if hit.mtime_ms == mtime_ms {
                        let fs = hit.files.clone();
                        g.dirs_order.retain(|k| k != &dir_key);
                        g.dirs_order.push_back(dir_key.clone());
                        return Some(fs);
                    }
                }
                None
            });
            match cached {
                Some(fs) => fs,
                None => {
                    let Ok(sub_rd) = fs::read_dir(&path) else {
                        continue;
                    };
                    let list: Vec<String> = sub_rd
                        .flatten()
                        .map(|e| e.file_name().to_string_lossy().into_owned())
                        .filter(|f| !f.starts_with('.') && f.ends_with(".jsonl"))
                        .collect();
                    if let Ok(mut g) = caches().lock() {
                        let SessionCaches { dirs, dirs_order, .. } = &mut *g;
                        bounded_insert(
                            dirs,
                            dirs_order,
                            dir_key.clone(),
                            CachedDirList { mtime_ms, files: list.clone() },
                            MAX_DIR_CACHE_ENTRIES,
                        );
                    }
                    list
                }
            }
        };
        for f in files {
            let full = path.join(f);
            if let Some((fm, fs_sz)) = file_mtime_size(&full) {
                if full.is_file() {
                    candidates.push((full.to_string_lossy().into_owned(), fm, fs_sz));
                }
            }
        }
    }

    candidates.sort_by(|a, b| b.1.cmp(&a.1));
    let cap = limit.clamp(1, 200);
    let mut out = Vec::new();
    for (fp, mtime_ms, size) in candidates.into_iter().take(cap) {
        if let Some(mut info) = scan_session_meta(&fp, mtime_ms, size) {
            info.active_session_key = active_by_file.get(&info.file_path).cloned();
            out.push(info);
        }
    }
    out
}

