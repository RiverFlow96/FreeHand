//! Explicit, offline and intentionally narrow adoption of finalized history.
//! The source is a manually detached snapshot; credentials, configuration,
//! workspace bindings, tool traces, and provider state are never transferred.
use crate::{lab::Lab, legacy_store, sessions};
use cap_std::fs::Dir;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{io, path::{Component, Path}};

const MARKER: &[u8] = b"detached finalized session snapshot\n";
const MAX_TURNS: usize = 256;
const MAX_TEXT: usize = 128_000;
fn reject(reason: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}
fn text(v: &Value, role: &str) -> io::Result<String> {
    let value = if let Some(s) = v.as_str() {
        s.to_owned()
    } else {
        let a = v.as_array().ok_or_else(|| reject("unsupported transcript content"))?;
        if a.len() != 1 {
            return Err(reject("only plain text messages are supported"));
        }
        let kind = a[0]["type"].as_str();
        if !matches!((role, kind), ("user" | "developer", Some("input_text" | "text")) | ("assistant", Some("output_text" | "text"))) {
            return Err(reject("non-text transcript block"));
        }
        a[0]["text"].as_str().ok_or_else(|| reject("invalid message text"))?.to_owned()
    };
    if value.trim().is_empty() || value.len() > MAX_TEXT || value.contains("<context>") {
        return Err(reject("empty, oversized or context-bearing message"));
    }
    Ok(value)
}
struct Plan {
    source_id: String,
    hash: String,
    turns: Vec<(String, String)>,
    parent: Dir,
    parent_path: std::path::PathBuf,
    leaf: std::ffi::OsString,
}
impl Plan {
    fn summary(&self) -> Value {
        json!({"schema":1,"source_session":self.source_id,"digest":self.hash,
            "turns":self.turns.len(),"text_bytes":self.turns.iter().map(|(u,a)|u.len()+a.len()).sum::<usize>(),
            "mode":"offline_history_only","provider_bound":false,"model_calls":0,
            "timestamps":"normalized_to_import_time",
            "note":"Visible message text may contain sensitive information. No account, tool or workspace state is imported."})
    }
}
fn prepare(source: &Path, id: &str, dest: &Path) -> io::Result<Plan> {
    if !source.is_absolute() || !dest.is_absolute()
        || source.components().any(|x| matches!(x, Component::ParentDir))
        || dest.components().any(|x| matches!(x, Component::ParentDir))
        || dest.starts_with(source) || source.starts_with(dest) {
        return Err(reject("use distinct absolute snapshot and fresh destination paths"));
    }
    let src = legacy_store::root(source).map_err(io::Error::other)?;
    if sessions::import_marker(&src)? != MARKER {
        return Err(reject("source must be an explicitly marked detached snapshot"));
    }
    let parent_path = dest.parent().ok_or_else(|| reject("missing destination parent"))?;
    let leaf = dest.file_name().ok_or_else(|| reject("missing destination name"))?;
    let parent = legacy_store::root(parent_path).map_err(io::Error::other)?;
    match parent.symlink_metadata(leaf) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        _ => return Err(reject("destination already exists or cannot be checked")),
    }
    let files = sessions::import_files(&src, id)?;
    let [session, meta, transcript, journal] = &files;
    let parse = |raw: &[u8]| serde_json::from_slice::<Value>(raw).map_err(|_| reject("invalid snapshot JSON"));
    let data = parse(session)?;
    let m = parse(meta)?;
    if data["id"] != id || !matches!(m["status"].as_str(), Some("idle" | "replied"))
        || !matches!(m["transcript_edit_pending"], Value::Null | Value::Bool(false))
        || !matches!(m["native_active_turn"], Value::Null | Value::Bool(false))
        || m["transcript_sha"].as_str() != Some(&format!("{:x}", Sha256::digest(transcript))) {
        return Err(reject("snapshot identity, finalized status or transcript digest mismatch"));
    }
    let tx = parse(transcript)?;
    let raw_items = tx["items"].as_array().ok_or_else(|| reject("missing transcript items"))?;
    let mut items = Vec::new();
    for item in raw_items {
        // Legacy responses can contain model reasoning and harness status-line
        // notes even in purely conversational sessions. Never adopt either.
        if item["type"] == "reasoning" && item["role"].is_null() {
            continue;
        }
        if matches!(item["role"].as_str(), Some("developer" | "user")) {
            let role = item["role"].as_str().unwrap_or("");
            if let Ok(note) = text(&item["content"], role)
                && note.starts_with("[harness] turn ")
                && note.contains(" | context ")
                && note.contains(" tokens | total in ")
                && note.ends_with(" min elapsed")
                && !note.contains('\n')
            {
                continue;
            }
        }
        items.push(item);
    }
    if items.is_empty() || items.len() % 2 != 0 || items.len() > MAX_TURNS * 2 {
        return Err(reject("invalid or oversized turn sequence"));
    }
    let mut turns = Vec::new();
    for pair in items.chunks_exact(2) {
        for (item, role) in pair.iter().zip(["user","assistant"]) {
            if item["role"] != role || item.get("type").is_some_and(|x| x != "message")
                || item.get("tool_calls").is_some_and(|x| !x.is_null() && x.as_array().is_none_or(|a| !a.is_empty())) {
                return Err(reject("history contains unsupported roles or tool calls"));
            }
        }
        let u = text(&pair[0]["content"], "user")?;
        let a = text(&pair[1]["content"], "assistant")?;
        if u.trim() != u {
            return Err(reject("message whitespace cannot be losslessly committed"));
        }
        turns.push((u,a));
    }
    // Journal cross-check rejects queued/steered, edited, interrupted, image,
    // tool-bearing, and incomplete histories instead of silently dropping them.
    if !journal.ends_with(b"\n") {
        return Err(reject("journal has an incomplete trailing record"));
    }
    let mut visible = Vec::new();
    for raw in  journal[..journal.len()-1].split(|b| *b == b'\n') {
        let v = parse(raw)?;
        match v["kind"].as_str() {
            Some("user") if (v["images"].is_null() || v["images"].as_u64() == Some(0))
                && v["queued"] != true && v["steered"] != true && v["context_only"] != true =>
                visible.push(("user",text(&v["text"],"user")?)),
            Some("assistant") => visible.push(("assistant",text(&v["text"],"assistant")?)),
            // These are not copied and are allowed only as noncontent telemetry.
            Some("model_call") if v["status"] == "completed" && v["purpose"].is_null() => (),
            Some("reasoning") => (),
            Some("turn_end" | "finish") if matches!(v["status"].as_str(),Some("replied" | "done")) => (),
            _ => return Err(reject("journal contains unsupported or unfinished activity")),
        }
        if visible.len() > MAX_TURNS * 2 { return Err(reject("too many journal messages")); }
    }
    let expected = turns.iter().flat_map(|(u,a)| [("user",u),("assistant",a)]).collect::<Vec<_>>();
    if visible.len() != expected.len() || visible.iter().zip(expected).any(|((r,t),(er,et))| *r != er || t != et) {
        return Err(reject("journal and transcript message sequences differ"));
    }
    let mut hash = Sha256::new();
    hash.update(b"threadcrest-offline-import-v1");
    for bytes in [source.as_os_str().as_encoded_bytes(), id.as_bytes(), dest.as_os_str().as_encoded_bytes()]
        .into_iter().chain(files.iter().map(Vec::as_slice)) {
        hash.update((bytes.len() as u64).to_be_bytes());
        hash.update(bytes);
    }
    Ok(Plan{source_id:id.into(),hash:format!("{:x}",hash.finalize()),turns,parent,parent_path:parent_path.into(),leaf:leaf.into()})
}

pub fn plan(source: &Path, id: &str, dest: &Path) -> io::Result<Value> {
    Ok(prepare(source,id,dest)?.summary())
}

#[cfg(target_os="linux")]
pub fn adopt(source: &Path, id: &str, dest: &Path, digest: &str) -> io::Result<Value> {
    let p = prepare(source,id,dest)?;
    if p.hash != digest { return Err(reject("snapshot or destination changed since review")); }
    let stage = tempfile::Builder::new().prefix(".threadcrest-import-").tempdir_in(&p.parent_path)?;
    let new_id;
    {
        let mut lab = Lab::open(stage.path())?;
        new_id = lab.create()?;
        for (u,a) in &p.turns {
            lab.submit_response(&new_id,u,&json!({"response":{"status":"completed","usage":null},
                "digest":{"calls":[],"text":a,"kept":[{"role":"assistant","content":a}]}}))?;
        }
    }
    let mut receipt = p.summary();
    receipt["native_session"] = json!(new_id);
    // Stage is private, and all output is inert native lab state.
    std::fs::write(stage.path().join("native-import-receipt.json"),serde_json::to_vec_pretty(&receipt).map_err(io::Error::other)?)?;
    if prepare(source,id,dest)?.hash != digest {
        return Err(reject("snapshot changed during import"));
    }
    let stage_name = stage.path().file_name().ok_or_else(|| reject("invalid staging directory"))?;
    rustix::fs::renameat_with(&p.parent,stage_name,&p.parent,&p.leaf,rustix::fs::RenameFlags::NOREPLACE)?;
    // The name no longer exists at the staging path; do not delete any later occupant.
    let _ = stage.keep();
    Ok(receipt)
}
#[cfg(not(target_os="linux"))]
pub fn adopt(_: &Path, _: &str, _: &Path, _: &str) -> io::Result<Value> {
    Err(reject("atomic offline adoption currently requires Linux"))
}
