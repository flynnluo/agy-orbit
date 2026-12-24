//! Minimal zero-dependency Protobuf wire reader for Antigravity conversation DBs.

fn read_varint(buf: &[u8], offset: usize) -> Option<(u64, usize)> {
    let mut result = 0u64;
    let mut shift = 0u32;
    let mut i = offset;
    while i < buf.len() {
        let b = buf[i];
        i += 1;
        result |= u64::from(b & 0x7f) << shift;
        if b < 0x80 {
            return Some((result, i));
        }
        shift += 7;
        if shift > 63 {
            return None;
        }
    }
    None
}

fn skip_wire(buf: &[u8], offset: usize, wt: u64) -> Option<usize> {
    match wt {
        0 => {
            let mut i = offset;
            while i < buf.len() {
                let b = buf[i];
                i += 1;
                if b < 0x80 {
                    return Some(i);
                }
            }
            None
        }
        1 => (offset + 8 <= buf.len()).then_some(offset + 8),
        5 => (offset + 4 <= buf.len()).then_some(offset + 4),
        2 => {
            let (len, start) = read_varint(buf, offset)?;
            let end = start.checked_add(len as usize)?;
            (end <= buf.len()).then_some(end)
        }
        _ => None,
    }
}

fn each_field<'a, F>(buf: &'a [u8], mut cb: F)
where
    F: FnMut(u64, u64, &'a [u8], u64) -> bool,
{
    let mut i = 0;
    while i < buf.len() {
        let Some((tag, next)) = read_varint(buf, i) else {
            return;
        };
        i = next;
        let fn_num = tag >> 3;
        let wt = tag & 7;
        match wt {
            0 => {
                let Some((val, end)) = read_varint(buf, i) else {
                    return;
                };
                i = end;
                if !cb(fn_num, wt, &[], val) {
                    return;
                }
            }
            2 => {
                let Some((len, start)) = read_varint(buf, i) else {
                    return;
                };
                let Some(end) = start.checked_add(len as usize) else {
                    return;
                };
                if end > buf.len() {
                    return;
                }
                i = end;
                if !cb(fn_num, wt, &buf[start..end], len) {
                    return;
                }
            }
            _ => {
                let Some(end) = skip_wire(buf, i, wt) else {
                    return;
                };
                i = end;
            }
        }
    }
}

fn read_seconds_nanos_ms(buf: &[u8], is_timestamp: bool) -> Option<i64> {
    let mut seconds = 0i64;
    let mut nanos = 0i64;
    let mut saw = false;
    each_field(buf, |fn_num, wt, _, val| {
        if wt == 0 {
            if fn_num == 1 {
                seconds = val as i64;
                saw = true;
            } else if fn_num == 2 {
                nanos = val as i64;
                saw = true;
            }
        }
        true
    });
    if !saw {
        return None;
    }
    if is_timestamp && !(1_577_836_800..=4_102_444_800).contains(&seconds) {
        return None;
    }
    let ms = seconds as f64 * 1000.0 + nanos as f64 / 1e6;
    (ms.is_finite() && ms >= 0.0).then_some(ms.round() as i64)
}

#[derive(Debug, Clone)]
pub struct AgyGenMetadata {
    pub fresh_in: i64,
    pub cache_read: i64,
    pub out_thought: i64,
    pub out_visible: i64,
    pub ttft_ms: Option<i64>,
    pub stream_ms: Option<i64>,
    pub model_name: String,
    pub request_id: String,
    pub is_subagent: bool,
    pub subagent_type: String,
    pub last_step_index: Option<i64>,
}

pub fn parse_agy_gen_metadata(blob: &[u8]) -> Option<AgyGenMetadata> {
    let mut f1: Option<&[u8]> = None;
    each_field(blob, |fn_num, wt, bytes, _| {
        if fn_num == 1 && wt == 2 {
            f1 = Some(bytes);
            return false; // stop before giant f3 payload
        }
        true
    });
    let f1_buf = f1?;

    let mut saw_usage = false;
    let mut fresh_in = 0i64;
    let mut out_total = 0i64;
    let mut cache_read = 0i64;
    let mut out_thought = 0i64;
    let mut out_visible = 0i64;
    let mut ttft_ms = None;
    let mut stream_ms = None;
    let mut model_name = String::new();
    let mut model_enum = String::new();
    let mut request_id = String::new();
    let mut cascade_id = String::new();
    let mut parent_cascade_id = String::new();
    let mut subagent_type = String::new();
    let mut last_step_index = None;

    each_field(f1_buf, |fn_num, wt, bytes, _| {
        if wt != 2 {
            return true;
        }
        match fn_num {
            4 => {
                each_field(bytes, |ufn, uwt, _, n| {
                    if uwt == 0 {
                        let iv = n as i64;
                        if iv >= 0 {
                            match ufn {
                                2 => {
                                    fresh_in = iv;
                                    saw_usage = true;
                                }
                                3 => {
                                    out_total = iv;
                                    saw_usage = true;
                                }
                                5 => {
                                    cache_read = iv;
                                    saw_usage = true;
                                }
                                9 => {
                                    out_thought = iv;
                                    saw_usage = true;
                                }
                                10 => {
                                    out_visible = iv;
                                    saw_usage = true;
                                }
                                _ => {}
                            }
                        }
                    }
                    true
                });
            }
            11 => ttft_ms = read_seconds_nanos_ms(bytes, false),
            12 => stream_ms = read_seconds_nanos_ms(bytes, false),
            19 => model_name = String::from_utf8_lossy(bytes).into_owned(),
            20 => {
                let mut mk = String::new();
                let mut mv = String::new();
                each_field(bytes, |kfn, kwt, kb, _| {
                    if kwt == 2 {
                        let s = String::from_utf8_lossy(kb).into_owned();
                        if kfn == 1 {
                            mk = s;
                        } else if kfn == 2 {
                            mv = s;
                        }
                    }
                    true
                });
                match mk.as_str() {
                    "model_enum" => model_enum = mv,
                    "request_id" => request_id = mv,
                    "cascade_id" => cascade_id = mv,
                    "parent_cascade_id" => parent_cascade_id = mv,
                    "subagent_type" => subagent_type = mv,
                    "last_step_index" => {
                        if let Ok(parsed) = mv.parse::<i64>() {
                            if parsed >= 0 {
                                last_step_index = Some(parsed);
                            }
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        true
    });

    if !saw_usage {
        return None;
    }
    if out_thought == 0 && out_visible == 0 && out_total > 0 {
        out_visible = out_total;
    } else if out_total > out_thought + out_visible {
        out_visible = out_total - out_thought;
    }

    let final_model = if !model_name.is_empty() {
        model_name
    } else if !model_enum.is_empty() {
        model_enum
    } else {
        "unknown".to_owned()
    };

    Some(AgyGenMetadata {
        fresh_in,
        cache_read,
        out_thought,
        out_visible,
        ttft_ms,
        stream_ms,
        model_name: final_model,
        request_id,
        is_subagent: (!parent_cascade_id.is_empty() && parent_cascade_id != cascade_id)
            || !subagent_type.is_empty(),
        subagent_type,
        last_step_index,
    })
}

#[derive(Debug, Clone, Default)]
pub struct AgyStepTiming {
    pub start_ms: Option<i64>,
    pub first_token_ms: Option<i64>,
    pub completed_ms: Option<i64>,
}

pub fn parse_agy_step_metadata(blob: &[u8]) -> AgyStepTiming {
    let mut out = AgyStepTiming::default();
    each_field(blob, |fn_num, wt, bytes, _| {
        if wt == 2 && matches!(fn_num, 1 | 6 | 7) {
            if let Some(ts) = read_seconds_nanos_ms(bytes, true) {
                match fn_num {
                    1 => out.start_ms = Some(ts),
                    6 => out.first_token_ms = Some(ts),
                    7 => out.completed_ms = Some(ts),
                    _ => {}
                }
            }
        }
        true
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enc_varint(out: &mut Vec<u8>, mut v: u64) {
        loop {
            let mut b = (v & 0x7f) as u8;
            v >>= 7;
            if v != 0 {
                b |= 0x80;
            }
            out.push(b);
            if v == 0 {
                break;
            }
        }
    }

    fn enc_len(out: &mut Vec<u8>, field: u64, data: &[u8]) {
        enc_varint(out, (field << 3) | 2);
        enc_varint(out, data.len() as u64);
        out.extend_from_slice(data);
    }

    fn enc_num(out: &mut Vec<u8>, field: u64, val: u64) {
        enc_varint(out, field << 3);
        enc_varint(out, val);
    }

    fn enc_kv(out: &mut Vec<u8>, k: &str, v: &str) {
        let mut pair = Vec::new();
        enc_len(&mut pair, 1, k.as_bytes());
        enc_len(&mut pair, 2, v.as_bytes());
        enc_len(out, 20, &pair);
    }

    #[test]
    fn parses_gen_and_step_metadata_blobs() {
        let mut usage = Vec::new();
        enc_num(&mut usage, 2, 1200);
        enc_num(&mut usage, 3, 500);
        enc_num(&mut usage, 5, 3000);
        enc_num(&mut usage, 9, 120);

        let mut dur11 = Vec::new();
        enc_num(&mut dur11, 1, 1);
        enc_num(&mut dur11, 2, 250_000_000);
        let mut dur12 = Vec::new();
        enc_num(&mut dur12, 1, 3);

        let mut f1 = Vec::new();
        enc_len(&mut f1, 4, &usage);
        enc_len(&mut f1, 11, &dur11);
        enc_len(&mut f1, 12, &dur12);
        enc_len(&mut f1, 19, b"gemini-4-neon-high");
        enc_kv(&mut f1, "request_id", "req-abc");
        enc_kv(&mut f1, "cascade_id", "c1");
        enc_kv(&mut f1, "parent_cascade_id", "parent-0");
        enc_kv(&mut f1, "last_step_index", "7");

        let mut blob = Vec::new();
        enc_len(&mut blob, 1, &f1);
        enc_len(&mut blob, 3, &vec![0u8; 64]); // giant blob skipped

        let gm = parse_agy_gen_metadata(&blob).unwrap();
        assert_eq!(gm.fresh_in, 1200);
        assert_eq!(gm.cache_read, 3000);
        assert_eq!(gm.out_thought, 120);
        assert_eq!(gm.out_visible, 380);
        assert_eq!(gm.ttft_ms, Some(1250));
        assert_eq!(gm.stream_ms, Some(3000));
        assert_eq!(gm.model_name, "gemini-4-neon-high");
        assert_eq!(gm.request_id, "req-abc");
        assert!(gm.is_subagent);
        assert_eq!(gm.last_step_index, Some(7));

        let mut ts1 = Vec::new();
        enc_num(&mut ts1, 1, 1_760_000_000);
        let mut step_blob = Vec::new();
        enc_len(&mut step_blob, 1, &ts1);
        let st = parse_agy_step_metadata(&step_blob);
        assert_eq!(st.start_ms, Some(1_760_000_000_000));
    }
}
