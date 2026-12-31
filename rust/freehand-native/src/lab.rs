//! Explicit writable session storage. Bound text mode uses a separate marker
//! and never accesses the credential store; the actor owns its transport.
use crate::sessions::{Sessions, valid_id};
use cap_fs_ext::{DirExt, FollowSymlinks, OpenOptionsFollowExt};
use cap_std::{
    ambient_authority,
    fs::{Dir, DirBuilder, OpenOptions},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, VecDeque},
    fs::File,
    io::{self, Read, Seek, SeekFrom, Write},
    path::Path,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::sync::{broadcast, watch};
const MARKER: &str = "freehand-native-lab-v1";
const BOUND_MARKER: &str = "native-bound-session.json";
const MAX: u64 = 32_000_000;
const MAX_TEXT: usize = 128_000;
const MAX_AGENT_TEXT: usize = 100_000;
const PENDING: &str = "native-turn.pending.json";
const JOURNAL: &str = "journal.jsonl";

fn invalid(m: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, m)
}
fn now() -> f64 {
    let t = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64();
    (t * 1000.0).round() / 1000.0
}
fn sha(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn private_options() -> OpenOptions {
    let mut opts = OpenOptions::new();
    opts.follow(FollowSymlinks::No);
    #[cfg(unix)]
    {
        use cap_std::fs::OpenOptionsExt;
        opts.mode(0o600)
            .custom_flags(rustix::fs::OFlags::NONBLOCK.bits() as i32);
    }
    opts
}
fn dir_sync(d: &Dir) -> io::Result<()> {
    #[cfg(unix)]
    {
        d.open(".")?.sync_all()?;
    }
    #[cfg(not(unix))]
    {
        let _ = d;
    }
    Ok(())
}
pub(crate) fn private_dir(d: &Dir, name: &str) -> io::Result<()> {
    let mut builder = DirBuilder::new();
    #[cfg(unix)]
    {
        use cap_std::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    d.create_dir_with(name, &builder)
}
fn atomic(d: &Dir, name: &str, raw: &[u8]) -> io::Result<()> {
    if raw.len() as u64 > MAX {
        return Err(invalid("lab file limit exceeded"));
    }
    let temp = format!(".native-{}.tmp", crate::token()?);
    let mut opts = private_options();
    opts.write(true).create_new(true);
    let mut f = d.open_with(&temp, &opts)?;
    let result = (|| {
        f.write_all(raw)?;
        f.sync_all()?;
        drop(f);
        d.rename(&temp, d, name)?;
        dir_sync(d)
    })();
    if result.is_err() {
        let _ = d.remove_file(&temp);
    }
    result
}
fn json_bytes(v: &Value) -> io::Result<Vec<u8>> {
    let mut raw = serde_json::to_vec_pretty(v).map_err(io::Error::other)?;
    raw.push(b'\n');
    Ok(raw)
}
pub(crate) fn write_json(d: &Dir, name: &str, v: &Value) -> io::Result<()> {
    atomic(d, name, &json_bytes(v)?)
}
fn bound_affinity() -> io::Result<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(io::Error::other)?;
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}
fn read(d: &Dir, name: &str) -> io::Result<Vec<u8>> {
    if !d.symlink_metadata(name)?.is_file() {
        return Err(invalid("not a regular lab file"));
    }
    let mut opts = private_options();
    opts.read(true);
    let f = d.open_with(name, &opts)?;
    let m = f.metadata()?;
    if !m.is_file() || m.len() > MAX {
        return Err(invalid("invalid lab file"));
    }
    #[cfg(unix)]
    {
        use cap_std::fs::MetadataExt;
        let parent = d.dir_metadata()?;
        if m.nlink() != 1
            || m.dev() != parent.dev()
            || m.uid() != rustix::process::getuid().as_raw()
            || m.mode() & 0o022 != 0
        {
            return Err(invalid("lab file is not an owned, unaliased file"));
        }
    }
    let mut bytes = Vec::new();
    f.take(MAX + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX {
        return Err(invalid("lab file limit exceeded"));
    }
    Ok(bytes)
}
pub(crate) fn fetch(d: &Dir, name: &str) -> io::Result<Value> {
    serde_json::from_slice(&read(d, name)?).map_err(io::Error::other)
}
// Explicit unlock on drop prevents a just-forked unrelated child from
// momentarily keeping an inherited open-file-description lock until exec.
struct OwnedLock(File);
impl Drop for OwnedLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}
fn lock(d: &Dir, name: &str) -> io::Result<OwnedLock> {
    let mut opts = private_options();
    opts.read(true).write(true).create(true);
    let file = d.open_with(name, &opts)?.into_std();
    if !file.metadata()?.is_file() {
        return Err(invalid("not a regular lock file"));
    }
    match file.try_lock() {
        Ok(()) => Ok(OwnedLock(file)),
        Err(std::fs::TryLockError::WouldBlock) => Err(io::Error::new(
            io::ErrorKind::WouldBlock,
            "Another process is using this lab/session",
        )),
        Err(std::fs::TryLockError::Error(e)) => Err(e),
    }
}
fn session_lock(d: &Dir) -> io::Result<OwnedLock> {
    let s = d.open_dir_nofollow(".state")?;
    lock(&s, "session.lock")
}
fn recover(d: &Dir) -> io::Result<()> {
    let state = d.open_dir_nofollow(".state")?;
    let pending = match fetch(&state, PENDING) {
        Ok(v) => v,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    apply(d, &pending)?;
    state.remove_file(PENDING)?;
    dir_sync(&state)
}
fn validated_redo<'a>(log: &Dir, pending: &'a Value) -> io::Result<(&'a [u8], usize)> {
    let base = pending["base_len"]
        .as_u64()
        .ok_or_else(|| invalid("invalid redo length"))? as usize;
    let suffix = pending["suffix"]
        .as_str()
        .ok_or_else(|| invalid("invalid redo suffix"))?
        .as_bytes();
    let raw = read(log, JOURNAL)?;
    if base > raw.len()
        || base
            .checked_add(suffix.len())
            .is_none_or(|n| n as u64 > MAX)
        || base > 0 && raw[base - 1] != b'\n'
        || pending["base_sha"].as_str() != Some(&sha(&raw[..base]))
        || !suffix.starts_with(&raw[base..])
        || !suffix.ends_with(b"\n")
    {
        return Err(invalid(
            "journal changed outside native transaction; refusing recovery",
        ));
    }
    Ok((suffix, raw.len() - base))
}
fn append_redo(log: &Dir, pending: &Value) -> io::Result<()> {
    let (suffix, already) = validated_redo(log, pending)?;
    let mut opts = private_options();
    opts.read(true).write(true);
    let mut f = log.open_with(JOURNAL, &opts)?;
    if !f.metadata()?.is_file() {
        return Err(invalid("invalid journal"));
    }
    f.seek(SeekFrom::End(0))?;
    f.write_all(&suffix[already..])?;
    f.sync_all()
}
fn apply(d: &Dir, pending: &Value) -> io::Result<()> {
    for key in ["messages", "transcript", "meta"] {
        if pending.get(key).is_none() {
            return Err(invalid("invalid native transaction"));
        }
    }
    let state = d.open_dir_nofollow(".state")?;
    let log = d.open_dir_nofollow("log")?;
    let transcript = json_bytes(&pending["transcript"])?;
    if pending["meta"]["transcript_sha"].as_str() != Some(&sha(&transcript)) {
        return Err(invalid("redo transcript hash mismatch"));
    }
    if let Some(pictures) = pending.get("pictures") {
        validated_redo(&log, pending)?;
        let pics = pictures
            .as_array()
            .filter(|a| a.len() <= 4)
            .ok_or_else(|| invalid("Invalid pending pictures"))?;
        let images = d.open_dir_nofollow("images")?;
        let mut size = 0;
        let mut checked = Vec::new();
        for p in pics {
            let (name, bytes) = crate::pictures::redo_item(p)?;
            size += bytes.len();
            if size > crate::pictures::MAX_TOTAL || checked.iter().any(|(n, _)| n == &name) {
                return Err(invalid("Invalid pending picture batch"));
            }
            checked.push((name, bytes));
        }
        let mut new_files = Vec::new();
        for (name, bytes) in checked {
            match images.symlink_metadata(&name) {
                Ok(m) => {
                    #[cfg(unix)]
                    {
                        use cap_std::fs::MetadataExt;
                        if m.nlink() != 1 {
                            return Err(invalid("Unsafe existing attachment"));
                        }
                    }
                    if !m.is_file() || read(&images, &name)? != bytes {
                        return Err(invalid("Existing image differs from durable attachment"));
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => new_files.push((name, bytes)),
                Err(e) => return Err(e),
            }
        }
        for (name, bytes) in new_files {
            atomic(&images, &name, &bytes)?;
        }
    }
    if let Some(digest) = pending["meta"].get("journal_sha") {
        let (suffix, _) = validated_redo(&log, pending)?;
        let raw = read(&log, JOURNAL)?;
        let base = pending["base_len"]
            .as_u64()
            .ok_or_else(|| invalid("invalid redo length"))? as usize;
        let mut hash = Sha256::new();
        hash.update(&raw[..base]);
        hash.update(suffix);
        if *digest != format!("{:x}", hash.finalize()) {
            return Err(invalid("redo journal hash mismatch"));
        }
    }
    append_redo(&log, pending)?;
    write_json(d, "messages.json", &pending["messages"])?;
    atomic(d, "transcript.json", &transcript)?;
    atomic(&state, "transcript.last_good.json", &transcript)?;
    if let Some(steering) = pending.get("steering") {
        crate::steering::SteeringInbox::restore(steering).map_err(io::Error::other)?;
        write_json(&state, "native-steering.json", steering)?;
    }
    write_json(&state, "meta.json", &pending["meta"])?;
    Ok(())
}
fn prepare_turn(
    d: &Dir,
    message: &str,
    reply: Option<&Value>,
) -> io::Result<(Value, String, usize, f64)> {
    prepare_turn_pictures(d, message, reply, &[])
}
fn prepare_turn_pictures(
    d: &Dir,
    message: &str,
    reply: Option<&Value>,
    pictures: &[crate::pictures::Picture],
) -> io::Result<(Value, String, usize, f64)> {
    let state = d.open_dir_nofollow(".state")?;
    let log = d.open_dir_nofollow("log")?;
    let mut meta = fetch(&state, "meta.json")?;
    let raw = match read(d, "transcript.json") {
        Ok(v) => v,
        Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(e),
    };
    let mut transcript: Value = match serde_json::from_slice::<Value>(&raw) {
        Ok(v) if v["items"].is_array() && meta["transcript_sha"].as_str() == Some(&sha(&raw)) => v,
        _ => {
            let good = read(&state, "transcript.last_good.json")?;
            if meta["transcript_sha"].as_str() != Some(&sha(&good)) {
                return Err(invalid("no matching last-good transcript"));
            }
            // An invalid or externally edited transcript is not silently adopted.
            if serde_json::from_slice::<Value>(&raw).is_ok() {
                return Err(invalid(
                    "external transcript edit not supported in native lab",
                ));
            }
            serde_json::from_slice(&good).map_err(io::Error::other)?
        }
    };
    let mut messages = fetch(d, "messages.json")?;
    let messages_array = messages
        .as_array_mut()
        .ok_or_else(|| invalid("invalid messages"))?;
    let items = transcript["items"]
        .as_array_mut()
        .ok_or_else(|| invalid("invalid transcript"))?;
    let index = messages_array.len();
    let turn = meta["turn"]
        .as_u64()
        .ok_or_else(|| invalid("invalid turn"))?
        .checked_add(1)
        .ok_or_else(|| invalid("turn overflow"))?;
    let at = now();
    let answer = reply.map_or_else(
        || Ok(format!("Offline fixture response: {message}")),
        |r| {
            r["digest"]["text"]
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| invalid("Mock provider reply has no text"))
        },
    )?;
    messages_array.push(json!({"text":message.chars().take(4000).collect::<String>(),"items":items.len(),"time":at,"commit":null}));
    if pictures.is_empty() {
        items.push(json!({"role":"user","content":message}));
    } else {
        let mut content = vec![json!({"type":"input_text","text":message})];
        for pic in pictures {
            content.push(json!({"type":"input_image","image_url":format!("data:{};base64,{}",pic.mime,pic.base64()),"detail":"auto"}));
        }
        items.push(json!({"role":"user","content":content}));
    }
    if let Some(r) = reply {
        let kept = r["digest"]["kept"]
            .as_array()
            .ok_or_else(|| invalid("Invalid digest"))?;
        items.extend(kept.iter().cloned());
        meta["fixture_usage"] = r["response"]["usage"].clone();
    } else {
        items.push(json!({"role":"assistant","content":answer}));
    }
    meta["turn"] = json!(turn);
    meta["status"] = json!("replied");
    meta["model_calls"] = json!(0); // synthetic replies are never billable calls
    let prev = meta["native_event_seq"].as_u64().unwrap_or(
        (turn - 1)
            .checked_mul(4)
            .ok_or_else(|| invalid("sequence overflow"))?,
    );
    meta["native_event_seq"] = json!(
        prev.checked_add(4)
            .ok_or_else(|| invalid("sequence overflow"))?
    );
    meta["transcript_sha"] = json!(sha(&json_bytes(&transcript)?));
    meta["transcript_edit_pending"] = json!(false);
    let bytes = read(&log, JOURNAL)?;
    let complete = session_history_rs::port::journal_prefix(bytes.clone())
        .map_err(|_| invalid("invalid journal"))?;
    if complete != bytes {
        return Err(invalid(
            "uncommitted trailing journal record; recovery refused",
        ));
    }
    let numbered = if pictures.is_empty() {
        Vec::new()
    } else {
        let mut count = 0usize;
        for line in bytes.split(|&b| b == b'\n').filter(|l| !l.is_empty()) {
            let ev: Value = serde_json::from_slice(line).map_err(io::Error::other)?;
            if ev["kind"] == "user" {
                count = count
                    .checked_add(ev["images"].as_u64().unwrap_or(0) as usize)
                    .ok_or_else(|| invalid("Image count overflow"))?;
            }
        }
        crate::pictures::numbered(d, count, pictures)?
    };
    let names = numbered
        .iter()
        .map(|p| p["name"].clone())
        .collect::<Vec<_>>();
    let mut user =
        json!({"ts":at,"turn":turn,"kind":"user","text":message,"images":pictures.len()});
    if !pictures.is_empty() {
        user["pictures"] = json!(names);
    }
    let events = [
        user,
        json!({"ts":at,"turn":turn,"kind":"assistant","text":answer}),
        json!({"ts":at,"turn":turn,"kind":"turn_end","status":"replied","summary":""}),
    ];
    let suffix = events.iter().map(|e| format!("{e}\n")).collect::<String>();
    let mut redo = json!({"base_len":bytes.len(),"base_sha":sha(&bytes),"suffix":suffix,"messages":messages,"transcript":transcript,"meta":meta});
    if !numbered.is_empty() {
        redo["pictures"] = json!(numbered);
    }
    Ok((redo, answer, index, at))
}

fn agent_revision(d: &Dir) -> io::Result<String> {
    let state = d.open_dir_nofollow(".state")?;
    let log = d.open_dir_nofollow("log")?;
    Ok([
        sha(&read(d, "transcript.json")?),
        sha(&read(d, "messages.json")?),
        sha(&read(&state, "meta.json")?),
        sha(&read(&log, JOURNAL)?),
    ]
    .join(":"))
}
fn agent_summary(outcome: &Value) -> String {
    match outcome["status"].as_str().unwrap_or("error") {
        "replied" => String::new(),
        "stopped_refusal" => {
            "The fixture model declined the turn; rejected output was not kept or run.".into()
        }
        "interrupted" => "Stopped; only completed fixture rounds were kept.".into(),
        "stopped_max_turns" => "Fixture round limit reached.".into(),
        "stopped_limit" => "Fixture resource limit reached.".into(),
        "error_empty" => "No assistant text or tool calls after three replies.".into(),
        _ => outcome["failure"]["message"]
            .as_str()
            .unwrap_or("Fixture agent failed.")
            .chars()
            .take(600)
            .collect(),
    }
}
#[cfg(test)]
fn prepare_agent_turn(
    d: &Dir,
    message: &str,
    outcome: &Value,
) -> io::Result<(Value, Vec<Value>, f64, usize)> {
    let (mut pending, _, index, at) = prepare_turn(d, message, None)?;
    let status = outcome["status"]
        .as_str()
        .ok_or_else(|| invalid("missing agent status"))?;
    if !matches!(
        status,
        "replied"
            | "interrupted"
            | "stopped_refusal"
            | "stopped_max_turns"
            | "stopped_limit"
            | "error"
            | "error_empty"
    ) {
        return Err(invalid("invalid final agent status"));
    }
    let items = outcome["items"]
        .as_array()
        .ok_or_else(|| invalid("missing agent transcript"))?;
    if items.len() > 8192 || items.iter().any(|it| !it.is_object()) {
        return Err(invalid("invalid agent items"));
    }
    let trace = outcome["trace"]
        .as_array()
        .ok_or_else(|| invalid("missing agent trace"))?;
    if trace.len() > 512 {
        return Err(invalid("agent trace limit exceeded"));
    }
    let turn = pending["meta"]["turn"].clone();
    let mut records = vec![json!({"ts":at,"turn":turn,"kind":"user","text":message,"images":0})];
    let mut events = Vec::new();
    for entry in trace {
        let mut e = entry.clone();
        e["ts"] = json!(at);
        e["turn"] = turn.clone();
        match e["kind"].as_str(){
            Some("assistant")=>events.push(json!({"type":"assistant","text":e["text"],"at":at})),
            Some("tool_call")=>{
                let args=serde_json::from_str::<Value>(e["args"].as_str().unwrap_or("{}")).map_err(io::Error::other)?;
                events.push(json!({"type":"tool_start","name":e["tool"],"args":args,"at":at}));
            },
            Some("tool_result")=>events.push(json!({"type":"tool_end","name":e["tool"],"ok":e["error"]==false,"status":if e["executed"]==true{"fixture"}else{"not run"},"output":e["result"],"at":at})),
            _=>return Err(invalid("unexpected agent trace event"))
        }
        records.push(e);
    }
    if status == "interrupted" {
        records.push(json!({"ts":at,"turn":turn,"kind":"interrupt"}));
        events.push(json!({"type":"interrupt","at":at}));
    }
    let summary = agent_summary(outcome);
    records.push(json!({"ts":at,"turn":turn,"kind":"turn_end","status":status,"summary":summary}));
    pending["suffix"] = json!(records.iter().map(|r| format!("{r}\n")).collect::<String>());
    pending["transcript"] = json!({"items":items});
    pending["meta"]["status"] = json!(status);
    pending["meta"]["fixture_usage"] = outcome["fixture_usage"].clone();
    pending["meta"]["fixture_rounds"] = outcome["rounds"].clone();
    pending["meta"]["tool_calls"] = json!(0); // separate from real tool execution.
    pending["meta"]["fixture_tool_calls"] = json!(outcome["tools"].as_array().map_or(0, Vec::len));
    pending["meta"]["transcript_sha"] = json!(sha(&json_bytes(&pending["transcript"])?));
    let old = pending["meta"]["native_event_seq"]
        .as_u64()
        .ok_or_else(|| invalid("missing event cursor"))?
        .checked_sub(4)
        .ok_or_else(|| invalid("invalid event cursor"))?;
    pending["meta"]["native_event_seq"] = json!(
        old.checked_add(events.len() as u64 + 3)
            .ok_or_else(|| invalid("sequence overflow"))?
    );
    // Bound durable transaction before writing any journal bytes; atomic writer will enforce the same cap.
    if json_bytes(&pending)?.len() as u64 > MAX {
        return Err(invalid("agent transaction exceeds file limit"));
    }
    Ok((pending, events, at, index))
}
fn cursor(meta: &Value) -> io::Result<u64> {
    if let Some(seq) = meta["native_event_seq"].as_u64() {
        return Ok(seq);
    }
    meta["turn"]
        .as_u64()
        .and_then(|v| v.checked_mul(4))
        .ok_or_else(|| invalid("invalid sequence"))
}
fn stage_transaction(
    d: &Dir,
    mut meta: Value,
    items: &[Value],
    messages: Value,
    records: &[Value],
    events: usize,
) -> io::Result<Value> {
    let log = d.open_dir_nofollow("log")?;
    let bytes = read(&log, JOURNAL)?;
    if session_history_rs::port::journal_prefix(bytes.clone())
        .map_err(|_| invalid("invalid journal"))?
        != bytes
    {
        return Err(invalid("incomplete journal before checkpoint"));
    }
    let tx = json!({"items":items});
    meta["transcript_sha"] = json!(sha(&json_bytes(&tx)?));
    meta["native_event_seq"] = json!(
        cursor(&meta)?
            .checked_add(events as u64)
            .ok_or_else(|| invalid("event sequence overflow"))?
    );
    let turn = meta["turn"].clone();
    let at = now();
    let suffix = records
        .iter()
        .map(|r| {
            let mut r = r.clone();
            r["turn"] = turn.clone();
            r["ts"] = json!(at);
            format!("{r}\n")
        })
        .collect::<String>();
    let pending = json!({"base_len":bytes.len(),"base_sha":sha(&bytes),"suffix":suffix,"messages":messages,"transcript":tx,"meta":meta});
    if records.is_empty() || json_bytes(&pending)?.len() as u64 > MAX {
        return Err(invalid("checkpoint exceeds bounds"));
    }
    Ok(pending)
}
fn write_pending(d: &Dir, pending: &Value) -> io::Result<()> {
    let state = d.open_dir_nofollow(".state")?;
    let mut pending = pending.clone();
    if pending["meta"]["native_bound_mode"].is_string() {
        let raw = read(&d.open_dir_nofollow("log")?, JOURNAL)?;
        let old = fetch(&state, "meta.json")?;
        if old.get("journal_sha").is_some() && old["journal_sha"] != sha(&raw) {
            return Err(invalid("bound journal changed outside transaction"));
        }
        let suffix = pending["suffix"]
            .as_str()
            .ok_or_else(|| invalid("missing journal suffix"))?;
        let mut hash = Sha256::new();
        hash.update(&raw);
        hash.update(suffix.as_bytes());
        pending["meta"]["journal_sha"] = json!(format!("{:x}", hash.finalize()));
    }
    write_json(&state, PENDING, &pending)?;
    recover(d)
}
fn tool_event(r: &Value) -> io::Result<Value> {
    Ok(match r["kind"].as_str() {
        Some("assistant") => json!({"type":"assistant","text":r["text"]}),
        Some("tool_call") => {
            json!({"type":"tool_start","name":r["tool"],"args":serde_json::from_str::<Value>(r["args"].as_str().unwrap_or("{}")).map_err(io::Error::other)?})
        }
        Some("tool_result") => {
            json!({"type":"tool_end","name":r["tool"],"ok":r["error"]==false,"status":if let Some(status)=r["process"]["status"].as_str(){status}else if r["execution_unknown"]==true{"unknown outcome"}else if r["executed"]==true{if r["fixture"]==false{"completed"}else{"fixture"}}else{"not run"},"output":r["result"]})
        }
        _ => return Err(invalid("unsupported agent event")),
    })
}
/// Close unresolved calls without repeating work. A recorded intent may already have
/// caused a side effect; we must never claim it definitely did or did not execute.
fn bound_protocol(provider: &Value) -> io::Result<crate::provider::Protocol> {
    if provider.is_null() {
        return Ok(crate::provider::Protocol::Responses);
    }
    provider
        .as_str()
        .and_then(crate::provider::Protocol::from_name)
        .ok_or_else(|| invalid("unknown native bound provider"))
}
fn close_unanswered(items: &[Value], meta: &Value) -> io::Result<(Vec<Value>, Vec<Value>)> {
    let p = bound_protocol(&meta["native_bound_provider"])?;
    let unanswered = crate::agent_fixture::missing(p, items).map_err(io::Error::other)?;
    let missing = items
        .iter()
        .flat_map(|item| crate::agent_fixture::calls_in(p, item))
        .filter(|call| unanswered.contains(&call["call_id"]))
        .collect::<Vec<_>>();
    if let Some(pending) = meta["native_pending_call"]["call_id"].as_str()
        && !missing.iter().any(|c| c["call_id"] == pending)
    {
        return Err(invalid("recorded tool intent has no unresolved call"));
    }
    let mut records = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for call in &missing {
        let id = call["call_id"]
            .as_str()
            .ok_or_else(|| invalid("invalid missing call ID"))?;
        if !seen.insert(id) {
            return Err(invalid("ambiguous duplicate missing call ID"));
        }
        let pending = meta["native_pending_call"]["call_id"] == id;
        let args = call["arguments"]
            .as_str()
            .and_then(|s| serde_json::from_str::<Value>(s).ok())
            .filter(Value::is_object)
            .unwrap_or(json!({}));
        if !pending {
            records.push(json!({"kind":"tool_call","tool":call["name"],"call_id":id,"args":args.to_string(),"fixture":meta["native_bound_mode"]!="live"}));
        }
        let output = if pending {
            "Tool result was not committed before interruption; execution may have occurred. It will not be repeated automatically."
        } else {
            "Tool did not start before interruption; it was not run."
        };
        records.push(json!({"kind":"tool_result","tool":call["name"],"call_id":id,"result":output,"error":true,"executed":false,"execution_unknown":pending,"fixture":meta["native_bound_mode"]!="live"}));
    }
    let (mut repaired, _) = crate::agent_fixture::repair(
        p,
        items.to_vec(),
        "Interrupted tool; it will not be repeated automatically.",
    )
    .map_err(io::Error::other)?;
    for item in &mut repaired {
        crate::agent_fixture::replace_repaired_result(p, item, &records);
    }
    Ok((repaired, records))
}
fn read_agent_state(d: &Dir) -> io::Result<(Value, Vec<Value>, Value)> {
    let state = d.open_dir_nofollow(".state")?;
    let meta = fetch(&state, "meta.json")?;
    let raw = read(d, "transcript.json")?;
    if meta["transcript_sha"].as_str() != Some(&sha(&raw)) {
        return Err(invalid("external transcript edit; refusing agent recovery"));
    }
    let tx: Value = serde_json::from_slice(&raw).map_err(io::Error::other)?;
    let items = tx["items"]
        .as_array()
        .ok_or_else(|| invalid("invalid agent checkpoint"))?
        .clone();
    Ok((meta, items, fetch(d, "messages.json")?))
}
// Meter only completed provider responses whose usage was received. A
// cancellation or lost connection may still consume quota, which cannot be
// inferred from this counter. The fixture remains explicitly unbillable.
fn observe_bound_usage(meta: &mut Value, usage: &[Value]) -> io::Result<()> {
    if meta["native_bound_mode"].as_str().is_none() {
        return Ok(());
    }
    let previous = meta["fixture_usage"].as_array().map_or(0, Vec::len);
    let limit = if meta["native_bound_workspace"].is_object() {
        crate::bound_workspace::MAX_ROUNDS as usize
    } else {
        1
    };
    if usage.len() < previous || usage.len() > limit {
        return Err(invalid("invalid bound response usage checkpoint"));
    }
    for observed in &usage[previous..] {
        let mut totals = meta["native_bound_usage"].clone();
        if !totals.is_object() {
            totals = json!({"observed_responses":0,"usage_reported":0,"input_tokens":0,
                "cached_input_tokens":0,"output_tokens":0,"reasoning_tokens":0});
        }
        let add = |totals: &mut Value, name: &str, amount: u64| -> io::Result<()> {
            totals[name] = json!(
                totals[name]
                    .as_u64()
                    .unwrap_or(0)
                    .checked_add(amount)
                    .ok_or_else(|| invalid("bound response usage overflow"))?
            );
            Ok(())
        };
        add(&mut totals, "observed_responses", 1)?;
        if let (Some(input), Some(output)) = (
            observed["input_tokens"].as_u64(),
            observed["output_tokens"].as_u64(),
        ) {
            let cached = observed["input_tokens_details"]["cached_tokens"]
                .as_u64()
                .unwrap_or(0)
                .min(input);
            let reasoning = observed["output_tokens_details"]["reasoning_tokens"]
                .as_u64()
                .unwrap_or(0)
                .min(output);
            add(&mut totals, "usage_reported", 1)?;
            add(&mut totals, "input_tokens", input)?;
            add(&mut totals, "cached_input_tokens", cached)?;
            if meta["native_bound_provider"].is_string() {
                let write = observed["input_tokens_details"]["cache_write_tokens"]
                    .as_u64()
                    .unwrap_or(0)
                    .min(input.saturating_sub(cached));
                add(&mut totals, "cache_write_tokens", write)?;
            }
            add(&mut totals, "output_tokens", output)?;
            add(&mut totals, "reasoning_tokens", reasoning)?;
            meta["last_context_tokens"] = json!(input);
        }
        if meta["native_bound_mode"] == "live" {
            meta["model_calls"] = totals["observed_responses"].clone();
        }
        meta["native_bound_usage"] = totals;
    }
    Ok(())
}

fn terminal_step(d: &Dir, outcome: &Value) -> io::Result<(Value, Vec<Value>)> {
    let (mut meta, items, messages) = read_agent_state(d)?;
    if meta["native_active_turn"] != true {
        return Err(invalid("no durable active turn"));
    }
    let status = outcome["status"]
        .as_str()
        .ok_or_else(|| invalid("missing terminal status"))?;
    if !matches!(
        status,
        "replied"
            | "interrupted"
            | "stopped_refusal"
            | "stopped_max_turns"
            | "stopped_limit"
            | "error"
            | "error_empty"
    ) {
        return Err(invalid("invalid terminal agent status"));
    }
    let (items, mut records) = close_unanswered(&items, &meta)?;
    let mut events = records
        .iter()
        .map(tool_event)
        .collect::<io::Result<Vec<_>>>()?;
    if status == "interrupted" {
        records.push(json!({"kind":"interrupt"}));
        events.push(json!({"type":"interrupt"}));
    }
    records.push(json!({"kind":"turn_end","status":status,"summary":agent_summary(outcome)}));
    meta["status"] = json!(status);
    meta["native_active_turn"] = json!(false);
    meta["native_pending_call"] = Value::Null;
    if let Some(usage) = outcome["fixture_usage"].as_array() {
        observe_bound_usage(&mut meta, usage)?;
        meta["fixture_usage"] = outcome["fixture_usage"].clone();
    }
    if outcome["rounds"].is_u64() {
        meta["fixture_rounds"] = outcome["rounds"].clone();
    }
    let pending = stage_transaction(d, meta, &items, messages, &records, events.len() + 2)?;
    Ok((pending, events))
}
fn recover_agent_turn(d: &Dir) -> io::Result<()> {
    let state = d.open_dir_nofollow(".state")?;
    let meta = fetch(&state, "meta.json")?;
    if meta["native_active_turn"] != true {
        return Ok(());
    }
    if meta["native_bound_mode"].is_string() {
        let config = fetch(d, "config.json")?;
        let stored = bound_protocol(&meta["native_bound_provider"])?;
        if config["provider"].as_str() != Some(stored.name()) {
            return Err(invalid(
                "bound protocol does not match stored session configuration",
            ));
        }
    }
    let (pending, _) = terminal_step(d, &json!({"status":"interrupted"}))?;
    write_pending(d, &pending)
}

fn mark_active(v: &mut Value, active: &HashMap<String, ActiveAgent>) {
    if let Some(o) = v.as_object_mut() {
        if o.contains_key("busy")
            && let Some(id) = o.get("id").and_then(Value::as_str)
            && let Some(a) = active.get(id)
        {
            o.insert("busy".into(), json!(true));
            o.insert("stopping".into(), json!(*a.cancel.borrow()));
        }
        for child in o.values_mut() {
            mark_active(child, active);
        }
    } else if let Some(a) = v.as_array_mut() {
        for child in a {
            mark_active(child, active);
        }
    }
}

struct Events {
    seq: u64,
    ring: VecDeque<Value>,
    sender: broadcast::Sender<Value>,
    preview: String,
    tool_preview: String,
    tool_open: bool,
}
impl Events {
    fn new(seq: u64) -> Self {
        let (sender, _) = broadcast::channel(128);
        Self {
            seq,
            ring: VecDeque::new(),
            sender,
            preview: String::new(),
            tool_preview: String::new(),
            tool_open: false,
        }
    }
    fn preview_delta(&mut self, delta: &str) {
        // Transient snapshots use the current durable sequence, never advance it.
        // Cap cumulative assistant text and retain complete UTF-8 code points.
        const LIMIT: usize = 128 * 1024;
        let mut n = delta.len().min(LIMIT.saturating_sub(self.preview.len()));
        while !delta.is_char_boundary(n) {
            n -= 1;
        }
        if n == 0 {
            return;
        }
        let delta = &delta[..n];
        self.preview.push_str(delta);
        let _ = self
            .sender
            .send(json!({"type":"native_preview","delta":delta,"seq":self.seq}));
    }
    fn clear_preview(&mut self) {
        if !self.preview.is_empty() {
            self.preview.clear();
            let _ = self
                .sender
                .send(json!({"type":"native_preview","clear":true,"seq":self.seq}));
        }
    }
    fn tool_delta(&mut self, delta: &str) {
        if !self.tool_open || delta.is_empty() {
            return;
        }
        self.tool_preview.push_str(delta);
        const LIMIT: usize = 6000;
        let mut start = self.tool_preview.len().saturating_sub(LIMIT);
        while !self.tool_preview.is_char_boundary(start) {
            start += 1;
        }
        if start > 0 {
            self.tool_preview.drain(..start);
        }
        let _ = self
            .sender
            .send(json!({"type":"native_tool_preview","delta":delta,"seq":self.seq}));
    }
    fn emit(&mut self, mut event: Value) {
        match event["type"].as_str() {
            Some("tool_start") => {
                self.tool_open = true;
                self.tool_preview.clear();
            }
            Some("tool_end" | "turn_end") => {
                self.tool_open = false;
                self.tool_preview.clear();
            }
            _ => {}
        }
        self.seq += 1;
        event["seq"] = json!(self.seq);
        self.ring.push_back(event.clone());
        if self.ring.len() > 128 {
            self.ring.pop_front();
        }
        let _ = self.sender.send(event);
    }
}
struct ActiveAgent {
    _guard: OwnedLock,
    cancel: watch::Sender<bool>,
    base: String,
    message: String,
    ws_sender: Option<tokio::sync::mpsc::Sender<crate::steering::SteerInput>>,
    take_id: Option<String>,
}
pub struct Lab {
    root: Dir,
    lab_path: std::path::PathBuf,
    sessions: Dir,
    _owner: OwnedLock,
    streams: HashMap<String, Events>,
    active: HashMap<String, ActiveAgent>,
    accounts_paused: bool,
    problems: HashMap<String, String>,
    quota_fixture: Option<Arc<crate::quota::QuotaService>>,
    ws_enabled: bool,
    bound: Option<Value>,
    git_workspace: Option<(String, String)>,
    projects: Option<crate::projects::ApprovedProjects>,
    project_git: HashMap<String, Arc<crate::gitgraph::WorkspaceGit>>,
}
fn ingress(meta: &Value) -> io::Result<Vec<Value>> {
    match meta.get("native_ws_ingress") {
        None => Ok(Vec::new()),
        Some(v) => v
            .as_array()
            .cloned()
            .ok_or_else(|| invalid("invalid steering ingress")),
    }
}
fn decorate_ws_state(state: &mut Value, meta: &Value, active: bool) -> io::Result<()> {
    let entries = ingress(meta)?;
    state["steer"] = json!(active && meta["native_ws_off"] != true);
    state["queued"] = json!(
        entries
            .iter()
            .map(|e| e["text"].clone())
            .collect::<Vec<_>>()
    );
    state["queued_messages"] = json!(entries);
    state["service"] = json!("TEST · Native TLS agent fixture");
    Ok(())
}
pub type WsStart = (
    Value,
    watch::Receiver<bool>,
    tokio::sync::mpsc::Receiver<crate::steering::SteerInput>,
);
pub enum WsSubmit {
    Started(WsStart),
    Queued(String),
}
impl Lab {
    pub fn open(path: &Path) -> io::Result<Self> {
        Self::open_inner(path, None)
    }
    pub(crate) fn open_bound(path: &Path, binding: Value) -> io::Result<Self> {
        Self::open_inner(path, Some(binding))
    }
    fn open_inner(path: &Path, bound: Option<Value>) -> io::Result<Self> {
        // Bound mode requires an existing owner-only absolute directory. An
        // offline lab must never open or adopt a provider-bound transcript.
        if bound.is_none() && !path.is_dir() {
            let mut builder = std::fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            builder.create(path)?;
        }
        let root = if bound.is_some() {
            crate::legacy_store::root(path).map_err(io::Error::other)?
        } else {
            Dir::open_ambient_dir(path, ambient_authority())?
        };
        let check_binding = |marked: bool| -> io::Result<()> {
            match (bound.as_ref(), root.symlink_metadata(BOUND_MARKER)) {
                (None, Err(e)) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                (Some(_), Err(e)) if !marked && e.kind() == io::ErrorKind::NotFound => Ok(()),
                (Some(expected), Ok(_)) if marked => {
                    let actual = crate::legacy_store::document(&root, BOUND_MARKER, false)
                        .map_err(io::Error::other)?;
                    if &actual.0 == expected {
                        Ok(())
                    } else {
                        Err(invalid(
                            "bound session storage belongs to another provider connection or mode",
                        ))
                    }
                }
                _ => Err(invalid(
                    "choose separate empty storage or matching bound session storage",
                )),
            }
        };
        let marker = match read(&root, MARKER) {
            Ok(v) => v == b"native lab\n",
            Err(e) if e.kind() == io::ErrorKind::NotFound => false,
            Err(e) => return Err(e),
        };
        check_binding(marker)?;
        if !marker && root.entries()?.next().is_some() {
            return Err(invalid(
                "Choose an empty directory or an existing native lab",
            ));
        }
        let owner = lock(&root, "native-lab.lock")?;
        check_binding(marker)?;
        if !marker {
            if root
                .entries()?
                .filter_map(Result::ok)
                .any(|e| e.file_name() != "native-lab.lock")
            {
                return Err(invalid("lab directory changed during creation"));
            }
            private_dir(&root, "sessions")?;
            // Publish binding first: an interrupted creation cannot silently
            // become an ordinary offline lab that later sends prior history.
            if let Some(binding) = &bound {
                write_json(&root, BOUND_MARKER, binding)?;
            }
            atomic(&root, MARKER, b"native lab\n")?;
        }
        let sessions = root.open_dir_nofollow("sessions")?;
        for entry in sessions.entries()? {
            let entry = entry?;
            if !entry.file_type()?.is_dir() {
                continue;
            }
            let Some(id) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if !valid_id(&id) {
                continue;
            }
            let dir = sessions.open_dir_nofollow(&id)?;
            if read(&dir, "session.json").is_ok() {
                let _guard = session_lock(&dir)?;
                recover(&dir)?;
                recover_agent_turn(&dir)?;
            }
        }
        Ok(Self {
            root,
            lab_path: path.canonicalize()?,
            sessions,
            _owner: owner,
            streams: HashMap::new(),
            active: HashMap::new(),
            accounts_paused: false,
            problems: HashMap::new(),
            quota_fixture: None,
            ws_enabled: false,
            bound,
            git_workspace: None,
            projects: None,
            project_git: HashMap::new(),
        })
    }
    pub(crate) fn open_workspace(path: &Path) -> io::Result<Self> {
        // Only a new/empty lab or the explicitly marked dedicated workspace lab.
        if path.exists() || path.symlink_metadata().is_ok() {
            if !path.symlink_metadata()?.is_dir() {
                return Err(invalid("workspace lab is not a real directory"));
            }
            let root = Dir::open_ambient_dir(path, ambient_authority())?;
            if root.entries()?.next().is_some()
                && read(&root, crate::workspace_fixture::MARKER)? != b"synthetic workspace only\n"
            {
                return Err(invalid("choose a dedicated workspace fixture lab"));
            }
        }
        let lab = Self::open(path)?;
        match read(&lab.root, crate::workspace_fixture::MARKER) {
            Ok(v) if v == b"synthetic workspace only\n" => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                if lab.sessions.entries()?.next().is_some() {
                    return Err(invalid("workspace lab already contains sessions"));
                }
                atomic(
                    &lab.root,
                    crate::workspace_fixture::MARKER,
                    b"synthetic workspace only\n",
                )?;
            }
            _ => return Err(invalid("invalid workspace fixture marker")),
        }
        Ok(lab)
    }
    pub(crate) fn begin_workspace_agent(
        &mut self,
        id: &str,
        message: &str,
    ) -> io::Result<(
        Value,
        watch::Receiver<bool>,
        crate::workspace_fixture::Workspace,
    )> {
        if self.active.contains_key(id) {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "Agent already active",
            ));
        }
        if !valid_id(id) || message.trim().is_empty() || message.len() > MAX_AGENT_TEXT {
            return Err(invalid("invalid session or message"));
        }
        if read(&self.root, crate::workspace_fixture::MARKER)? != b"synthetic workspace only\n" {
            return Err(invalid("workspace fixture is not approved"));
        }
        let d = self.sessions.open_dir_nofollow(id)?;
        if fetch(&d, "session.json")?["id"] != id {
            return Err(invalid("session ID mismatch"));
        }
        let ws = crate::workspace_fixture::Workspace::session(&d)?;
        let (seed, rx) = self.begin_agent(id, message)?;
        Ok((seed, rx, ws))
    }
    pub fn snapshot(&self) -> io::Result<Sessions> {
        Sessions::from_dir(self.sessions.try_clone()?)
    }
    pub fn enable_quota_fixture(&mut self, service: Arc<crate::quota::QuotaService>) {
        self.quota_fixture = Some(service);
    }
    pub fn enable_ws_fixture(&mut self) {
        self.ws_enabled = true;
    }
    pub fn enable_git_workspace(&mut self, root: String, binding: String) {
        self.git_workspace = Some((root, binding));
    }
    pub fn ensure_git_session(&mut self) -> io::Result<()> {
        let binding = self
            .git_workspace
            .as_ref()
            .ok_or_else(|| invalid("no approved Git workspace"))?
            .1
            .clone();
        for entry in self.sessions.entries()? {
            let entry = entry?;
            if !entry.file_type()?.is_dir() {
                continue;
            }
            if let Some(id) = entry.file_name().to_str()
                && valid_id(id)
                && self.git_session_allowed(id, &binding).unwrap_or(false)
            {
                return Ok(());
            }
        }
        self.create().map(|_| ())
    }
    pub fn git_session_allowed(&self, id: &str, binding: &str) -> io::Result<bool> {
        if !valid_id(id)
            || self
                .git_workspace
                .as_ref()
                .is_none_or(|(_, b)| b != binding)
        {
            return Ok(false);
        }
        let d = self.sessions.open_dir_nofollow(id)?;
        let meta = fetch(&d, "session.json")?;
        Ok(meta["id"] == id && meta["native_git_binding"] == binding)
    }
    pub fn enable_projects(
        &mut self,
        approved: crate::projects::ApprovedProjects,
    ) -> io::Result<()> {
        self.projects = Some(approved);
        // Validate the existing store, never overwrite an invalid file.
        self.project_settings()?;
        self.native_settings()?;
        Ok(())
    }
    pub fn project_mode(&self) -> bool {
        self.projects.is_some()
    }
    fn project_settings(&self) -> io::Result<Value> {
        match fetch(&self.root, "projects.json") {
            Ok(v)
                if ["added", "hidden"].iter().all(|k| {
                    v[*k]
                        .as_array()
                        .is_some_and(|a| a.len() <= 1024 && a.iter().all(Value::is_string))
                }) =>
            {
                Ok(v)
            }
            Ok(_) => Err(invalid("Invalid projects store")),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(json!({"added":[],"hidden":[]})),
            Err(e) => Err(e),
        }
    }
    fn approved_projects(&self) -> io::Result<&crate::projects::ApprovedProjects> {
        self.projects.as_ref().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::Unsupported,
                "Start the explicit native projects mode first",
            )
        })
    }
    pub fn available_projects(&self) -> io::Result<Value> {
        let approved = self.approved_projects()?;
        Ok(
            json!({"items":approved.list().into_iter().map(|(path,available)|json!({"path":path,"available":available})).collect::<Vec<_>>()}),
        )
    }
    pub fn project_git(
        &mut self,
        session: Option<&str>,
        folder: Option<&str>,
    ) -> io::Result<Option<Arc<crate::gitgraph::WorkspaceGit>>> {
        let root = match (session, folder) {
            (Some(id), None) if valid_id(id) => {
                let d = self.sessions.open_dir_nofollow(id)?;
                let meta = fetch(&d, "session.json")?;
                if meta["id"] != id {
                    return Err(invalid("Session ID mismatch"));
                }
                self.recheck_session_project(&meta)?;
                let Some(p) = meta["project"].as_str() else {
                    return Ok(None);
                };
                p.to_owned()
            }
            (None, Some(path)) => path.to_owned(),
            _ => return Err(invalid("Choose exactly one approved project scope")),
        };
        self.approved_projects()?.resolve(&root)?;
        if let Some(git) = self.project_git.get(&root) {
            return Ok(Some(git.clone()));
        }
        match std::fs::symlink_metadata(Path::new(&root).join(".git")) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Ok(m) if m.is_dir() && !m.file_type().is_symlink() => {}
            _ => {
                return Err(invalid(
                    "Unsupported Git metadata; linked worktrees are unavailable",
                ));
            }
        }
        let git = Arc::new(
            crate::gitgraph::WorkspaceGit::open(Path::new(&root)).map_err(io::Error::other)?,
        );
        self.approved_projects()?.resolve(&root)?;
        self.project_git.insert(root, git.clone());
        Ok(Some(git))
    }
    pub fn list_project(&self, path: &str, listed: bool) -> io::Result<Value> {
        self.approved_projects()?.resolve(path)?;
        let mut settings = self.project_settings()?;
        for key in ["added", "hidden"] {
            settings[key]
                .as_array_mut()
                .unwrap()
                .retain(|v| v.as_str() != Some(path));
        }
        let key = if listed { "added" } else { "hidden" };
        settings[key].as_array_mut().unwrap().push(json!(path));
        if settings[key].as_array().unwrap().len() > 1024 {
            return Err(invalid("Project list limit reached"));
        }
        write_json(&self.root, "projects.json", &settings)?;
        Ok(json!({"path":path}))
    }
    pub fn create_project_session(&mut self, data: &Value) -> io::Result<String> {
        let approved = self.approved_projects()?;
        if data.as_object().is_none_or(|o| {
            o.keys()
                .any(|k| !["cwd", "project", "worktree"].contains(&k.as_str()))
        }) || data.get("worktree").is_some_and(|v| !v.is_null())
        {
            return Err(invalid(
                "Unsupported session options in native projects mode",
            ));
        }
        let cwd = data.get("cwd").filter(|v| !v.is_null());
        let project = data.get("project");
        if cwd.is_some() && project.is_some() {
            return Err(invalid("Choose one session location"));
        }
        let scope = cwd.or(project).filter(|v| !v.is_null());
        let bound = if let Some(raw) = scope {
            Some(
                approved.resolve(
                    raw.as_str()
                        .filter(|s| !s.is_empty())
                        .ok_or_else(|| invalid("Invalid project path"))?,
                )?,
            )
        } else {
            None
        };
        if let Some((root, _)) = &bound {
            self.list_project(root, true)?;
        }
        self.create_bound(None, bound)
    }
    fn project_overview(
        &self,
        store: &Sessions,
        query: &HashMap<String, String>,
    ) -> io::Result<Value> {
        let approved = self.approved_projects()?;
        let settings = self.project_settings()?;
        let available: std::collections::BTreeMap<_, _> = approved.list().into_iter().collect();
        let mut q = query.clone();
        if q.get("no_project").is_some_and(|s| s == "1") {
            q.remove("cwd");
        }
        if let Some(p) = q.get("cwd")
            && !available.get(p).copied().unwrap_or(false)
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Project not approved or no longer available",
            ));
        }
        let added = settings["added"]
            .as_array()
            .unwrap()
            .iter()
            .rev()
            .filter_map(Value::as_str)
            .filter(|p| available.get(*p).copied().unwrap_or(false))
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let hidden = settings["hidden"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect::<Vec<_>>();
        Ok(store.overview_projects(&q, &available, &added, &hidden))
    }
    pub fn sidebar(&self, query: &HashMap<String, String>) -> io::Result<Value> {
        let snapshot = self.snapshot()?;
        let mut q = query.clone();
        q.insert("projects".into(), "10000".into());
        let overview = self.project_overview(&snapshot, &q)?;
        snapshot.sidebar(query, &overview)
    }
    pub fn search_projects(&self, query: &HashMap<String, String>) -> io::Result<Value> {
        let snapshot = self.snapshot()?;
        let mut q = query.clone();
        q.insert("projects".into(), "10000".into());
        let overview = self.project_overview(&snapshot, &q)?;
        snapshot.search(query.get("q").map_or("", String::as_str), &overview)
    }
    pub fn archived(&self, query: &HashMap<String, String>) -> io::Result<Value> {
        self.approved_projects()?;
        let project = if query.get("no_project").is_some_and(|v| v == "1") {
            None
        } else {
            Some(
                query
                    .get("path")
                    .filter(|p| !p.is_empty())
                    .ok_or_else(|| invalid("Project required"))?
                    .as_str(),
            )
        };
        Ok(self.snapshot()?.archived(project))
    }
    pub fn edit_session_metadata(
        &mut self,
        id: &str,
        action: &str,
        data: &Value,
    ) -> io::Result<Value> {
        if !valid_id(id) {
            return Err(invalid("Invalid session ID"));
        }
        if self.active.contains_key(id) {
            return Err(io::Error::new(io::ErrorKind::WouldBlock, "Session is busy"));
        }
        let d = self.sessions.open_dir_nofollow(id)?;
        let _guard = session_lock(&d)?;
        recover(&d)?;
        recover_agent_turn(&d)?;
        let mut session = fetch(&d, "session.json")?;
        if session["id"] != id {
            return Err(invalid("Session ID mismatch"));
        }
        match action {
            "title" => {
                let title = data["title"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| {
                        !s.is_empty()
                            && s.chars().count() <= 200
                            && !s.chars().any(char::is_control)
                    })
                    .ok_or_else(|| invalid("Title must be 1–200 characters"))?;
                session["title"] = json!(title);
            }
            "flag" => {
                let name = data["name"]
                    .as_str()
                    .filter(|n| ["pinned", "archived"].contains(n))
                    .ok_or_else(|| invalid("Unknown flag"))?;
                let on = data["on"]
                    .as_bool()
                    .ok_or_else(|| invalid("Flag must be boolean"))?;
                if name == "pinned" && on && session["archived"] == true {
                    return Err(invalid("Unarchive before pinning"));
                }
                let fields = session
                    .as_object_mut()
                    .ok_or_else(|| invalid("Invalid session metadata"))?;
                if on {
                    fields.insert(name.into(), json!(true));
                } else {
                    fields.remove(name);
                }
                if name == "archived" && on {
                    fields.remove("pinned");
                }
            }
            _ => return Err(invalid("Unknown metadata action")),
        }
        session["native_listed"] = json!(true);
        let previous = self.seq(id)?;
        let state = d.open_dir_nofollow(".state")?;
        let mut meta = fetch(&state, "meta.json")?;
        meta["native_event_seq"] = json!(
            previous
                .checked_add(1)
                .ok_or_else(|| invalid("Event sequence overflow"))?
        );
        // Reserve the cursor before publishing metadata. On partial failure disconnect;
        // a gap forces a snapshot on reconnect and cannot replay a nonexistent edit.
        if let Err(e) = write_json(&state, "meta.json", &meta) {
            self.streams.remove(id);
            return Err(e);
        }
        if let Err(e) = write_json(&d, "session.json", &session) {
            self.streams.remove(id);
            return Err(e);
        }
        let state = match self.history(id, "recent", "") {
            Ok(page) => page["state"].clone(),
            Err(e) => {
                self.streams.remove(id);
                return Err(e);
            }
        };
        self.streams
            .entry(id.to_owned())
            .or_insert_with(|| Events::new(previous))
            .emit(if action == "title" {
                json!({"type":"title","title":state["title"]})
            } else {
                json!({"type":"flags","state":state})
            });
        Ok(json!({"state":state}))
    }
    fn trash_dir(&self) -> io::Result<Dir> {
        self.approved_projects()?;
        match self.root.open_dir_nofollow("trash") {
            Ok(dir) => Ok(dir),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                private_dir(&self.root, "trash")?;
                dir_sync(&self.root)?;
                self.root.open_dir_nofollow("trash")
            }
            Err(e) => Err(e),
        }
    }
    pub fn trash(&self) -> io::Result<Value> {
        let dir = self.trash_dir()?;
        Sessions::from_dir(dir)?.trash_entries()
    }
    pub fn delete_project_session(&mut self, id: &str) -> io::Result<Value> {
        if !valid_id(id) {
            return Err(invalid("Invalid session ID"));
        }
        if self.active.contains_key(id) {
            return Err(io::Error::new(io::ErrorKind::WouldBlock, "Session is busy"));
        }
        let trash = self.trash_dir()?;
        let d = self.sessions.open_dir_nofollow(id)?;
        let _guard = session_lock(&d)?;
        recover(&d)?;
        recover_agent_turn(&d)?;
        if fetch(&d, "session.json")?["id"] != id {
            return Err(invalid("Session ID mismatch"));
        }
        match trash.symlink_metadata(id) {
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::WouldBlock,
                    "Trash entry already exists",
                ));
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        let previous = self.seq(id)?;
        let state = d.open_dir_nofollow(".state")?;
        let mut meta = fetch(&state, "meta.json")?;
        meta["native_event_seq"] = json!(
            previous
                .checked_add(1)
                .ok_or_else(|| invalid("Event sequence overflow"))?
        );
        if let Err(e) = write_json(&state, "meta.json", &meta) {
            self.streams.remove(id);
            return Err(e);
        }
        if let Err(e) = self.sessions.rename(id, &trash, id) {
            self.streams.remove(id);
            return Err(e);
        }
        let synced = dir_sync(&self.sessions).and_then(|_| dir_sync(&trash));
        if let Some(mut stream) = self.streams.remove(id) {
            stream.emit(json!({"type":"deleted"}));
        }
        self.problems.remove(id);
        synced?;
        Ok(json!({"ok":true}))
    }
    pub fn restore_project_session(&mut self, id: &str) -> io::Result<Value> {
        if !valid_id(id) {
            return Err(invalid("Invalid trash entry"));
        }
        let trash = self.trash_dir()?;
        let d = trash.open_dir_nofollow(id)?;
        let _guard = session_lock(&d)?;
        if fetch(&d, "session.json")?["id"] != id {
            return Err(invalid("Trash entry is not a session"));
        }
        match self.sessions.symlink_metadata(id) {
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::WouldBlock,
                    "Session already exists",
                ));
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        recover(&d)?;
        recover_agent_turn(&d)?;
        trash.rename(id, &self.sessions, id)?;
        dir_sync(&trash)?;
        dir_sync(&self.sessions)?;
        Ok(json!({"id":id}))
    }
    fn recheck_session_project(&self, session: &Value) -> io::Result<()> {
        if let Some(projects) = &self.projects
            && let Some(root) = session["project"].as_str()
        {
            let (_, id) = projects.resolve(root)?;
            if session["native_project_binding"].as_str() != Some(&id)
                || session["cwd"].as_str() != Some(root)
            {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "Session belongs to a different project identity",
                ));
            }
        }
        Ok(())
    }
    fn native_settings(&self) -> io::Result<Value> {
        self.approved_projects()?;
        let value = match fetch(&self.root, "native-settings.json") {
            Ok(v) => v,
            Err(e) if e.kind() == io::ErrorKind::NotFound => crate::settings::new_store(),
            Err(e) => return Err(e),
        };
        crate::settings::validate_store(&value)?;
        Ok(value)
    }
    pub fn settings_view(&self) -> io::Result<Value> {
        crate::settings::public_settings(&self.native_settings()?)
    }
    pub fn settings_set(&self, data: &Value) -> io::Result<Value> {
        if data.as_object().is_none_or(|o| {
            o.keys()
                .any(|k| !["key", "value", "cwd", "project"].contains(&k.as_str()))
        }) || data.get("value").is_none()
        {
            return Err(invalid("Invalid settings request"));
        }
        let key = data["key"]
            .as_str()
            .ok_or_else(|| invalid("Setting key required"))?;
        let mut s = self.native_settings()?;
        crate::settings::set_general(&mut s, key, &data["value"])?;
        write_json(&self.root, "native-settings.json", &s)?;
        crate::settings::public_settings(&s)
    }
    pub fn connections_view(&self) -> io::Result<Value> {
        Ok(crate::settings::connections(&self.native_settings()?))
    }
    pub fn connections_set(&self, data: &Value) -> io::Result<Value> {
        let mut s = self.native_settings()?;
        let result = crate::settings::mutate(&mut s, data)?;
        write_json(&self.root, "native-settings.json", &s)?;
        Ok(result)
    }
    pub fn test_accounts_set(&self, data: &Value) -> io::Result<Value> {
        let mut s = self.native_settings()?;
        let result = crate::settings::mutate_account(&mut s, data)?;
        write_json(&self.root, "native-settings.json", &s)?;
        Ok(result)
    }
    pub fn offered_models(&self, connection: Option<&str>, sid: Option<&str>) -> io::Result<Value> {
        let p = if let Some(sid) = sid {
            if !valid_id(sid) || connection.is_some() {
                return Err(invalid("Invalid session model scope"));
            }
            self.selection(sid)?.0
        } else {
            crate::settings::profile(&self.native_settings()?, connection)?
        };
        crate::settings::models(&p)
    }
    fn selection(&self, id: &str) -> io::Result<(Value, Value)> {
        let d = self.sessions.open_dir_nofollow(id)?;
        let cfg = fetch(&d, "config.json")?;
        // Older stage-27 sessions were explicitly offline; use the fixed initial
        // profile, not a later global default, until the person changes them.
        let p = cfg
            .get("native_selection")
            .cloned()
            .unwrap_or_else(crate::settings::default_profile);
        crate::settings::validate_profile(&p)?;
        let prefs = cfg
            .get("native_preferences")
            .cloned()
            .unwrap_or(json!({"progress_updates":true,"next_question":false}));
        if prefs.as_object().is_none_or(|o| {
            o.len() != 2
                || !["progress_updates", "next_question"]
                    .iter()
                    .all(|k| o.get(*k).is_some_and(Value::is_boolean))
        }) {
            return Err(invalid("Invalid session preferences"));
        }
        Ok((p, prefs))
    }
    fn decorate_selection(&self, id: &str, state: &mut Value) -> io::Result<()> {
        if self.projects.is_some() {
            let (profile, prefs) = self.selection(id)?;
            crate::settings::decorate(state, &profile, &prefs)?;
        }
        if self.projects.is_some() {
            state["image_max_bytes"] = json!(crate::pictures::MAX_TOTAL);
        }
        Ok(())
    }
    pub fn session_config(&mut self, id: &str, data: &Value) -> io::Result<Value> {
        self.approved_projects()?;
        if !valid_id(id)
            || data.as_object().is_none_or(|o| {
                o.keys()
                    .any(|k| !["key", "value", "connection"].contains(&k.as_str()))
            })
        {
            return Err(invalid("Invalid session config"));
        }
        if self.active.contains_key(id) {
            return Err(io::Error::new(io::ErrorKind::WouldBlock, "Session is busy"));
        }
        let d = self.sessions.open_dir_nofollow(id)?;
        let _guard = session_lock(&d)?;
        recover(&d)?;
        recover_agent_turn(&d)?;
        if fetch(&d, "session.json")?["id"] != id {
            return Err(invalid("Session ID mismatch"));
        }
        let key = data["key"]
            .as_str()
            .ok_or_else(|| invalid("Setting key required"))?;
        let (mut profile, mut prefs) = self.selection(id)?;
        if let Some(connection) = data.get("connection") {
            if key != "model" {
                return Err(invalid("Switch connection by selecting a model"));
            }
            profile = crate::settings::profile(
                &self.native_settings()?,
                Some(
                    connection
                        .as_str()
                        .ok_or_else(|| invalid("Invalid connection ID"))?,
                ),
            )?;
        }
        match key {
            "model" | "reasoning_effort" => {
                crate::settings::set_selection(&mut profile, key, &data["value"])?
            }
            "progress_updates" | "next_question" => {
                if !data["value"].is_boolean() {
                    return Err(invalid("Session preference must be boolean"));
                }
                prefs[key] = data["value"].clone();
            }
            _ => {
                return Err(invalid(
                    "Setting is not enabled in the offline native preview",
                ));
            }
        }
        let mut cfg = fetch(&d, "config.json")?;
        cfg["native_selection"] = profile;
        cfg["native_preferences"] = prefs;
        // The underlying engine stays fixed offline-fixture. Store only preview metadata.
        let previous = self.seq(id)?;
        let state_dir = d.open_dir_nofollow(".state")?;
        let mut meta = fetch(&state_dir, "meta.json")?;
        meta["native_event_seq"] = json!(
            previous
                .checked_add(1)
                .ok_or_else(|| invalid("Event sequence overflow"))?
        );
        if let Err(e) = write_json(&state_dir, "meta.json", &meta) {
            self.streams.remove(id);
            return Err(e);
        }
        if let Err(e) = write_json(&d, "config.json", &cfg) {
            self.streams.remove(id);
            return Err(e);
        }
        let state = match self.history(id, "recent", "") {
            Ok(page) => page["state"].clone(),
            Err(e) => {
                self.streams.remove(id);
                return Err(e);
            }
        };
        self.streams
            .entry(id.to_owned())
            .or_insert_with(|| Events::new(previous))
            .emit(json!({"type":"flags","state":state}));
        Ok(json!({"state":state}))
    }
    fn project_files(
        &self,
        id: Option<&str>,
        cwd: Option<&str>,
        session_images: bool,
    ) -> io::Result<crate::files::FileRoot> {
        let approved = self.approved_projects()?;
        match (id, cwd) {
            (Some(id), None) if valid_id(id) => {
                let d = self.sessions.open_dir_nofollow(id)?;
                let meta = fetch(&d, "session.json")?;
                if meta["id"] != id {
                    return Err(invalid("Session ID mismatch"));
                }
                // Attached pictures are private to this session and reopenable even
                // if its project has subsequently moved or been revoked.
                if session_images || meta["project"].is_null() {
                    return crate::files::FileRoot::session_images(
                        d.open_dir_nofollow("images")?,
                        self.lab_path.join("sessions").join(id).join("images"),
                    );
                }
                self.recheck_session_project(&meta)?;
                let path = meta["project"]
                    .as_str()
                    .ok_or_else(|| invalid("Missing project"))?;
                let (root, binding) = approved.resolve(path)?;
                crate::files::FileRoot::project(Path::new(&root), &binding)
            }
            (None, Some(path)) if !session_images => {
                let (root, binding) = approved.resolve(path)?;
                crate::files::FileRoot::project(Path::new(&root), &binding)
            }
            _ => Err(invalid("Choose exactly one approved project or session")),
        }
    }
    fn linked_files(&self, id: &str, raw: &str) -> io::Result<crate::files::FileRoot> {
        let pictures = self.project_files(Some(id), None, true)?;
        if pictures.contains_absolute(raw) {
            return Ok(pictures);
        }
        self.project_files(Some(id), None, false)
    }
    pub fn file_list(&self, query: &HashMap<String, String>) -> io::Result<Value> {
        if query
            .keys()
            .any(|k| !["session", "cwd", "folder", "root", "path"].contains(&k.as_str()))
            || query.contains_key("cwd") && query.contains_key("folder")
        {
            return Err(invalid("Invalid file list query"));
        }
        let root = query.get("root").map_or("work", String::as_str);
        if !matches!(root, "work" | "session") {
            return Err(invalid("Invalid file list root"));
        }
        self.project_files(
            query.get("session").map(String::as_str),
            query
                .get("cwd")
                .or_else(|| query.get("folder"))
                .map(String::as_str),
            root == "session",
        )?
        .list(query.get("path").map_or(".", String::as_str))
    }
    pub fn file_search(&self, query: &HashMap<String, String>) -> io::Result<Value> {
        if query
            .keys()
            .any(|k| !["session", "cwd", "q"].contains(&k.as_str()))
        {
            return Err(invalid("Invalid file search query"));
        }
        self.project_files(
            query.get("session").map(String::as_str),
            query.get("cwd").map(String::as_str),
            false,
        )?
        .search(query.get("q").map_or("", String::as_str))
    }
    pub fn file_info(&self, id: &str, path: &str) -> io::Result<Value> {
        self.linked_files(id, path)?.info(path)
    }
    pub fn file_preview(&self, id: &str, path: &str) -> io::Result<Value> {
        self.linked_files(id, path)?.preview(path)
    }
    pub fn file_raster(&self, id: &str, path: &str) -> io::Result<(Vec<u8>, &'static str)> {
        self.linked_files(id, path)?.raster(path)
    }
    pub fn file_download(&self, id: &str, path: &str) -> io::Result<(Vec<u8>, String)> {
        self.linked_files(id, path)?.download(path)
    }
    pub fn attached_picture(&self, id: &str, name: &str) -> io::Result<(Vec<u8>, &'static str)> {
        if name.rsplit_once('.').is_none_or(|(n, e)| {
            n.len() != 4
                || !n.bytes().all(|b| b.is_ascii_digit())
                || !matches!(e, "png" | "jpg" | "gif" | "webp")
        }) {
            return Err(invalid("Invalid attachment name"));
        }
        if !valid_id(id) {
            return Err(invalid("Invalid session ID"));
        }
        let d = self.sessions.open_dir_nofollow(id)?;
        if fetch(&d, "session.json")?["id"] != id {
            return Err(invalid("Session ID mismatch"));
        }
        // No project capability is required to view a private session image.
        // The request still uses that session's authenticated route and the
        // file root refuses links/nonregular entries and unrecognized rasters.
        crate::files::FileRoot::session_images(
            d.open_dir_nofollow("images")?,
            self.lab_path.join("sessions").join(id).join("images"),
        )?.raster(name)
    }
    fn offline_service(&self) -> &str {
        if let Some(binding) = &self.bound {
            if binding["sandbox"].is_object() {
                return if binding["route"]["route"]["kind"] == "api_key" {
                    "LIVE · API-key isolated Bash (provider may bill)"
                } else {
                    "LIVE · ChatGPT isolated Bash (quota may be used)"
                };
            }
            match (
                binding["mode"].as_str(),
                binding["workspace"].is_object(),
                binding["route"]["route"]["kind"].as_str(),
            ) {
                (Some("live"), true, Some("api_key")) => {
                    "LIVE · API-key approved workspace (provider may bill)"
                }
                (Some("live"), false, Some("api_key")) => {
                    "LIVE · API-key text only (provider may bill)"
                }
                (Some("live"), true, _) => "LIVE · ChatGPT approved workspace (quota may be used)",
                (Some("live"), false, _) => "LIVE · ChatGPT text only (quota may be used)",
                (_, true, Some("api_key")) => "TEST · Bound TLS API-key workspace (no real AI)",
                (_, false, Some("api_key")) => "TEST · Bound TLS API-key text (no real AI)",
                (_, true, _) => "TEST · Bound TLS workspace agent (no real AI)",
                _ => "TEST · Bound TLS text agent (no real AI)",
            }
        } else if self.projects.is_some() {
            "Native projects · offline (no AI provider)"
        } else if self.git_workspace.is_some() {
            "Read-only Git workspace · offline native lab"
        } else if self.ws_enabled {
            "TEST · Native TLS agent fixture"
        } else if self.quota_fixture.is_some() {
            crate::quota::SERVICE
        } else {
            "Deterministic local lab (no AI provider)"
        }
    }
    fn decorate_bound(&self, state: &mut Value) {
        if let Some(binding) = &self.bound {
            state["model"] = binding["route"]["model"].clone();
            state["connection"] = binding["route"]["connection_id"].clone();
            state["chatgpt_account"] = binding["route"]["route"]["account"].clone();
            state["service"] = json!(self.offline_service());
            state["reasoning_effort"] = binding["route"]["reasoning_effort"].clone();
            state["native_bound_mode"] = binding["mode"].clone();
            state["native_bound"] = json!(true);
            if binding["sandbox"].is_object() {
                state["native_bound_sandbox"] = binding["sandbox"].clone();
            }
            state["native_accounts_paused"] = json!(self.accounts_paused);
            if binding["workspace"].is_object() {
                state["native_bound_workspace"] = binding["workspace"].clone();
            }
            state["provider"] = json!(binding["provider"].as_str().unwrap_or("openai-responses"));
            state["models_scope"] = json!("native-bound");
            state["image_max_bytes"] = json!(0);
        }
    }
    fn decorate_bound_usage(&self, state: &mut Value, meta: &Value) {
        if self.bound.is_some() {
            state["native_bound_usage"] = meta["native_bound_usage"].clone();
            state["native_bound_usage_scope"] = json!("observed-completed-responses-only");
            state["context_tokens"] = json!(meta["last_context_tokens"].as_u64().unwrap_or(0));
            if self.bound.as_ref().is_some_and(|b| b["mode"] == "live") {
                state["model_calls"] = json!(
                    meta["native_bound_usage"]["observed_responses"]
                        .as_u64()
                        .unwrap_or(0)
                );
            }
        }
    }
    pub fn quota_account(&self, id: &str) -> io::Result<Option<String>> {
        if !valid_id(id) {
            return Err(invalid("invalid session ID"));
        }
        let d = self.sessions.open_dir_nofollow(id)?;
        let cfg = fetch(&d, "config.json")?;
        Ok(cfg["chatgpt_account"].as_str().map(str::to_owned))
    }
    pub(crate) fn pause_accounts(&mut self, state: &Path) -> io::Result<()> {
        if state.canonicalize()? != self.lab_path {
            return Err(invalid("Connected state directory mismatch"));
        }
        #[cfg(unix)]
        {
            use cap_std::fs::MetadataExt;
            let opened = crate::legacy_store::root(state)
                .map_err(io::Error::other)?
                .dir_metadata()?;
            let pinned = self.root.dir_metadata()?;
            if (opened.dev(), opened.ino()) != (pinned.dev(), pinned.ino()) {
                return Err(invalid("Connected state directory changed"));
            }
        }
        if self.bound.is_none() || self.accounts_paused || !self.active.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "Finish active turns before managing accounts",
            ));
        }
        self.accounts_paused = true;
        Ok(())
    }
    pub(crate) fn resume_accounts(&mut self) {
        self.accounts_paused = false;
    }
    pub fn create(&mut self) -> io::Result<String> {
        self.create_with_account(None)
    }
    pub fn create_with_account(&mut self, account: Option<String>) -> io::Result<String> {
        if self.accounts_paused {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "Close account manager first",
            ));
        }
        self.create_bound(account, None)
    }
    fn create_bound(
        &mut self,
        account: Option<String>,
        project: Option<(String, String)>,
    ) -> io::Result<String> {
        if self.bound.is_some() && (account.is_some() || project.is_some()) {
            return Err(invalid(
                "bound text session cannot choose another account or project",
            ));
        }
        let stamp = time::OffsetDateTime::now_utc();
        let timestamp = stamp
            .format(time::macros::format_description!(
                "[year][month][day]-[hour][minute][second]"
            ))
            .map_err(io::Error::other)?;
        let random = crate::token()?;
        let id = format!("{timestamp}-{}", &random[..6]);
        // Build in a private staging dir then publish by directory rename.
        let temp = format!(".new-{random}");
        private_dir(&self.sessions, &temp)?;
        let d = self.sessions.open_dir_nofollow(&temp)?;
        let result = (|| {
            for name in [".state", "log", "images"] {
                private_dir(&d, name)?;
            }
            let state = d.open_dir_nofollow(".state")?;
            let log = d.open_dir_nofollow("log")?;
            let created = stamp
                .format(time::macros::format_description!(
                    "[year]-[month]-[day]T[hour]:[minute]:[second]+0000"
                ))
                .map_err(io::Error::other)?;
            let mut session =
                json!({"id":id,"cwd":null,"project":null,"created":created,"interactive":true});
            if let Some((root, binding)) = &self.git_workspace {
                session["cwd"] = json!(root);
                session["project"] = json!(root);
                session["native_git_binding"] = json!(binding);
                session["title"] = json!("Git History (read-only)");
            }
            if let Some((root, binding)) = &project {
                session["cwd"] = json!(root);
                session["project"] = json!(root);
                session["native_project_binding"] = json!(binding);
            }
            if self.projects.is_some() {
                session["native_listed"] = json!(true);
            }
            write_json(&d, "session.json", &session)?;
            let mut cfg = json!({"provider":"offline-fixture","model":"offline-fixture","project_instructions":false});
            if let Some(a) = &account {
                cfg["chatgpt_account"] = json!(a);
            }
            if let Some(binding) = &self.bound {
                cfg["provider"] = json!(binding["provider"].as_str().unwrap_or("openai-responses"));
                cfg["model"] = binding["route"]["model"].clone();
                cfg["chatgpt_account"] = binding["route"]["route"]["account"].clone();
                cfg["native_bound_route"] = binding["route"].clone();
                cfg["native_bound_mode"] = binding["mode"].clone();
                if binding["workspace"].is_object() {
                    cfg["native_bound_workspace"] = binding["workspace"].clone();
                }
                if binding["sandbox"].is_object() {
                    cfg["native_bound_sandbox"] = binding["sandbox"].clone();
                }
            }
            if self.projects.is_some() {
                let settings = self.native_settings()?;
                cfg["native_selection"] = crate::settings::profile(&settings, None)?;
                cfg["native_preferences"] = crate::settings::session_preferences(&settings);
            }
            write_json(&d, "config.json", &cfg)?;
            atomic(
                &d,
                "prompt.md",
                if self.bound.is_some() {
                    b"Bound native text agent. No tools or project access.\n"
                } else {
                    b"Native offline fixture. No provider or tool calls.\n"
                },
            )?;
            write_json(&d, "messages.json", &json!([]))?;
            let initial = json_bytes(&json!({"items":[]}))?;
            atomic(&d, "transcript.json", &initial)?;
            atomic(&state, "transcript.last_good.json", &initial)?;
            let mut meta = json!({"turn":0,"model_calls":0,"bash_calls":0,"transcript_sha":sha(&initial),"transcript_edit_pending":false});
            if self.bound.is_some() {
                meta["session_id"] = json!(bound_affinity()?);
                meta["journal_sha"] = json!(sha(b""));
            }
            write_json(&state, "meta.json", &meta)?;
            atomic(&log, JOURNAL, b"")?;
            dir_sync(&d)?;
            self.sessions.rename(&temp, &self.sessions, &id)?;
            dir_sync(&self.sessions)
        })();
        if result.is_err() {
            let _ = self.sessions.remove_dir_all(&temp);
        }
        result?;
        self.streams.insert(id.clone(), Events::new(0));
        Ok(id)
    }
    pub fn provider_request(&self, id: &str, message: &str) -> io::Result<Value> {
        if !valid_id(id) || message.trim().is_empty() || message.len() > MAX_TEXT {
            return Err(invalid("invalid session or message"));
        }
        let d = self.sessions.open_dir_nofollow(id)?;
        if fetch(&d, "session.json")?["id"] != id {
            return Err(invalid("session ID mismatch"));
        }
        let _guard = session_lock(&d)?;
        recover(&d)?;
        let meta = fetch(&d.open_dir_nofollow(".state")?, "meta.json")?;
        if !ingress(&meta)?.is_empty()
            || !self
                .steering_snapshot(id)?
                .as_array()
                .is_some_and(Vec::is_empty)
        {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "steering inbox requires reconciliation",
            ));
        }
        let transcript = fetch(&d, "transcript.json")?;
        let mut items = Vec::new();
        for mut item in transcript["items"]
            .as_array()
            .ok_or_else(|| invalid("invalid transcript"))?
            .iter()
            .cloned()
        {
            if item["type"] == "reasoning"
                && item["encrypted_content"].as_str().is_none_or(str::is_empty)
            {
                continue;
            }
            if matches!(
                item["type"].as_str(),
                Some("message" | "reasoning" | "function_call")
            ) {
                item.as_object_mut()
                    .ok_or_else(|| invalid("invalid transcript item"))?
                    .remove("id");
            }
            if let Some(role) = item["role"].as_str().map(str::to_owned)
                && let Some(text) = item["content"].as_str()
            {
                let kind = if role == "assistant" {
                    "output_text"
                } else {
                    "input_text"
                };
                item = json!({"type":"message","role":role,"content":[{"type":kind,"text":text}]});
            }
            items.push(item);
        }
        items.push(json!({"type":"message","role":"user","content":[{"type":"input_text","text":message.trim()}]}));
        Ok(
            json!({"model":"offline-fixture","instructions":"Native offline fixture. No provider or tool calls.","input":items,"tools":[],"parallel_tool_calls":false,"reasoning":{"effort":"medium"},"store":false,"include":["reasoning.encrypted_content"],"stream":true}),
        )
    }
    /// Durable steering state is stored in the same marked session and under
    /// its exclusive turn lease. A failed/ambiguous send cannot be reset by
    /// beginning a new turn; a future transcript reconciliation must settle it.
    pub fn steering_snapshot(&self, id: &str) -> io::Result<Value> {
        if !valid_id(id) {
            return Err(invalid("invalid session ID"));
        }
        let d = self.sessions.open_dir_nofollow(id)?;
        if fetch(&d, "session.json")?["id"] != id {
            return Err(invalid("session ID mismatch"));
        }
        let state = d.open_dir_nofollow(".state")?;
        match fetch(&state, "native-steering.json") {
            Ok(v) => {
                crate::steering::SteeringInbox::restore(&v).map_err(io::Error::other)?;
                Ok(v)
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(json!([])),
            Err(e) => Err(e),
        }
    }
    pub fn checkpoint_steering(&mut self, id: &str, snapshot: &Value) -> io::Result<()> {
        let active = self
            .active
            .get(id)
            .ok_or_else(|| invalid("no active agent"))?;
        let d = self.sessions.open_dir_nofollow(id)?;
        if agent_revision(&d)? != active.base {
            return Err(invalid("session changed during steering"));
        }
        crate::steering::SteeringInbox::restore(snapshot).map_err(io::Error::other)?;
        if self.ws_enabled {
            let meta = fetch(&d.open_dir_nofollow(".state")?, "meta.json")?;
            let pending = ingress(&meta)?;
            if snapshot.as_array().is_none_or(|entries| {
                entries.iter().any(|e| {
                    !pending.iter().any(|v| {
                        v["id"] == e["id"] && v["text"] == e["text"] && v["mode"] == "steer"
                    })
                })
            }) {
                return Err(invalid("steering entry was not durably accepted"));
            }
        }
        let old = self.steering_snapshot(id)?;
        let prior = old
            .as_array()
            .ok_or_else(|| invalid("invalid old steering state"))?;
        let next = snapshot
            .as_array()
            .ok_or_else(|| invalid("invalid steering state"))?;
        if next.len() < prior.len() || next.len() > prior.len() + 1 {
            return Err(invalid(
                "steering checkpoint cannot discard or batch messages",
            ));
        }
        for (a, b) in prior.iter().zip(next) {
            if a["id"] != b["id"] || a["text"] != b["text"] {
                return Err(invalid("steering checkpoint cannot overwrite messages"));
            }
            let from = a["state"].as_str().unwrap_or("");
            let to = b["state"].as_str().unwrap_or("");
            if from != to
                && !matches!(
                    (from, to),
                    ("queued", "sending" | "deferred")
                        | ("sending", "accepted" | "deferred")
                        | ("accepted", "incorporated" | "deferred")
                )
            {
                return Err(invalid("invalid steering checkpoint transition"));
            }
        }
        if next.len() > prior.len() && next.last().is_none_or(|v| v["state"] != "queued") {
            return Err(invalid("new steering entry must be queued"));
        }
        let state = d.open_dir_nofollow(".state")?;
        write_json(&state, "native-steering.json", snapshot)
    }

    pub fn submit_ws(&mut self, id: &str, message: &str, mode: &str) -> io::Result<WsSubmit> {
        if !self.ws_enabled
            || !valid_id(id)
            || message.trim().is_empty()
            || message.len() > 64 * 1024
            || !matches!(mode, "steer" | "queue")
        {
            return Err(invalid("invalid TLS fixture message"));
        }
        let message = message.trim();
        if !self.active.contains_key(id) {
            return self.begin_ws(id, message, None).map(WsSubmit::Started);
        }
        let d = self.sessions.open_dir_nofollow(id)?;
        let active = self
            .active
            .get(id)
            .ok_or_else(|| invalid("no active session"))?;
        if agent_revision(&d)? != active.base {
            return Err(invalid("session changed during enqueue"));
        }
        let sender = active
            .ws_sender
            .clone()
            .ok_or_else(|| invalid("not a TLS fixture turn"))?;
        let (mut meta, items, messages) = read_agent_state(&d)?;
        let mut entries = ingress(&meta)?;
        if entries.len() >= 64
            || entries
                .iter()
                .filter_map(|v| v["text"].as_str())
                .map(str::len)
                .sum::<usize>()
                + message.len()
                > 256 * 1024
        {
            return Err(invalid("steering ingress limit exceeded"));
        }
        let idempotence = crate::token()?;
        entries.push(json!({"id":idempotence,"text":message,"mode":mode,"images":[]}));
        meta["native_ws_ingress"] = json!(entries);
        let previous = self.seq(id)?;
        let pending = stage_transaction(
            &d,
            meta,
            &items,
            messages,
            &[json!({"kind":"fixture_queue","queue_id":idempotence})],
            1,
        )?;
        let mut public_state = self.history(id, "recent", "")?["state"].clone();
        decorate_ws_state(&mut public_state, &pending["meta"], true)?;
        write_pending(&d, &pending)?;
        // Once the enqueue is committed, never report failure just because its
        // event projection or revision read failed; a duplicate resend would
        // be worse. Reopen from committed state if necessary.
        match agent_revision(&d) {
            Ok(base) => self.active.get_mut(id).unwrap().base = base,
            Err(_) => {
                self.abandon_agent(id);
                return Ok(WsSubmit::Queued(idempotence));
            }
        }
        self.emit_queue_state(id, previous, public_state);
        // HTTP acceptance is durable even if the actor finished or its receiver
        // is closed before the wake. Queued/late items remain in ingress.
        if mode == "steer" {
            let _ = sender.try_send(crate::steering::SteerInput {
                id: idempotence.clone(),
                text: message.to_owned(),
            });
        }
        Ok(WsSubmit::Queued(idempotence))
    }
    fn emit_queue(&mut self, id: &str, previous: u64) -> io::Result<()> {
        let state = self.history(id, "recent", "")?["state"].clone();
        self.emit_queue_state(id, previous, state);
        Ok(())
    }
    fn emit_queue_state(&mut self, id: &str, previous: u64, state: Value) {
        self.streams
            .entry(id.to_owned())
            .or_insert_with(|| Events::new(previous))
            .emit(json!({"type":"queue_changed","state":state}));
    }
    fn begin_ws(&mut self, id: &str, message: &str, take: Option<String>) -> io::Result<WsStart> {
        let (sender, receiver) = tokio::sync::mpsc::channel(64);
        let (seed, cancel) = self.begin_agent_inner(id, message, Some(sender), take)?;
        Ok((seed, cancel, receiver))
    }
    pub fn next_ws_turn(&mut self, id: &str) -> io::Result<Option<WsStart>> {
        if !self.ws_enabled || self.active.contains_key(id) || !valid_id(id) {
            return Ok(None);
        }
        let d = self.sessions.open_dir_nofollow(id)?;
        let meta = fetch(&d.open_dir_nofollow(".state")?, "meta.json")?;
        if meta["status"] != "replied"
            || !self
                .steering_snapshot(id)?
                .as_array()
                .is_some_and(Vec::is_empty)
        {
            return Ok(None);
        }
        let entries = ingress(&meta)?;
        let Some(entry) = entries.first() else {
            return Ok(None);
        };
        let text = entry["text"]
            .as_str()
            .ok_or_else(|| invalid("invalid queued text"))?;
        let queue_id = entry["id"]
            .as_str()
            .ok_or_else(|| invalid("invalid queued ID"))?
            .to_owned();
        self.begin_ws(id, text, Some(queue_id)).map(Some)
    }
    pub fn unqueue_ws(&mut self, id: &str, queue_id: &str) -> io::Result<Value> {
        if !self.ws_enabled || !valid_id(id) {
            return Err(invalid("invalid session"));
        }
        let d = self.sessions.open_dir_nofollow(id)?;
        let active = self.active.get(id);
        let _idle_guard = if active.is_none() {
            Some(session_lock(&d)?)
        } else {
            None
        };
        if active.is_none() {
            recover(&d)?;
            recover_agent_turn(&d)?;
        }
        if let Some(a) = active
            && agent_revision(&d)? != a.base
        {
            return Err(invalid("session changed"));
        }
        let (mut meta, items, messages) = read_agent_state(&d)?;
        let mut entries = ingress(&meta)?;
        let index = entries
            .iter()
            .position(|v| v["id"] == queue_id)
            .ok_or_else(|| invalid("queued message missing"))?;
        let ledger = self.steering_snapshot(id)?;
        // A live steer could already be in the transport mailbox. Never return
        // it to the composer as if unsent until its status is known.
        if (active.is_some() && entries[index]["mode"] == "steer")
            || ledger
                .as_array()
                .is_none_or(|a| a.iter().any(|v| v["id"] == queue_id))
        {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "steering delivery is active or unresolved",
            ));
        }
        entries.remove(index);
        meta["native_ws_ingress"] = json!(entries);
        let previous = self.seq(id)?;
        let pending = stage_transaction(
            &d,
            meta,
            &items,
            messages,
            &[json!({"kind":"fixture_unqueue","queue_id":queue_id})],
            1,
        )?;
        let mut public_state = self.history(id, "recent", "")?["state"].clone();
        decorate_ws_state(&mut public_state, &pending["meta"], active.is_some())?;
        write_pending(&d, &pending)?;
        if self.active.contains_key(id) {
            match agent_revision(&d) {
                Ok(base) => self.active.get_mut(id).unwrap().base = base,
                Err(_) => {
                    self.abandon_agent(id);
                    public_state["busy"] = json!(false);
                    public_state["steer"] = json!(false);
                    return Ok(public_state);
                }
            }
        }
        self.emit_queue_state(id, previous, public_state.clone());
        Ok(public_state)
    }

    /// Reserve the session lock for the duration of the checkpointed agent turn.
    pub fn begin_agent(
        &mut self,
        id: &str,
        message: &str,
    ) -> io::Result<(Value, watch::Receiver<bool>)> {
        self.begin_agent_inner(id, message, None, None)
    }
    fn begin_agent_inner(
        &mut self,
        id: &str,
        message: &str,
        ws_sender: Option<tokio::sync::mpsc::Sender<crate::steering::SteerInput>>,
        take_id: Option<String>,
    ) -> io::Result<(Value, watch::Receiver<bool>)> {
        if self.accounts_paused {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "Close account manager first",
            ));
        }
        if !valid_id(id) || message.trim().is_empty() || message.len() > MAX_AGENT_TEXT {
            return Err(invalid("invalid session or message"));
        }
        if self.active.contains_key(id) {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "Agent already active",
            ));
        }
        let d = self.sessions.open_dir_nofollow(id)?;
        if fetch(&d, "session.json")?["id"] != id {
            return Err(invalid("session ID mismatch"));
        }
        let guard = session_lock(&d)?;
        if let Some(binding) = &self.bound {
            let cfg = fetch(&d, "config.json")?;
            if cfg["native_bound_route"] != binding["route"]
                || cfg["native_bound_mode"] != binding["mode"]
                || cfg["native_bound_workspace"] != binding["workspace"]
                || cfg["native_bound_sandbox"] != binding["sandbox"]
            {
                return Err(invalid(
                    "session connection is not the approved bound route",
                ));
            }
        }
        recover(&d)?;
        recover_agent_turn(&d)?;
        let steering = self.steering_snapshot(id)?;
        // Existing unresolved steering entries are never silently replayed or
        // dropped on restart. Explicit reconciliation is required.
        if !steering.as_array().is_some_and(Vec::is_empty) {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "steering inbox requires reconciliation",
            ));
        }
        let state = d.open_dir_nofollow(".state")?;
        let raw = read(&d, "transcript.json")?;
        let mut meta = fetch(&state, "meta.json")?;
        if ws_sender.is_none() && !ingress(&meta)?.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "queued WebSocket messages require the TLS fixture mode",
            ));
        }
        if meta["transcript_sha"].as_str() != Some(&sha(&raw)) {
            return Err(invalid("external transcript edit; refusing agent turn"));
        }
        let transcript: Value = serde_json::from_slice(&raw).map_err(io::Error::other)?;
        let items = transcript["items"]
            .as_array()
            .ok_or_else(|| invalid("invalid transcript"))?;
        let mut seed =
            json!({"text":message.trim(),"items":items,"ws_off":meta["native_ws_off"]==true});
        if self.bound.is_some() {
            // Upgrade pre-affinity bound histories under the session lock.
            // Commit identity before starting any provider call.
            if meta.get("session_id").is_none() {
                meta["session_id"] = json!(bound_affinity()?);
                write_json(&state, "meta.json", &meta)?;
            }
            let id = meta["session_id"]
                .as_str()
                .ok_or_else(|| invalid("invalid bound session affinity"))?;
            crate::transport::uuid_header(id).map_err(io::Error::other)?;
            seed["bound_affinity"] = json!(id);
        }
        let base = agent_revision(&d)?;
        let protocol = bound_protocol(
            self.bound
                .as_ref()
                .map(|b| &b["provider"])
                .unwrap_or(&Value::Null),
        )?;
        let (mut first, _) =
            crate::agent_fixture::repair(protocol, items.clone(), crate::agent_fixture::LOST)
                .map_err(io::Error::other)?;
        first.push(crate::agent_fixture::user(protocol, message.trim()));
        let (cancel, rx) = watch::channel(false);
        self.problems.remove(id);
        self.active.insert(
            id.to_owned(),
            ActiveAgent {
                _guard: guard,
                cancel,
                base,
                message: message.trim().to_owned(),
                ws_sender,
                take_id,
            },
        );
        if let Err(e) = self.checkpoint_agent(
            id,
            crate::agent_fixture::Checkpoint {
                phase: "begin",
                items: &first,
                usage: &[],
                rounds: 0,
                tools: 0,
                record: None,
            },
        ) {
            self.abandon_agent(id);
            return Err(e);
        }
        Ok((seed, rx))
    }
    pub fn interrupt_agent(&self, id: &str) -> bool {
        self.active
            .get(id)
            .is_some_and(|a| a.cancel.send(true).is_ok())
    }
    pub(crate) fn live_agent_text(&mut self, id: &str, delta: &str) -> io::Result<()> {
        let agent = self
            .active
            .get(id)
            .ok_or_else(|| invalid("no active agent"))?;
        if *agent.cancel.borrow() {
            return Ok(());
        }
        let seq = self.seq(id)?;
        self.streams
            .entry(id.to_owned())
            .or_insert_with(|| Events::new(seq))
            .preview_delta(delta);
        Ok(())
    }
    pub(crate) fn live_tool_text(&mut self, id: &str, delta: &str) -> io::Result<()> {
        let agent = self
            .active
            .get(id)
            .ok_or_else(|| invalid("no active agent"))?;
        if *agent.cancel.borrow() {
            return Ok(());
        }
        if let Some(stream) = self.streams.get_mut(id) {
            stream.tool_delta(delta);
        }
        Ok(())
    }
    pub fn checkpoint_agent(
        &mut self,
        id: &str,
        cp: crate::agent_fixture::Checkpoint<'_>,
    ) -> io::Result<()> {
        let active = self
            .active
            .get(id)
            .ok_or_else(|| invalid("no active agent"))?;
        let d = self.sessions.open_dir_nofollow(id)?;
        if agent_revision(&d)? != active.base {
            return Err(invalid(
                "session changed during agent turn; refusing checkpoint",
            ));
        }
        let previous = self.seq(id)?;
        if matches!(cp.phase, "ws_round" | "ws_followup") {
            return self.checkpoint_ws_round(id, &d, previous, cp);
        }
        if cp.phase == "begin" {
            let (meta, items, _) = read_agent_state(&d)?;
            if meta["native_active_turn"] == true {
                if items == cp.items && meta["fixture_rounds"] == 0 {
                    return Ok(());
                }
                return Err(invalid("conflicting initial agent checkpoint"));
            }
        }
        let (pending, events) = if cp.phase == "begin" {
            let (mut pending, _, index, at) = prepare_turn(&d, &active.message, None)?;
            if let Some(take) = &active.take_id {
                let mut entries = ingress(&pending["meta"])?;
                let i = entries
                    .iter()
                    .position(|v| v["id"] == take.as_str() && v["text"] == active.message)
                    .ok_or_else(|| invalid("queued turn changed"))?;
                entries.remove(i);
                pending["meta"]["native_ws_ingress"] = json!(entries);
            }
            pending["transcript"] = json!({"items":cp.items});
            pending["meta"]["transcript_sha"] = json!(sha(&json_bytes(&pending["transcript"])?));
            pending["meta"]["status"] = json!("running");
            pending["meta"]["native_active_turn"] = json!(true);
            pending["meta"]["native_pending_call"] = Value::Null;
            pending["meta"]["native_event_seq"] = json!(
                previous
                    .checked_add(1)
                    .ok_or_else(|| invalid("event sequence overflow"))?
            );
            if let Some(binding) = &self.bound {
                pending["meta"]["native_bound_mode"] = binding["mode"].clone();
                if binding["provider"].is_string() {
                    pending["meta"]["native_bound_provider"] = binding["provider"].clone();
                }
                if binding["workspace"].is_object() {
                    pending["meta"]["native_bound_workspace"] = binding["workspace"].clone();
                }
                if binding["sandbox"].is_object() {
                    pending["meta"]["native_bound_sandbox"] = binding["sandbox"].clone();
                }
                if binding["mode"] == "live" {
                    pending["meta"]["model_calls"] = json!(
                        pending["meta"]["native_bound_usage"]["observed_responses"]
                            .as_u64()
                            .unwrap_or(0)
                    );
                }
            }
            pending["meta"]["fixture_usage"] = json!([]);
            pending["meta"]["fixture_rounds"] = json!(0);
            pending["meta"]["fixture_tool_calls"] = json!(0);
            pending["suffix"] = json!(format!(
                "{}\n",
                json!({"kind":"user","turn":pending["meta"]["turn"],"ts":at,"text":active.message,"images":0,"queue_id":active.take_id})
            ));
            (
                pending,
                vec![
                    json!({"type":"user","text":active.message,"n":index,"images":0,"at":at,"queue_id":active.take_id}),
                ],
            )
        } else {
            let (mut meta, prior, messages) = read_agent_state(&d)?;
            if meta["native_active_turn"] != true {
                return Err(invalid("missing active checkpoint"));
            }
            observe_bound_usage(&mut meta, cp.usage)?;
            meta["fixture_usage"] = json!(cp.usage);
            meta["fixture_rounds"] = json!(cp.rounds);
            meta["fixture_tool_calls"] = json!(cp.tools);
            let p = bound_protocol(&meta["native_bound_provider"])?;
            match cp.phase {
                "round" if meta["native_pending_call"].is_null() => {
                    if !cp.items.starts_with(&prior)
                        || !crate::agent_fixture::missing(p, &prior)
                            .map_err(io::Error::other)?
                            .is_empty()
                    {
                        return Err(invalid(
                            "round altered prior history or has unresolved calls",
                        ));
                    }
                    if cp.record.is_some_and(|r| r["kind"] != "assistant") {
                        return Err(invalid("unexpected round record"));
                    }
                }
                "tool_start" if meta["native_pending_call"].is_null() => {
                    let r = cp
                        .record
                        .filter(|r| r["kind"] == "tool_call")
                        .ok_or_else(|| invalid("missing tool intent"))?;
                    if cp.items != prior
                        || !prior
                            .iter()
                            .flat_map(|i| crate::agent_fixture::calls_in(p, i))
                            .any(|c| c["call_id"] == r["call_id"] && c["name"] == r["tool"])
                        || !crate::agent_fixture::missing(p, &prior)
                            .map_err(io::Error::other)?
                            .contains(&r["call_id"])
                    {
                        return Err(invalid(
                            "tool intent does not match unresolved transcript call",
                        ));
                    }
                    meta["native_pending_call"] = r.clone();
                }
                "tool_end" if !meta["native_pending_call"].is_null() => {
                    let r = cp
                        .record
                        .filter(|r| r["kind"] == "tool_result")
                        .ok_or_else(|| invalid("missing tool result"))?;
                    if r["call_id"] != meta["native_pending_call"]["call_id"]
                        || r["tool"] != meta["native_pending_call"]["tool"]
                        || !cp.items.starts_with(&prior)
                        || cp.items.len() != prior.len() + 1
                        || cp.items.last()
                            != Some(&crate::agent_fixture::result(
                                p,
                                r["call_id"].clone(),
                                r["result"]
                                    .as_str()
                                    .ok_or_else(|| invalid("invalid tool result"))?,
                                r["error"] == true,
                            ))
                    {
                        return Err(invalid("tool pending ID mismatch"));
                    }
                    meta["native_pending_call"] = Value::Null;
                    if meta["native_bound_sandbox"].is_object()
                        && r["tool"] == "bash"
                        && r["executed"] == true
                    {
                        meta["bash_calls"] = json!(
                            meta["bash_calls"]
                                .as_u64()
                                .unwrap_or(0)
                                .checked_add(1)
                                .ok_or_else(|| invalid("Bash call count overflow"))?
                        );
                    }
                }
                _ => return Err(invalid("unexpected checkpoint phase")),
            }
            let records = cp.record.map_or_else(
                || vec![json!({"kind":"fixture_checkpoint"})],
                |r| vec![r.clone()],
            );
            let events = cp
                .record
                .map(tool_event)
                .transpose()?
                .into_iter()
                .collect::<Vec<_>>();
            (
                stage_transaction(&d, meta, cp.items, messages, &records, events.len())?,
                events,
            )
        };
        write_pending(&d, &pending)?;
        self.active.get_mut(id).unwrap().base = agent_revision(&d)?;
        let stream = self
            .streams
            .entry(id.to_owned())
            .or_insert_with(|| Events::new(previous));
        if cp.phase == "round" {
            stream.clear_preview();
        }
        for e in events {
            stream.emit(e);
        }
        debug_assert_eq!(
            Some(stream.seq),
            pending["meta"]["native_event_seq"].as_u64()
        );
        Ok(())
    }
    fn checkpoint_ws_round(
        &mut self,
        id: &str,
        d: &Dir,
        previous: u64,
        cp: crate::agent_fixture::Checkpoint<'_>,
    ) -> io::Result<()> {
        if !self.ws_enabled {
            return Err(invalid("not a TLS fixture"));
        }
        let (mut meta, prior, mut messages) = read_agent_state(d)?;
        if meta["native_active_turn"] != true
            || !meta["native_pending_call"].is_null()
            || !cp.items.starts_with(&prior)
            || prior.iter().any(|i| {
                i["type"] == "function_call"
                    && !prior.iter().any(|r| {
                        r["type"] == "function_call_output" && r["call_id"] == i["call_id"]
                    })
            })
        {
            return Err(invalid(
                "steering checkpoint altered history or unresolved tool",
            ));
        }
        let mut entries = ingress(&meta)?;
        let record = cp
            .record
            .ok_or_else(|| invalid("missing steering record"))?;
        let ledger = self.steering_snapshot(id)?;
        let applied = if cp.phase == "ws_round" {
            if record["steering"] != ledger {
                return Err(invalid("steering snapshot mismatch"));
            }
            let a = ledger
                .as_array()
                .ok_or_else(|| invalid("invalid steering ledger"))?;
            if a.iter()
                .any(|v| !matches!(v["state"].as_str(), Some("incorporated" | "deferred")))
            {
                return Err(invalid("unresolved steering state"));
            }
            a.iter()
                .filter(|v| v["state"] == "incorporated")
                .cloned()
                .collect::<Vec<_>>()
        } else {
            if !ledger.as_array().is_some_and(Vec::is_empty) {
                return Err(invalid("followup before steering settlement"));
            }
            record["entries"]
                .as_array()
                .ok_or_else(|| invalid("invalid followup entries"))?
                .clone()
        };
        let mut confirmed = applied.iter();
        let mut records = Vec::new();
        let mut events = Vec::new();
        for (offset, item) in cp.items[prior.len()..].iter().enumerate() {
            if item["role"] == "user" {
                let entry = confirmed
                    .next()
                    .ok_or_else(|| invalid("unacknowledged user response item"))?;
                let text = entry["text"]
                    .as_str()
                    .ok_or_else(|| invalid("invalid steering text"))?;
                if *item != crate::agent_fixture::user(crate::provider::Protocol::Responses, text) {
                    return Err(invalid("steering text mismatch"));
                }
                let i = entries
                    .iter()
                    .position(|e| {
                        e["id"] == entry["id"] && e["text"] == entry["text"] && e["mode"] == "steer"
                    })
                    .ok_or_else(|| invalid("steering message missing from durable ingress"))?;
                if cp.phase == "ws_followup" && entries[i]["deferred"] != true {
                    return Err(invalid("unconfirmed deferred steer"));
                }
                entries.remove(i);
                let msg = messages
                    .as_array_mut()
                    .ok_or_else(|| invalid("invalid message list"))?;
                let n = msg.len();
                msg.push(json!({"text":text.chars().take(4000).collect::<String>(),"items":prior.len()+offset,"time":now(),"commit":null}));
                records.push(json!({"kind":"user","text":text,"queued":true,"queue_id":entry["id"],"images":0}));
                events.push(json!({"type":"user","text":text,"queued":true,"queue_id":entry["id"],"n":n,"images":0}));
            } else if item["type"] == "message" && item["role"] == "assistant" {
                if cp.phase == "ws_followup" {
                    return Err(invalid("unexpected followup item"));
                }
                let digest = crate::provider::digest(&json!({"output":[item]}), true)
                    .map_err(io::Error::other)?;
                if let Some(text) = digest["text"].as_str().filter(|s| !s.is_empty()) {
                    records.push(json!({"kind":"assistant","text":text}));
                    events.push(json!({"type":"assistant","text":text}));
                }
            } else if cp.phase == "ws_followup" {
                return Err(invalid("unexpected followup item"));
            }
        }
        if confirmed.next().is_some() {
            return Err(invalid("confirmed steering omitted from transcript"));
        }
        if cp.phase == "ws_round" {
            if record["transport"] == "http" {
                meta["native_ws_off"] = json!(true);
            }
            for deferred in ledger
                .as_array()
                .unwrap()
                .iter()
                .filter(|v| v["state"] == "deferred")
            {
                let e = entries
                    .iter_mut()
                    .find(|e| e["id"] == deferred["id"] && e["text"] == deferred["text"])
                    .ok_or_else(|| invalid("deferred steer missing from ingress"))?;
                e["deferred"] = json!(true);
            }
        }
        meta["native_ws_ingress"] = json!(entries);
        meta["fixture_usage"] = json!(cp.usage);
        meta["fixture_rounds"] = json!(cp.rounds);
        meta["fixture_tool_calls"] = json!(cp.tools);
        if records.is_empty() {
            records.push(json!({"kind":"fixture_checkpoint"}));
        }
        let mut pending =
            stage_transaction(d, meta, cp.items, messages, &records, events.len() + 1)?;
        // Transcript, journal, ingress and cleared transport ledger share the redo transaction.
        pending["steering"] = json!([]);
        write_pending(d, &pending)?;
        self.active.get_mut(id).unwrap().base = agent_revision(d)?;
        let stream = self
            .streams
            .entry(id.to_owned())
            .or_insert_with(|| Events::new(previous));
        if cp.phase == "ws_round" {
            stream.clear_preview();
        }
        for event in events {
            stream.emit(event);
        }
        let after = self.seq(id)?.saturating_sub(1);
        self.emit_queue(id, after)?;
        Ok(())
    }

    pub fn finish_agent(&mut self, id: &str, outcome: &Value) -> io::Result<()> {
        let active = self
            .active
            .remove(id)
            .ok_or_else(|| invalid("no active agent"))?;
        let d = self.sessions.open_dir_nofollow(id)?;
        if agent_revision(&d)? != active.base {
            return Err(invalid(
                "session changed during agent turn; refusing commit",
            ));
        }
        let (pending, events) = terminal_step(&d, outcome)?;
        let previous = self.seq(id)?;
        let mut state = self.snapshot()?.state(id)?;
        state["items"] = json!(
            pending["transcript"]["items"]
                .as_array()
                .map_or(0, Vec::len)
        );
        state["model"] = json!("offline-fixture");
        state["service"] = json!("Native offline agent lab");
        self.decorate_bound(&mut state);
        self.decorate_bound_usage(&mut state, &pending["meta"]);
        state["busy"] = json!(false);
        state["stopping"] = json!(false);
        if self.ws_enabled {
            decorate_ws_state(&mut state, &pending["meta"], false)?;
        }
        write_pending(&d, &pending)?;
        let stream = self
            .streams
            .entry(id.to_owned())
            .or_insert_with(|| Events::new(previous));
        stream.clear_preview();
        for e in events {
            stream.emit(e);
        }
        stream.emit(json!({"type":"turn_end","status":pending["meta"]["status"],"summary":agent_summary(outcome),"state":state,"elapsed_s":0.0,"kept":true}));
        stream.emit(json!({"type":"idle","state":state}));
        debug_assert_eq!(
            Some(stream.seq),
            pending["meta"]["native_event_seq"].as_u64()
        );
        drop(active);
        Ok(())
    }
    pub fn abandon_agent(&mut self, id: &str) {
        self.active.remove(id);
        self.problems.insert(id.to_owned(),"Fixture agent checkpoint failed; earlier durable results remain. Reload the committed session.".into());
        self.streams.remove(id); // disconnect stale subscribers; reconnect sees committed snapshot and idle.
        // No new durable sequence is allocated on a failed transaction. The next GET/hello reports idle.
    }
    /// Only the explicit offline snapshot adopter calls this method; there
    /// is no HTTP/model entry point. Journal tool metadata stays inert and is
    /// never added as a function call/output to the provider transcript.
    pub(crate) fn submit_imported_turn(
        &mut self,
        id: &str,
        turn: &crate::history_import::ImportedTurn,
    ) -> io::Result<()> {
        use crate::history_import::ImportedEvent;
        if self.bound.is_some() || self.active.contains_key(id) || !valid_id(id)
            || turn.user.is_empty() || turn.user.trim() != turn.user || turn.user.len() > MAX_TEXT
        {
            return Err(invalid("history adoption requires an idle offline session"));
        }
        let d = self.sessions.open_dir_nofollow(id)?;
        if fetch(&d, "session.json")?["id"] != id
            || fetch(&d, "config.json")?["provider"] != "offline-fixture"
        {
            return Err(invalid("invalid history adoption session"));
        }
        let _guard = session_lock(&d)?;
        recover(&d)?;
        let Some(ImportedEvent::Assistant(final_answer)) = turn.events.last() else {
            return Err(invalid("history adoption turn must end with an assistant reply"));
        };
        let kept = turn.events.iter().filter_map(|e| match e {
            ImportedEvent::Assistant(s) => Some(json!({"role":"assistant","content":s})),
            ImportedEvent::Tool(_) => None,
        }).collect::<Vec<_>>();
        let reply = json!({"response":{"status":"completed","usage":null},
            "digest":{"text":final_answer,"calls":[],"kept":kept}});
        let (mut pending, _, _, at) = if turn.pictures.is_empty() {
            prepare_turn(&d, &turn.user, Some(&reply))?
        } else {
            prepare_turn_pictures(&d, &turn.user, Some(&reply), &turn.pictures)?
        };
        let turn_no = pending["meta"]["turn"].clone();
        let mut user = json!({"kind":"user","ts":at,"turn":turn_no,"text":turn.user,"images":turn.pictures.len()});
        if let Some(pictures) = pending["pictures"].as_array() {
            user["pictures"] = json!(pictures.iter().map(|p| p["name"].clone()).collect::<Vec<_>>());
        }
        let mut records = vec![user];
        for event in &turn.events {
            records.push(match event {
                ImportedEvent::Assistant(s) => json!({"kind":"assistant","ts":at,"turn":turn_no,"text":s}),
                ImportedEvent::Tool(tool) => tool.record(at, &turn_no),
            });
        }
        records.push(json!({"kind":"turn_end","ts":at,"turn":turn_no,"status":"replied","summary":""}));
        pending["suffix"] = json!(records.iter().map(|r| format!("{r}\n")).collect::<String>());
        let prior = self.seq(id)?;
        let next = prior.checked_add(turn.events.len() as u64 + 3)
            .ok_or_else(|| invalid("history adoption cursor overflow"))?;
        pending["meta"]["native_event_seq"] = json!(next);
        let imported = pending["meta"]["native_imported_tools"].as_u64().unwrap_or(0)
            .checked_add(turn.tool_count() as u64)
            .ok_or_else(|| invalid("history adoption tool counter overflow"))?;
        pending["meta"]["native_imported_tools"] = json!(imported);
        let state = d.open_dir_nofollow(".state")?;
        write_json(&state, PENDING, &pending)?;
        recover(&d)?;
        // Adoption happens privately before publication; no subscribers exist.
        self.streams.insert(id.to_owned(), Events::new(next));
        Ok(())
    }

    pub fn submit(&mut self, id: &str, message: &str) -> io::Result<()> {
        self.submit_with(id, message, None)
    }
    pub fn submit_response(&mut self, id: &str, message: &str, response: &Value) -> io::Result<()> {
        if response["response"]["status"] != "completed"
            || response["digest"]["calls"]
                .as_array()
                .is_none_or(|a| !a.is_empty())
            || response["digest"]["text"]
                .as_str()
                .is_none_or(str::is_empty)
            || response["response"]["output"].as_array().is_some_and(|a| {
                a.iter().any(|i| {
                    i["content"]
                        .as_array()
                        .is_some_and(|blocks| blocks.iter().any(|b| b["type"] == "refusal"))
                })
            })
        {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "Fixture request was incomplete, refused, or requested tools; turn not committed",
            ));
        }
        self.submit_with(id, message, Some(response))
    }
    fn submit_with(&mut self, id: &str, message: &str, reply: Option<&Value>) -> io::Result<()> {
        self.submit_with_pictures(id, message, reply, &[])
    }
    pub fn submit_project_pictures(
        &mut self,
        id: &str,
        message: &str,
        data: &Value,
    ) -> io::Result<()> {
        self.approved_projects()?;
        let pics = crate::pictures::input(data, |name| {
            self.attached_picture(id, name).map(|(bytes, _)| bytes)
        })?;
        let message = if message.trim().is_empty() && !pics.is_empty() {
            "(see the image)"
        } else {
            message
        };
        self.submit_with_pictures(id, message, None, &pics)
    }
    fn submit_with_pictures(
        &mut self,
        id: &str,
        message: &str,
        reply: Option<&Value>,
        pictures: &[crate::pictures::Picture],
    ) -> io::Result<()> {
        if !valid_id(id) || message.trim().is_empty() || message.len() > MAX_TEXT {
            return Err(invalid("invalid session or message"));
        }
        let message = message.trim();
        let d = self.sessions.open_dir_nofollow(id)?;
        let data = fetch(&d, "session.json")?;
        if data["id"] != id {
            return Err(invalid("session ID mismatch"));
        }
        self.recheck_session_project(&data)?;
        let _guard = session_lock(&d)?;
        recover(&d)?;
        recover_agent_turn(&d)?;
        let meta = fetch(&d.open_dir_nofollow(".state")?, "meta.json")?;
        if !ingress(&meta)?.is_empty()
            || !self
                .steering_snapshot(id)?
                .as_array()
                .is_some_and(Vec::is_empty)
        {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "steering inbox requires reconciliation",
            ));
        }
        let (pending, answer, index, at) = if pictures.is_empty() {
            prepare_turn(&d, message, reply)?
        } else {
            prepare_turn_pictures(&d, message, reply, pictures)?
        };
        // Build event projection before committing; no fallible snapshot read after durable success.
        let mut public_state = self.snapshot()?.state(id)?;
        let inspected = crate::inspect_history(pending["transcript"].clone())
            .map_err(|_| invalid("Invalid new transcript"))?;
        public_state["items"] = json!(inspected["items"].as_array().map_or(0, Vec::len));
        if public_state["title"].as_str().is_none_or(str::is_empty) {
            public_state["title"] = inspected["title"].clone();
        }
        public_state["model"] = json!("offline-fixture");
        public_state["service"] = json!(self.offline_service());
        if self.quota_fixture.is_some() {
            public_state["chatgpt_account"] = json!(self.quota_account(id)?.or_else(|| {
                self.quota_fixture
                    .as_ref()
                    .and_then(|q| q.default_subject())
            }));
        }
        self.decorate_selection(id, &mut public_state)?;
        let previous = self.seq(id)?;
        let state = d.open_dir_nofollow(".state")?;
        write_json(&state, PENDING, &pending)?; // durable redo before touching any turn data
        recover(&d)?;
        let state = public_state;
        let stream = self
            .streams
            .entry(id.to_owned())
            .or_insert_with(|| Events::new(previous));
        let names = pending["pictures"]
            .as_array()
            .map_or_else(Vec::new, |a| a.iter().map(|v| v["name"].clone()).collect());
        let mut event =
            json!({"type":"user","text":message,"images":pictures.len(),"n":index,"at":at});
        if !names.is_empty() {
            event["pictures"] = json!(names);
        }
        stream.emit(event);
        stream.emit(json!({"type":"text","delta":answer}));
        stream.emit(json!({"type":"turn_end","status":"replied","summary":"","state":state,"elapsed_s":0.0}));
        stream.emit(json!({"type":"idle","state":state}));
        Ok(())
    }
    pub fn seq(&self, id: &str) -> io::Result<u64> {
        if let Some(events) = self.streams.get(id) {
            return Ok(events.seq);
        }
        let state = self
            .sessions
            .open_dir_nofollow(id)?
            .open_dir_nofollow(".state")?;
        let meta = fetch(&state, "meta.json")?;
        if let Some(seq) = meta["native_event_seq"].as_u64() {
            return Ok(seq);
        }
        let turn = meta["turn"]
            .as_u64()
            .ok_or_else(|| invalid("invalid turn counter"))?;
        turn.checked_mul(4)
            .ok_or_else(|| invalid("event sequence overflow"))
    }
    pub(crate) fn acp_history(&self, id: &str) -> io::Result<Vec<Value>> {
        let binding = self
            .bound
            .as_ref()
            .filter(|b| b["workspace"].is_object())
            .ok_or_else(|| invalid("ACP history requires approved workspace"))?;
        if !valid_id(id) || self.active.contains_key(id) {
            return Err(invalid("Session unavailable or busy"));
        }
        let d = self.sessions.open_dir_nofollow(id)?;
        let _guard = session_lock(&d)?;
        let cfg = fetch(&d, "config.json")?;
        let p = bound_protocol(&binding["provider"])?;
        if fetch(&d, "session.json")?["id"] != id
            || cfg["native_bound_route"] != binding["route"]
            || cfg["native_bound_mode"] != binding["mode"]
            || cfg["native_bound_workspace"] != binding["workspace"]
            || cfg["native_bound_sandbox"] != binding["sandbox"]
            || cfg["provider"] != p.name()
            || cfg["model"] != binding["route"]["model"]
            || cfg["chatgpt_account"] != binding["route"]["route"]["account"]
        {
            return Err(invalid("Session route mismatch"));
        }
        let state = d.open_dir_nofollow(".state")?;
        match state.symlink_metadata(PENDING) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            _ => return Err(invalid("Unsettled session transaction")),
        }
        let (meta, items, messages) = read_agent_state(&d)?;
        if meta["native_active_turn"] == true
            || !meta["native_pending_call"].is_null()
            || !ingress(&meta)?.is_empty()
            || !self
                .steering_snapshot(id)?
                .as_array()
                .is_some_and(Vec::is_empty)
            || meta["transcript_edit_pending"] == true
            || read(&d, "transcript.json")? != read(&state, "transcript.last_good.json")?
        {
            return Err(invalid("Unsettled session history"));
        }
        if meta["turn"] != 0
            && (meta["native_bound_mode"] != binding["mode"]
                || meta["native_bound_workspace"] != binding["workspace"]
                || meta["native_bound_sandbox"] != binding["sandbox"]
                || bound_protocol(&meta["native_bound_provider"])? != p)
        {
            return Err(invalid("Session metadata mismatch"));
        }
        crate::transport::uuid_header(
            meta["session_id"]
                .as_str()
                .ok_or_else(|| invalid("Missing session affinity"))?,
        )
        .map_err(io::Error::other)?;
        let raw = read(&d.open_dir_nofollow("log")?, JOURNAL)?;
        if meta.get("journal_sha").is_some() && meta["journal_sha"] != sha(&raw) {
            return Err(invalid("Session journal changed"));
        }
        crate::acp_history::project(p, &raw, &items, &meta, &messages)
    }
    pub fn history(&self, id: &str, mode: &str, before: &str) -> io::Result<Value> {
        let store = self.snapshot()?;
        let mut page = store.page(id, mode, before)?;
        if before.is_empty() && mode != "sent" {
            let mut state = store.state(id)?;
            state["model"] = json!("offline-fixture");
            state["service"] = json!(self.offline_service());
            if self.quota_fixture.is_some() {
                state["chatgpt_account"] = json!(self.quota_account(id)?.or_else(|| {
                    self.quota_fixture
                        .as_ref()
                        .and_then(|q| q.default_subject())
                }));
            }
            state["busy"] = json!(self.active.contains_key(id));
            state["stopping"] = json!(self.active.get(id).is_some_and(|a| *a.cancel.borrow()));
            if self.ws_enabled {
                let d = self.sessions.open_dir_nofollow(id)?;
                let meta = fetch(&d.open_dir_nofollow(".state")?, "meta.json")?;
                decorate_ws_state(&mut state, &meta, self.active.contains_key(id))?;
            }
            self.decorate_selection(id, &mut state)?;
            self.decorate_bound(&mut state);
            if self.bound.is_some() {
                let d = self.sessions.open_dir_nofollow(id)?;
                let meta = fetch(&d.open_dir_nofollow(".state")?, "meta.json")?;
                self.decorate_bound_usage(&mut state, &meta);
            }
            page["state"] = state;
            page["seq"] = json!(self.seq(id)?);
            page["native_preview"] = json!(
                self.streams
                    .get(id)
                    .map(|s| s.preview.as_str())
                    .unwrap_or("")
            );
            page["native_tool_preview"] = json!(
                self.streams
                    .get(id)
                    .map(|s| s.tool_preview.as_str())
                    .unwrap_or("")
            );
            page["said"] = json!("");
            page["returned"] = json!([]);
        }
        Ok(page)
    }
    pub fn overview(&self, query: &HashMap<String, String>) -> io::Result<Value> {
        let mut effective = query.clone();
        if let Some((root, _)) = &self.git_workspace {
            effective.insert("cwd".into(), root.clone());
        }
        let store = self.snapshot()?;
        let mut v = if self.projects.is_some() {
            self.project_overview(&store, &effective)?
        } else {
            store.overview(&effective)
        };
        v["ready"] = json!(true);
        if self.projects.is_some() {
            v["native_projects"] = json!(true);
        }
        v["model"] = json!("offline-fixture");
        v["service"] = json!(self.offline_service());
        if let Some((root, _)) = &self.git_workspace {
            v["git"] = json!(true);
            v["cwd"] = json!(root);
            v["project"] = json!(root);
            if let Some(projects) = v["projects"].as_array_mut() {
                for project in projects {
                    if project["path"] == root.as_str() {
                        project["missing"] = json!(false);
                    }
                }
            }
        }
        if let Some(quota) = &self.quota_fixture {
            v["chatgpt_account"] = json!(quota.default_subject());
        }
        v["message_modes"] = if self.ws_enabled {
            json!(["steer", "queue"])
        } else {
            json!(["steer"])
        };
        if self.projects.is_some() {
            let settings = self.native_settings()?;
            let p = crate::settings::profile(&settings, None)?;
            crate::settings::decorate(
                &mut v,
                &p,
                &crate::settings::session_preferences(&settings),
            )?;
            v["image_input_max"] = json!(crate::pictures::MAX_TOTAL);
            v["image_max_bytes"] = json!(crate::pictures::MAX_TOTAL);
            v["theme"] = json!(settings["values"]["web_theme"].as_str().unwrap_or("dark"));
            v["show_thinking"] = json!(
                settings["values"]["show_thinking"]
                    .as_str()
                    .unwrap_or("full")
            );
            v["connection_names"] = json!(
                settings["items"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|p| (p["id"].as_str().unwrap(), p["name"].clone()))
                    .collect::<std::collections::BTreeMap<_, _>>()
            );
        }
        self.decorate_bound(&mut v);
        mark_active(&mut v, &self.active);
        Ok(v)
    }
    pub fn subscribe(
        &mut self,
        id: &str,
        after: Option<u64>,
    ) -> io::Result<(Value, Vec<Value>, broadcast::Receiver<Value>)> {
        let page = self.history(id, "recent", "")?;
        let seq = self.seq(id)?;
        let stream = self
            .streams
            .entry(id.to_owned())
            .or_insert_with(|| Events::new(seq));
        let rx = stream.sender.subscribe();
        let recent = after.filter(|&n| {
            n <= stream.seq
                && (n == stream.seq
                    || stream
                        .ring
                        .front()
                        .and_then(|e| e["seq"].as_u64())
                        .is_some_and(|first| n + 1 >= first))
        });
        let mut replay = recent.map_or(Vec::new(), |after| {
            stream
                .ring
                .iter()
                .filter(|e| e["seq"].as_u64().unwrap_or(0) > after)
                .cloned()
                .collect()
        });
        // Reconnect gets durable replay first, then one cumulative transient snapshot.
        if !stream.preview.is_empty() {
            replay.push(json!({"type":"native_preview","text":stream.preview,"seq":stream.seq}));
        }
        if stream.tool_open && !stream.tool_preview.is_empty() {
            replay.push(
                json!({"type":"native_tool_preview","text":stream.tool_preview,"seq":stream.seq}),
            );
        }
        // Do not acknowledge a durable replay cursor before those events reach the client.
        let cursor = recent.unwrap_or(stream.seq);
        let mut hello = json!({"type":"hello","state":page["state"],"resumed":recent.is_some(),"seq":cursor,"native_preview_reset":true});
        if let Some(problem) = self.problems.get(id) {
            hello["problem"] = json!(problem);
        }
        if after.is_some() && recent.is_none() {
            hello["snapshot"] = page;
        }
        Ok((hello, replay, rx))
    }
    fn ui_store(&self) -> io::Result<Value> {
        match fetch(&self.root, "ui.json") {
            Ok(v) if v["values"].is_object() && v["revisions"].is_object() => Ok(v),
            Ok(_) => Err(invalid("Invalid lab UI store")),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                Ok(json!({"values":{},"revisions":{}}))
            }
            Err(e) => Err(e),
        }
    }
    pub fn ui(&self) -> io::Result<Value> {
        Ok(self.ui_store()?["values"].clone())
    }
    /// Lab-only UI state; same-client stale revisions cannot overwrite newer values.
    pub fn save_ui(&self, body: &Value) -> io::Result<Value> {
        let changes = body["changes"]
            .as_object()
            .filter(|o| o.len() <= 100)
            .ok_or_else(|| invalid("Invalid UI changes"))?;
        let client = body["client"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 200)
            .ok_or_else(|| invalid("Invalid UI client"))?;
        let seq = body["seq"]
            .as_u64()
            .ok_or_else(|| invalid("Invalid UI sequence"))?;
        if body
            .get("returns")
            .is_some_and(|v| !v.is_null() && v.as_object().is_none_or(|o| !o.is_empty()))
        {
            return Err(invalid("Draft return acknowledgments not supported"));
        }
        let mut data = self.ui_store()?;
        for (k, v) in changes {
            if k.len() > 200
                || k.contains('\u{1f}')
                || !(k.starts_with("freehand.")
                    || matches!(
                        k.as_str(),
                        "folded"
                            | "next"
                            | "theme"
                            | "sidebar"
                            | "drawer"
                            | "codeWrap"
                            | "wide"
                            | "noside"
                    ))
            {
                return Err(invalid("Unknown UI state key"));
            }
            if let Some(patch) = v.as_object() {
                let mut old = data["values"][k]
                    .as_str()
                    .and_then(|s| serde_json::from_str::<Value>(s).ok())
                    .filter(Value::is_object)
                    .unwrap_or(json!({}));
                if data["revisions"][k][client]
                    .as_u64()
                    .is_some_and(|old| old >= seq)
                {
                    continue;
                }
                let mut changed = false;
                for (name, item) in patch {
                    if name.len() > 200 || name.contains('\u{1f}') {
                        return Err(invalid("Invalid UI entry key"));
                    }
                    if !newer(
                        &mut data["revisions"],
                        &format!("{k}\u{1f}{name}"),
                        client,
                        seq,
                    ) {
                        continue;
                    }
                    changed = true;
                    if item.is_null() {
                        old.as_object_mut().unwrap().remove(name);
                    } else {
                        old[name] = item.clone();
                    }
                }
                if changed {
                    data["values"][k] = json!(old.to_string());
                }
            } else if !newer_entry_exists(&data["revisions"], k, client, seq)
                && newer(&mut data["revisions"], k, client, seq)
            {
                if v.is_null() {
                    data["values"].as_object_mut().unwrap().remove(k);
                } else if v.is_string() {
                    data["values"][k] = v.clone();
                } else {
                    return Err(invalid("Invalid UI value"));
                }
            }
        }
        let total = data["values"]
            .as_object()
            .unwrap()
            .values()
            .map(|v| v.as_str().map_or(0, str::len))
            .sum::<usize>();
        if total > 24_000_000 {
            return Err(io::Error::new(
                io::ErrorKind::FileTooLarge,
                "Saved drafts exceed native storage budget",
            ));
        }
        write_json(&self.root, "ui.json", &data)?;
        Ok(json!({"ok":true}))
    }
}
fn newer_entry_exists(revisions: &Value, key: &str, client: &str, seq: u64) -> bool {
    let prefix = format!("{key}\u{1f}");
    revisions.as_object().is_some_and(|entries| {
        entries.iter().any(|(k, v)| {
            k.starts_with(&prefix) && v[client].as_u64().is_some_and(|old| old >= seq)
        })
    })
}
fn newer(revisions: &mut Value, key: &str, client: &str, seq: u64) -> bool {
    if revisions[key][client]
        .as_u64()
        .is_some_and(|old| old >= seq)
    {
        return false;
    }
    revisions[key][client] = json!(seq);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn account_manager_pause_is_atomic_with_turn_start() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        std::fs::set_permissions(root.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let mut lab = Lab::open(root.path()).unwrap();
        lab.bound = Some(
            json!({"mode":"fixture","route":{"model":"offline-fixture","connection_id":"a","route":{"kind":"chatgpt","account":"a"}}}),
        );
        let id = lab.create().unwrap();
        let (_, _cancel) = lab.begin_agent(&id, "first").unwrap();
        assert_eq!(
            lab.pause_accounts(root.path()).unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        lab.finish_agent(&id, &json!({"status":"interrupted"}))
            .unwrap();
        lab.pause_accounts(root.path()).unwrap();
        assert_eq!(
            lab.begin_agent(&id, "blocked").unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        assert_eq!(lab.create().unwrap_err().kind(), io::ErrorKind::WouldBlock);
        lab.resume_accounts();
        let (_, _cancel) = lab.begin_agent(&id, "after manager").unwrap();
        lab.finish_agent(&id, &json!({"status":"interrupted"}))
            .unwrap();
    }
    #[test]
    fn live_preview_keeps_durable_cursor_and_utf8_bounds() {
        let mut e = Events::new(7);
        let mut rx = e.sender.subscribe();
        e.preview_delta(&"a".repeat(128 * 1024 - 1));
        e.preview_delta("🦀");
        assert_eq!(e.preview.len(), 128 * 1024 - 1);
        assert_eq!(e.seq, 7);
        assert!(e.ring.is_empty());
        assert_eq!(rx.try_recv().unwrap()["seq"], 7);
        e.clear_preview();
        assert_eq!(rx.try_recv().unwrap()["clear"], true);
        assert!(e.preview.is_empty());
        e.emit(json!({"type":"assistant","text":"committed"}));
        assert_eq!(e.seq, 8);
        assert_eq!(e.ring.len(), 1);
        assert_eq!(rx.try_recv().unwrap()["seq"], 8);
    }

    #[test]
    fn refuses_existing_nonlab_directory_and_competing_owner() {
        let temp = tempfile::tempdir().unwrap();
        let other = temp.path().join("not-a-lab");
        std::fs::create_dir(&other).unwrap();
        std::fs::write(other.join("sentinel"), b"untouched").unwrap();
        assert!(Lab::open(&other).is_err());
        assert_eq!(std::fs::read(other.join("sentinel")).unwrap(), b"untouched");
        assert_eq!(std::fs::read_dir(other).unwrap().count(), 1);
        let root = temp.path().join("lab");
        let first = Lab::open(&root).unwrap();
        assert_eq!(
            Lab::open(&root).err().unwrap().kind(),
            io::ErrorKind::WouldBlock
        );
        drop(first);
        assert!(Lab::open(&root).is_ok());
    }

    #[test]
    fn partial_append_and_applied_redo_recover_without_duplicates() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("lab");
        let mut lab = Lab::open(&root).unwrap();
        let id = lab.create().unwrap();
        lab.submit(&id, "first").unwrap();
        let session = lab.sessions.open_dir_nofollow(&id).unwrap();
        let (pending, _, _, _) = prepare_turn(&session, "second", None).unwrap();
        let state = session.open_dir_nofollow(".state").unwrap();
        let log = session.open_dir_nofollow("log").unwrap();
        write_json(&state, PENDING, &pending).unwrap();
        // Simulate a power/process interruption in the middle of appending the redo.
        let suffix = pending["suffix"].as_str().unwrap().as_bytes();
        let mut opts = private_options();
        opts.append(true);
        let mut journal = log.open_with(JOURNAL, &opts).unwrap();
        journal.write_all(&suffix[..suffix.len() / 2]).unwrap();
        journal.sync_all().unwrap();
        drop(journal);
        drop(log);
        drop(state);
        drop(session);
        drop(lab);
        let mut lab = Lab::open(&root).unwrap();
        let d = lab.sessions.open_dir_nofollow(&id).unwrap();
        let state = d.open_dir_nofollow(".state").unwrap();
        assert!(!state.exists(PENDING));
        let page = lab.history(&id, "", "").unwrap();
        let users: Vec<_> = page["history"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["type"] == "user")
            .map(|e| e["text"].as_str().unwrap())
            .collect();
        assert_eq!(users, ["first", "second"]);
        // Repeating an already applied redo (crash after all file replacements but before removal) is idempotent.
        write_json(&state, PENDING, &pending).unwrap();
        recover(&d).unwrap();
        assert_eq!(
            fetch(&d, "messages.json")
                .unwrap()
                .as_array()
                .unwrap()
                .len(),
            2
        );
        let bytes = read(&d, "transcript.json").unwrap();
        assert_eq!(bytes, read(&state, "transcript.last_good.json").unwrap());
        assert_eq!(
            fetch(&state, "meta.json").unwrap()["transcript_sha"],
            sha(&bytes)
        );
        lab.submit(&id, "third").unwrap();
        assert_eq!(
            fetch(&d, "messages.json")
                .unwrap()
                .as_array()
                .unwrap()
                .len(),
            3
        );
    }

    #[test]
    fn partial_picture_redo_recovers_exactly_once() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("lab");
        let mut lab = Lab::open(&root).unwrap();
        let id = lab.create().unwrap();
        let d = lab.sessions.open_dir_nofollow(&id).unwrap();
        let state = d.open_dir_nofollow(".state").unwrap();
        let images = d.open_dir_nofollow("images").unwrap();
        let data = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwAB/YP9WAAAAABJRU5ErkJggg==";
        let pics = crate::pictures::input(&json!({"images":[{"data":data},{"data":data}]}), |_| {
            Err(invalid("not expected"))
        })
        .unwrap();
        let (pending, _, _, _) = prepare_turn_pictures(&d, "attached", None, &pics).unwrap();
        write_json(&state, PENDING, &pending).unwrap();
        atomic(&images, "0001.png", &pics[0].bytes).unwrap();
        drop(images);
        drop(state);
        drop(d);
        drop(lab);
        for _ in 0..2 {
            let lab = Lab::open(&root).unwrap();
            let d = lab.sessions.open_dir_nofollow(&id).unwrap();
            let state = d.open_dir_nofollow(".state").unwrap();
            let images = d.open_dir_nofollow("images").unwrap();
            assert!(!state.exists(PENDING));
            assert_eq!(fetch(&state, "meta.json").unwrap()["native_event_seq"], 4);
            for (i, pic) in pics.iter().enumerate() {
                assert_eq!(
                    read(&images, &format!("{:04}.png", i + 1)).unwrap(),
                    pic.bytes
                );
            }
            let page = lab.history(&id, "recent", "").unwrap();
            let users: Vec<_> = page["history"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|e| e["type"] == "user")
                .collect();
            assert_eq!(users.len(), 1);
            assert_eq!(users[0]["pictures"], json!(["0001.png", "0002.png"]));
        }
    }

    #[test]
    fn agent_redo_partial_write_recovers_exactly_once_and_cursor_survives() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("lab");
        let mut lab = Lab::open(&root).unwrap();
        let id = lab.create().unwrap();
        lab.submit(&id, "first").unwrap();
        let d = lab.sessions.open_dir_nofollow(&id).unwrap();
        let state = d.open_dir_nofollow(".state").unwrap();
        let log = d.open_dir_nofollow("log").unwrap();
        let mut items = fetch(&d, "transcript.json").unwrap()["items"]
            .as_array()
            .unwrap()
            .clone();
        items.extend([
            json!({"role":"user","content":"agent"}),
            json!({"type":"function_call","call_id":"a","name":"fixture_echo","arguments":"{}"}),
            json!({"type":"function_call_output","call_id":"a","output":"result"}),
            json!({"role":"assistant","content":"done"}),
        ]);
        let outcome = json!({"status":"replied","items":items,"rounds":2,"tools":[{}],"fixture_usage":[],
            "trace":[{"kind":"tool_call","tool":"fixture_echo","args":"{}","fixture":true},{"kind":"tool_result","tool":"fixture_echo","result":"result","fixture":true,"executed":true,"error":false},{"kind":"assistant","text":"done"}]});
        let (pending, events, _, _) = prepare_agent_turn(&d, "agent", &outcome).unwrap();
        assert_eq!(events.len(), 3);
        assert_eq!(pending["meta"]["native_event_seq"], 10);
        write_json(&state, PENDING, &pending).unwrap();
        let suffix = pending["suffix"].as_str().unwrap().as_bytes();
        let mut opts = private_options();
        opts.append(true);
        let mut journal = log.open_with(JOURNAL, &opts).unwrap();
        journal.write_all(&suffix[..suffix.len() / 2]).unwrap();
        journal.sync_all().unwrap();
        drop(journal);
        drop(log);
        drop(state);
        drop(d);
        drop(lab);
        let mut lab = Lab::open(&root).unwrap();
        assert_eq!(lab.seq(&id).unwrap(), 10);
        let page = lab.history(&id, "", "").unwrap();
        assert_eq!(
            page["history"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|e| e["type"] == "tool")
                .count(),
            1
        );
        let d = lab.sessions.open_dir_nofollow(&id).unwrap();
        let s = d.open_dir_nofollow(".state").unwrap();
        write_json(&s, PENDING, &pending).unwrap();
        recover(&d).unwrap();
        assert_eq!(lab.seq(&id).unwrap(), 10);
        lab.submit(&id, "third").unwrap();
        assert_eq!(lab.seq(&id).unwrap(), 14);
    }

    #[test]
    fn steering_checkpoint_survives_restart_without_replay() {
        use crate::steering::{SteerInput, SteeringInbox};
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("lab");
        let mut lab = Lab::open(&root).unwrap();
        let id = lab.create().unwrap();
        let (_seed, _rx) = lab.begin_agent(&id, "test").unwrap();
        let mut inbox = SteeringInbox::default();
        {
            let mut persist = |v: &Value| {
                lab.checkpoint_steering(&id, v)
                    .map_err(|e| crate::provider::Failure::new("Storage", e.to_string()))
            };
            inbox
                .enqueue(
                    SteerInput {
                        id: "s1".into(),
                        text: "message".into(),
                    },
                    &mut persist,
                )
                .unwrap();
            inbox.next_send(&mut persist).unwrap().unwrap();
        }
        let checkpoint = lab.steering_snapshot(&id).unwrap();
        assert_eq!(checkpoint[0]["state"], "sending");
        assert!(lab.checkpoint_steering(&id, &json!([])).is_err());
        // Drop process-equivalent ownership with an uncompleted turn.
        drop(lab);
        let mut reopened = Lab::open(&root).unwrap();
        assert_eq!(reopened.steering_snapshot(&id).unwrap(), checkpoint);
        assert!(!SteeringInbox::restore(&checkpoint).unwrap().can_start());
        assert_eq!(
            reopened
                .begin_agent(&id, "do not replay")
                .unwrap_err()
                .kind(),
            io::ErrorKind::WouldBlock
        );
        let path = root
            .join("sessions")
            .join(&id)
            .join(".state/native-steering.json");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn workspace_write_without_result_is_not_replayed_after_restart() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("lab");
        let mut lab = Lab::open_workspace(&root).unwrap();
        let id = lab.create().unwrap();
        let (_, _, ws) = lab.begin_workspace_agent(&id, "write and stop").unwrap();
        let d = lab.sessions.open_dir_nofollow(&id).unwrap();
        let (_, mut items, _) = read_agent_state(&d).unwrap();
        let args = json!({"operation":"create","name":"note.txt","text":"once"});
        let args2 = json!({"operation":"create","name":"never.txt","text":"never"});
        items.extend([
          json!({"type":"function_call","call_id":"a","name":"fixture_workspace","arguments":args.to_string()}),
          json!({"type":"function_call","call_id":"b","name":"fixture_workspace","arguments":args2.to_string()}),
        ]);
        lab.checkpoint_agent(
            &id,
            crate::agent_fixture::Checkpoint {
                phase: "round",
                items: &items,
                usage: &[],
                rounds: 1,
                tools: 0,
                record: None,
            },
        )
        .unwrap();
        let call = json!({"kind":"tool_call","tool":"fixture_workspace","call_id":"a","args":args.to_string(),"fixture":true});
        lab.checkpoint_agent(
            &id,
            crate::agent_fixture::Checkpoint {
                phase: "tool_start",
                items: &items,
                usage: &[],
                rounds: 1,
                tools: 0,
                record: Some(&call),
            },
        )
        .unwrap();
        ws.tool(&args).unwrap();
        // Crash after atomic publication but before tool_end.
        drop(ws);
        drop(d);
        drop(lab);
        let lab = Lab::open_workspace(&root).unwrap();
        let d = lab.sessions.open_dir_nofollow(&id).unwrap();
        let ws = crate::workspace_fixture::Workspace::session(&d).unwrap();
        assert_eq!(
            ws.tool(&json!({"operation":"read","name":"note.txt"}))
                .unwrap()["text"],
            "once"
        );
        assert!(
            ws.tool(&json!({"operation":"read","name":"never.txt"}))
                .is_err()
        );
        let page = lab.history(&id, "", "").unwrap();
        let tools: Vec<_> = page["history"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["type"] == "tool")
            .collect();
        assert_eq!(tools.len(), 2);
        assert_eq!(tools[0]["status"], "unknown outcome");
        assert_eq!(tools[1]["status"], "not run");
        let seq = lab.seq(&id).unwrap();
        drop(d);
        drop(lab);
        assert_eq!(Lab::open_workspace(&root).unwrap().seq(&id).unwrap(), seq);
    }

    #[test]
    fn chat_and_anthropic_repair_preserves_protocol_and_marks_uncertain_intents() {
        use crate::provider::Protocol;
        for protocol in [Protocol::Chat, Protocol::Anthropic] {
            let item = match protocol {
                Protocol::Chat => json!({"role":"assistant","content":"","tool_calls":[
                    {"id":"first","type":"function","function":{"name":"workspace_files","arguments":"{}"}},
                    {"id":"second","type":"function","function":{"name":"workspace_files","arguments":"{}"}}]}),
                Protocol::Anthropic => json!({"role":"assistant","content":[
                    {"type":"tool_use","id":"first","name":"workspace_files","input":{}},
                    {"type":"tool_use","id":"second","name":"workspace_files","input":{}}]}),
                _ => unreachable!(),
            };
            let raw = vec![crate::agent_fixture::user(protocol, "example"), item];
            let metadata = json!({"native_bound_provider":protocol.name(),"native_bound_mode":"fixture",
                "native_pending_call":{"call_id":"first"}});
            let (repaired, records) = close_unanswered(&raw, &metadata).unwrap();
            assert!(
                crate::agent_fixture::missing(protocol, &repaired)
                    .unwrap()
                    .is_empty()
            );
            let results = records
                .iter()
                .filter(|x| x["kind"] == "tool_result")
                .collect::<Vec<_>>();
            assert_eq!(results.len(), 2);
            assert_eq!(results[0]["execution_unknown"], true);
            assert_eq!(results[1]["execution_unknown"], false);
            assert!(
                repaired
                    .iter()
                    .any(|x| x.to_string().contains("execution may have occurred"))
            );
            assert!(
                repaired
                    .iter()
                    .any(|x| x.to_string().contains("did not start"))
            );
        }
    }

    #[test]
    fn crash_at_tool_intent_closes_unknown_and_unstarted_calls_without_execution() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("lab");
        let mut lab = Lab::open(&root).unwrap();
        let id = lab.create().unwrap();
        let (_seed, _rx) = lab.begin_agent(&id, "test").unwrap();
        let d = lab.sessions.open_dir_nofollow(&id).unwrap();
        let (_, mut items, _) = read_agent_state(&d).unwrap();
        items.extend([
            json!({"type":"function_call","call_id":"a","name":"fixture_echo","arguments":"{}"}),
            json!({"type":"function_call","call_id":"b","name":"fixture_add","arguments":"{}"}),
        ]);
        lab.checkpoint_agent(
            &id,
            crate::agent_fixture::Checkpoint {
                phase: "round",
                items: &items,
                usage: &[],
                rounds: 1,
                tools: 0,
                record: None,
            },
        )
        .unwrap();
        let call = json!({"kind":"tool_call","tool":"fixture_echo","call_id":"a","args":"{}","fixture":true});
        lab.checkpoint_agent(
            &id,
            crate::agent_fixture::Checkpoint {
                phase: "tool_start",
                items: &items,
                usage: &[],
                rounds: 1,
                tools: 0,
                record: Some(&call),
            },
        )
        .unwrap();
        assert_eq!(lab.seq(&id).unwrap(), 2);
        let invalid_result = json!({"kind":"tool_result","tool":"fixture_echo","call_id":"b","result":"wrong","fixture":true,"error":false,"executed":true});
        assert!(
            lab.checkpoint_agent(
                &id,
                crate::agent_fixture::Checkpoint {
                    phase: "tool_end",
                    items: &items,
                    usage: &[],
                    rounds: 1,
                    tools: 1,
                    record: Some(&invalid_result)
                }
            )
            .is_err()
        );
        assert_eq!(lab.seq(&id).unwrap(), 2);
        // No result exists on disk; the process stopped between durable intent and result.
        drop(d);
        drop(lab);
        let lab = Lab::open(&root).unwrap();
        let d = lab.sessions.open_dir_nofollow(&id).unwrap();
        let (meta, items, _) = read_agent_state(&d).unwrap();
        assert_eq!(meta["status"], "interrupted");
        assert_eq!(meta["native_active_turn"], false);
        assert!(meta["native_pending_call"].is_null());
        let results = items
            .iter()
            .filter(|i| i["type"] == "function_call_output")
            .collect::<Vec<_>>();
        assert_eq!(results.len(), 2);
        assert!(
            results[0]["output"]
                .as_str()
                .unwrap()
                .contains("may have occurred")
        );
        assert!(
            results[1]["output"]
                .as_str()
                .unwrap()
                .contains("did not start")
        );
        let page = lab.history(&id, "", "").unwrap();
        let tools = page["history"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|x| x["type"] == "tool")
            .collect::<Vec<_>>();
        assert_eq!(tools.len(), 2);
        assert_eq!(tools[0]["status"], "unknown outcome");
        assert_eq!(tools[1]["status"], "not run");
        let seq = lab.seq(&id).unwrap();
        assert_eq!(seq, 8); // two prior events, 3 closure events, interrupt/end/idle
        drop(d);
        drop(lab);
        let lab = Lab::open(&root).unwrap();
        assert_eq!(lab.seq(&id).unwrap(), seq);
        assert_eq!(
            lab.history(&id, "", "").unwrap()["history"],
            page["history"]
        );
    }

    #[test]
    fn repaired_transcript_and_conflicting_journal() {
        let temp = tempfile::tempdir().unwrap();
        let mut lab = Lab::open(&temp.path().join("lab")).unwrap();
        let id = lab.create().unwrap();
        lab.submit(&id, "first").unwrap();
        let d = lab.sessions.open_dir_nofollow(&id).unwrap();
        atomic(&d, "transcript.json", b"{broken").unwrap();
        lab.submit(&id, "second").unwrap();
        assert_eq!(
            fetch(&d, "transcript.json").unwrap()["items"]
                .as_array()
                .unwrap()
                .len(),
            4
        );
        let (pending, _, _, _) = prepare_turn(&d, "third", None).unwrap();
        let state = d.open_dir_nofollow(".state").unwrap();
        let log = d.open_dir_nofollow("log").unwrap();
        write_json(&state, PENDING, &pending).unwrap();
        let mut opts = private_options();
        opts.append(true);
        log.open_with(JOURNAL, &opts)
            .unwrap()
            .write_all(b"external change\n")
            .unwrap();
        let original = read(&log, JOURNAL).unwrap();
        assert!(recover(&d).is_err());
        assert_eq!(read(&log, JOURNAL).unwrap(), original);
        assert_eq!(
            fetch(&d, "messages.json")
                .unwrap()
                .as_array()
                .unwrap()
                .len(),
            2
        );
        assert!(state.exists(PENDING));
    }
}
