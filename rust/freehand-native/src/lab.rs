//! Explicit writable offline laboratory. Never opens the default user store or a real provider.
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
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::sync::{broadcast, watch};
const MARKER: &str = "freehand-native-lab-v1";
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
        opts.mode(0o600);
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
fn private_dir(d: &Dir, name: &str) -> io::Result<()> {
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
fn write_json(d: &Dir, name: &str, v: &Value) -> io::Result<()> {
    atomic(d, name, &json_bytes(v)?)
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
    let mut bytes = Vec::new();
    f.take(MAX + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX {
        return Err(invalid("lab file limit exceeded"));
    }
    Ok(bytes)
}
fn fetch(d: &Dir, name: &str) -> io::Result<Value> {
    serde_json::from_slice(&read(d, name)?).map_err(io::Error::other)
}
fn lock(d: &Dir, name: &str) -> io::Result<File> {
    let mut opts = private_options();
    opts.read(true).write(true).create(true);
    let file = d.open_with(name, &opts)?.into_std();
    if !file.metadata()?.is_file() {
        return Err(invalid("not a regular lock file"));
    }
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(std::fs::TryLockError::WouldBlock) => Err(io::Error::new(
            io::ErrorKind::WouldBlock,
            "Another process is using this lab/session",
        )),
        Err(std::fs::TryLockError::Error(e)) => Err(e),
    }
}
fn session_lock(d: &Dir) -> io::Result<File> {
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
fn append_redo(log: &Dir, pending: &Value) -> io::Result<()> {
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
    let mut opts = private_options();
    opts.read(true).write(true);
    let mut f = log.open_with(JOURNAL, &opts)?;
    if !f.metadata()?.is_file() {
        return Err(invalid("invalid journal"));
    }
    f.seek(SeekFrom::End(0))?;
    f.write_all(&suffix[raw.len() - base..])?;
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
    append_redo(&log, pending)?;
    write_json(d, "messages.json", &pending["messages"])?;
    atomic(d, "transcript.json", &transcript)?;
    atomic(&state, "transcript.last_good.json", &transcript)?;
    write_json(&state, "meta.json", &pending["meta"])?;
    Ok(())
}
fn prepare_turn(
    d: &Dir,
    message: &str,
    reply: Option<&Value>,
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
    items.push(json!({"role":"user","content":message}));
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
    let events = [
        json!({"ts":at,"turn":turn,"kind":"user","text":message,"images":0}),
        json!({"ts":at,"turn":turn,"kind":"assistant","text":answer}),
        json!({"ts":at,"turn":turn,"kind":"turn_end","status":"replied","summary":""}),
    ];
    let suffix = events.iter().map(|e| format!("{e}\n")).collect::<String>();
    let redo = json!({"base_len":bytes.len(),"base_sha":sha(&bytes),"suffix":suffix,"messages":messages,"transcript":transcript,"meta":meta});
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
}
impl Events {
    fn new(seq: u64) -> Self {
        let (sender, _) = broadcast::channel(128);
        Self {
            seq,
            ring: VecDeque::new(),
            sender,
        }
    }
    fn emit(&mut self, mut event: Value) {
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
    _guard: File,
    cancel: watch::Sender<bool>,
    base: String,
}
pub struct Lab {
    root: Dir,
    sessions: Dir,
    _owner: File,
    streams: HashMap<String, Events>,
    active: HashMap<String, ActiveAgent>,
    problems: HashMap<String, String>,
}
impl Lab {
    pub fn open(path: &Path) -> io::Result<Self> {
        // Only an explicitly selected, empty directory or previously-marked native lab is writable.
        if !path.is_dir() {
            let mut builder = std::fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            builder.create(path)?;
        }
        let root = Dir::open_ambient_dir(path, ambient_authority())?;
        let marker = match read(&root, MARKER) {
            Ok(v) => v == b"native lab\n",
            Err(e) if e.kind() == io::ErrorKind::NotFound => false,
            Err(e) => return Err(e),
        };
        if !marker && root.entries()?.next().is_some() {
            return Err(invalid(
                "Choose an empty directory or an existing native lab",
            ));
        }
        let owner = lock(&root, "native-lab.lock")?;
        if !marker {
            if root
                .entries()?
                .filter_map(Result::ok)
                .any(|e| e.file_name() != "native-lab.lock")
            {
                return Err(invalid("lab directory changed during creation"));
            }
            private_dir(&root, "sessions")?;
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
            }
        }
        Ok(Self {
            root,
            sessions,
            _owner: owner,
            streams: HashMap::new(),
            active: HashMap::new(),
            problems: HashMap::new(),
        })
    }
    pub fn snapshot(&self) -> io::Result<Sessions> {
        Sessions::from_dir(self.sessions.try_clone()?)
    }
    pub fn create(&mut self) -> io::Result<String> {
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
            write_json(
                &d,
                "session.json",
                &json!({"id":id,"cwd":null,"project":null,"created":created,"interactive":true}),
            )?;
            write_json(
                &d,
                "config.json",
                &json!({"provider":"offline-fixture","model":"offline-fixture","project_instructions":false}),
            )?;
            atomic(
                &d,
                "prompt.md",
                b"Native offline fixture. No provider or tool calls.\n",
            )?;
            write_json(&d, "messages.json", &json!([]))?;
            let initial = json_bytes(&json!({"items":[]}))?;
            atomic(&d, "transcript.json", &initial)?;
            atomic(&state, "transcript.last_good.json", &initial)?;
            write_json(
                &state,
                "meta.json",
                &json!({"turn":0,"model_calls":0,"bash_calls":0,"transcript_sha":sha(&initial),"transcript_edit_pending":false}),
            )?;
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
    /// A turn is staged entirely in memory, with a cooperative OS lock held until commit.
    /// If the process dies before redo is written, no synthetic tool result is persisted or retried.
    pub fn begin_agent(
        &mut self,
        id: &str,
        message: &str,
    ) -> io::Result<(Value, watch::Receiver<bool>)> {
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
        recover(&d)?;
        let state = d.open_dir_nofollow(".state")?;
        let raw = read(&d, "transcript.json")?;
        let meta = fetch(&state, "meta.json")?;
        if meta["transcript_sha"].as_str() != Some(&sha(&raw)) {
            return Err(invalid("external transcript edit; refusing agent turn"));
        }
        let transcript: Value = serde_json::from_slice(&raw).map_err(io::Error::other)?;
        let items = transcript["items"]
            .as_array()
            .ok_or_else(|| invalid("invalid transcript"))?;
        let base = agent_revision(&d)?;
        let (cancel, rx) = watch::channel(false);
        self.problems.remove(id);
        self.active.insert(
            id.to_owned(),
            ActiveAgent {
                _guard: guard,
                cancel,
                base,
            },
        );
        Ok((json!({"text":message.trim(),"items":items}), rx))
    }
    pub fn interrupt_agent(&self, id: &str) -> bool {
        self.active
            .get(id)
            .is_some_and(|a| a.cancel.send(true).is_ok())
    }
    pub fn finish_agent(&mut self, id: &str, message: &str, outcome: &Value) -> io::Result<()> {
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
        let (pending, events, at, index) = prepare_agent_turn(&d, message.trim(), outcome)?;
        let mut public = self.snapshot()?.state(id)?;
        let inspected = crate::inspect_history(pending["transcript"].clone())
            .map_err(|_| invalid("invalid agent transcript"))?;
        public["items"] = json!(inspected["items"].as_array().map_or(0, Vec::len));
        if public["title"].as_str().is_none_or(str::is_empty) {
            public["title"] = inspected["title"].clone();
        }
        public["model"] = json!("offline-fixture");
        public["service"] = json!("Native offline agent lab");
        public["busy"] = json!(false);
        public["stopping"] = json!(false);
        let previous = self.seq(id)?;
        let state = d.open_dir_nofollow(".state")?;
        write_json(&state, PENDING, &pending)?;
        recover(&d)?;
        let stream = self
            .streams
            .entry(id.to_owned())
            .or_insert_with(|| Events::new(previous));
        stream.emit(json!({"type":"user","text":message.trim(),"n":index,"images":0,"at":at}));
        for event in events {
            stream.emit(event);
        }
        let status = &pending["meta"]["status"];
        stream.emit(json!({"type":"turn_end","status":status,"summary":agent_summary(outcome),"state":public,"elapsed_s":0.0,"kept":true}));
        stream.emit(json!({"type":"idle","state":public}));
        debug_assert_eq!(
            Some(stream.seq),
            pending["meta"]["native_event_seq"].as_u64()
        );
        drop(active);
        Ok(())
    }
    pub fn abandon_agent(&mut self, id: &str) {
        self.active.remove(id);
        self.problems.insert(id.to_owned(),"Fixture agent turn failed before commit; staged results were not saved. Reload the committed session.".into());
        self.streams.remove(id); // disconnect stale subscribers; reconnect sees committed snapshot and idle.
        // No new durable sequence is allocated on a failed transaction. The next GET/hello reports idle.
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
        if !valid_id(id) || message.trim().is_empty() || message.len() > MAX_TEXT {
            return Err(invalid("invalid session or message"));
        }
        let message = message.trim();
        let d = self.sessions.open_dir_nofollow(id)?;
        let data = fetch(&d, "session.json")?;
        if data["id"] != id {
            return Err(invalid("session ID mismatch"));
        }
        let _guard = session_lock(&d)?;
        recover(&d)?;
        let (pending, answer, index, at) = prepare_turn(&d, message, reply)?;
        // Build event projection before committing; no fallible snapshot read after durable success.
        let mut public_state = self.snapshot()?.state(id)?;
        let inspected = crate::inspect_history(pending["transcript"].clone())
            .map_err(|_| invalid("Invalid new transcript"))?;
        public_state["items"] = json!(inspected["items"].as_array().map_or(0, Vec::len));
        if public_state["title"].as_str().is_none_or(str::is_empty) {
            public_state["title"] = inspected["title"].clone();
        }
        public_state["model"] = json!("offline-fixture");
        public_state["service"] = json!("Deterministic local lab (no AI provider)");
        let previous = self.seq(id)?;
        let state = d.open_dir_nofollow(".state")?;
        write_json(&state, PENDING, &pending)?; // durable redo before touching any turn data
        recover(&d)?;
        let state = public_state;
        let stream = self
            .streams
            .entry(id.to_owned())
            .or_insert_with(|| Events::new(previous));
        stream.emit(json!({"type":"user","text":message,"images":0,"n":index,"at":at}));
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
    pub fn history(&self, id: &str, mode: &str, before: &str) -> io::Result<Value> {
        let store = self.snapshot()?;
        let mut page = store.page(id, mode, before)?;
        if before.is_empty() && mode != "sent" {
            let mut state = store.state(id)?;
            state["model"] = json!("offline-fixture");
            state["service"] = json!("Deterministic local lab (no AI provider)");
            state["busy"] = json!(self.active.contains_key(id));
            state["stopping"] = json!(self.active.get(id).is_some_and(|a| *a.cancel.borrow()));
            page["state"] = state;
            page["seq"] = json!(self.seq(id)?);
            page["said"] = json!("");
            page["returned"] = json!([]);
        }
        Ok(page)
    }
    pub fn overview(&self, query: &HashMap<String, String>) -> io::Result<Value> {
        let mut v = self.snapshot()?.overview(query);
        v["ready"] = json!(true);
        v["model"] = json!("offline-fixture");
        v["service"] = json!("Deterministic local lab (no AI provider)");
        v["message_modes"] = json!(["steer"]);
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
        let replay = recent.map_or(Vec::new(), |after| {
            stream
                .ring
                .iter()
                .filter(|e| e["seq"].as_u64().unwrap_or(0) > after)
                .cloned()
                .collect()
        });
        let mut hello = json!({"type":"hello","state":page["state"],"resumed":recent.is_some(),"seq":stream.seq});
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
                    if item.is_null() {
                        old.as_object_mut().unwrap().remove(name);
                    } else {
                        old[name] = item.clone();
                    }
                }
                data["values"][k] = json!(old.to_string());
            } else if newer(&mut data["revisions"], k, client, seq) {
                if v.is_null() {
                    data["values"].as_object_mut().unwrap().remove(k);
                } else if v.is_string() {
                    data["values"][k] = v.clone();
                } else {
                    return Err(invalid("Invalid UI value"));
                }
            }
        }
        write_json(&self.root, "ui.json", &data)?;
        Ok(json!({"ok":true}))
    }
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
