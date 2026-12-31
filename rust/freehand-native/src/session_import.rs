//! Explicit, offline and intentionally narrow adoption of finalized history.
//! The source is a manually detached snapshot; credentials, configuration,
//! workspace bindings, tool traces, and provider state are never transferred.
use crate::{lab::Lab, legacy_store, sessions};
use cap_std::fs::Dir;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    io,
    path::{Component, Path},
};

const MARKER: &[u8] = b"detached finalized session snapshot\n";
const MAX_TURNS: usize = 256;
const MAX_TEXT: usize = 128_000;
const MAX_DRAFT_TEXT: usize = 128_000;
const MAX_BATCH_SESSIONS: usize = 16;
const MAX_BATCH_TURNS: usize = 1024;
const MAX_BATCH_TEXT: usize = 8_000_000;
fn reject(reason: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}
fn text(v: &Value, role: &str) -> io::Result<String> {
    let value = if let Some(s) = v.as_str() {
        s.to_owned()
    } else {
        let a = v
            .as_array()
            .ok_or_else(|| reject("unsupported transcript content"))?;
        if a.len() != 1 {
            return Err(reject("only plain text messages are supported"));
        }
        let kind = a[0]["type"].as_str();
        if !matches!(
            (role, kind),
            ("user" | "developer", Some("input_text" | "text"))
                | ("assistant", Some("output_text" | "text"))
        ) {
            return Err(reject("non-text transcript block"));
        }
        a[0]["text"]
            .as_str()
            .ok_or_else(|| reject("invalid message text"))?
            .to_owned()
    };
    if value.trim().is_empty() || value.len() > MAX_TEXT || value.contains("<context>") {
        return Err(reject("empty, oversized or context-bearing message"));
    }
    Ok(value)
}
/// Only the original Workbench's exported text field is transferable. An
/// attachment cannot be silently discarded or interpreted as a path or URL.
fn draft_text(raw: &[u8]) -> io::Result<String> {
    let value: Value =
        serde_json::from_slice(raw).map_err(|_| reject("invalid exported draft JSON"))?;
    let fields = value
        .as_object()
        .ok_or_else(|| reject("invalid exported draft object"))?;
    if fields.len() != 3
        || !value["files"].as_array().is_some_and(Vec::is_empty)
        || !value["images"].as_array().is_some_and(Vec::is_empty)
    {
        return Err(reject(
            "only explicit text-only exported drafts are supported",
        ));
    }
    let text = value["text"]
        .as_str()
        .ok_or_else(|| reject("invalid draft text"))?;
    if text.len() > MAX_DRAFT_TEXT
        || text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    {
        return Err(reject("invalid or oversized draft text"));
    }
    Ok(text.to_owned())
}

struct Plan {
    source_id: String,
    hash: String,
    title: Option<String>,
    draft: Option<String>,
    turns: Vec<(String, String)>,
    parent: Dir,
    parent_path: std::path::PathBuf,
    leaf: std::ffi::OsString,
}
impl Plan {
    fn text_bytes(&self) -> usize {
        self.turns.iter().map(|(u, a)| u.len() + a.len()).sum()
    }

    fn draft_bytes(&self) -> usize {
        self.draft.as_ref().map_or(0, String::len)
    }

    fn summary(&self) -> Value {
        json!({"schema":1,"source_session":self.source_id,"digest":self.hash,
            "turns":self.turns.len(),"text_bytes":self.text_bytes(),"custom_title":self.title.is_some(),
            "draft_present":self.draft.is_some(),"draft_bytes":self.draft_bytes(),
            "mode":"offline_history_only","provider_bound":false,"model_calls":0,
            "timestamps":"normalized_to_import_time",
            "note":"Visible message text, titles and exported drafts may contain sensitive information. No account, tool or workspace state is imported."})
    }
}
fn prepare(source: &Path, id: &str, dest: &Path) -> io::Result<Plan> {
    if !source.is_absolute()
        || !dest.is_absolute()
        || source
            .components()
            .any(|x| matches!(x, Component::ParentDir))
        || dest.components().any(|x| matches!(x, Component::ParentDir))
        || dest.starts_with(source)
        || source.starts_with(dest)
    {
        return Err(reject(
            "use distinct absolute snapshot and fresh destination paths",
        ));
    }
    let src = legacy_store::root(source).map_err(io::Error::other)?;
    if sessions::import_marker(&src)? != MARKER {
        return Err(reject(
            "source must be an explicitly marked detached snapshot",
        ));
    }
    let parent_path = dest
        .parent()
        .ok_or_else(|| reject("missing destination parent"))?;
    let leaf = dest
        .file_name()
        .ok_or_else(|| reject("missing destination name"))?;
    let parent = legacy_store::root(parent_path).map_err(io::Error::other)?;
    match parent.symlink_metadata(leaf) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        _ => return Err(reject("destination already exists or cannot be checked")),
    }
    let files = sessions::import_files(&src, id)?;
    let draft_export = sessions::import_draft(&src, id)?;
    let draft = draft_export.as_deref().map(draft_text).transpose()?;
    let [session, meta, transcript, journal] = &files;
    let parse = |raw: &[u8]| {
        serde_json::from_slice::<Value>(raw).map_err(|_| reject("invalid snapshot JSON"))
    };
    let data = parse(session)?;
    let m = parse(meta)?;
    if data["id"] != id
        || !matches!(m["status"].as_str(), Some("idle" | "replied"))
        || !matches!(
            m["transcript_edit_pending"],
            Value::Null | Value::Bool(false)
        )
        || !matches!(m["native_active_turn"], Value::Null | Value::Bool(false))
        || m["transcript_sha"].as_str() != Some(&format!("{:x}", Sha256::digest(transcript)))
    {
        return Err(reject(
            "snapshot identity, finalized status or transcript digest mismatch",
        ));
    }
    let title = match &data["title"] {
        Value::Null => None,
        Value::String(s)
            if !s.is_empty()
                && s == s.trim()
                && s.chars().count() <= 200
                && !s.chars().any(char::is_control) =>
        {
            Some(s.clone())
        }
        Value::String(s) if s.is_empty() => None,
        _ => return Err(reject("unsupported custom session title")),
    };
    let tx = parse(transcript)?;
    let raw_items = tx["items"]
        .as_array()
        .ok_or_else(|| reject("missing transcript items"))?;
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
    for pair in items.as_chunks::<2>().0 {
        for (item, role) in pair.iter().zip(["user", "assistant"]) {
            if item["role"] != role
                || item.get("type").is_some_and(|x| x != "message")
                || item
                    .get("tool_calls")
                    .is_some_and(|x| !x.is_null() && x.as_array().is_none_or(|a| !a.is_empty()))
            {
                return Err(reject("history contains unsupported roles or tool calls"));
            }
        }
        let u = text(&pair[0]["content"], "user")?;
        let a = text(&pair[1]["content"], "assistant")?;
        if u.trim() != u {
            return Err(reject("message whitespace cannot be losslessly committed"));
        }
        turns.push((u, a));
    }
    // Journal cross-check rejects queued/steered, edited, interrupted, image,
    // tool-bearing, and incomplete histories instead of silently dropping them.
    if !journal.ends_with(b"\n") {
        return Err(reject("journal has an incomplete trailing record"));
    }
    let mut visible = Vec::new();
    for raw in journal[..journal.len() - 1].split(|b| *b == b'\n') {
        let v = parse(raw)?;
        match v["kind"].as_str() {
            Some("user")
                if (v["images"].is_null() || v["images"].as_u64() == Some(0))
                    && v["queued"] != true
                    && v["steered"] != true
                    && v["context_only"] != true =>
            {
                visible.push(("user", text(&v["text"], "user")?))
            }
            Some("assistant") => visible.push(("assistant", text(&v["text"], "assistant")?)),
            // These are not copied and are allowed only as noncontent telemetry.
            Some("model_call") if v["status"] == "completed" && v["purpose"].is_null() => (),
            Some("reasoning") => (),
            Some("turn_end" | "finish")
                if matches!(v["status"].as_str(), Some("replied" | "done")) => {}
            _ => {
                return Err(reject(
                    "journal contains unsupported or unfinished activity",
                ));
            }
        }
        if visible.len() > MAX_TURNS * 2 {
            return Err(reject("too many journal messages"));
        }
    }
    let expected = turns
        .iter()
        .flat_map(|(u, a)| [("user", u), ("assistant", a)])
        .collect::<Vec<_>>();
    if visible.len() != expected.len()
        || visible
            .iter()
            .zip(expected)
            .any(|((r, t), (er, et))| *r != er || t != et)
    {
        return Err(reject("journal and transcript message sequences differ"));
    }
    let mut hash = Sha256::new();
    hash.update(b"threadcrest-offline-import-v3");
    for bytes in [
        source.as_os_str().as_encoded_bytes(),
        id.as_bytes(),
        dest.as_os_str().as_encoded_bytes(),
    ]
    .into_iter()
    .chain(files.iter().map(Vec::as_slice))
    {
        hash.update((bytes.len() as u64).to_be_bytes());
        hash.update(bytes);
    }
    // Absence and a present empty export are distinct review decisions.
    if let Some(raw) = &draft_export {
        hash.update([1]);
        hash.update((raw.len() as u64).to_be_bytes());
        hash.update(raw);
    } else {
        hash.update([0]);
    }
    Ok(Plan {
        source_id: id.into(),
        hash: format!("{:x}", hash.finalize()),
        title,
        draft,
        turns,
        parent,
        parent_path: parent_path.into(),
        leaf: leaf.into(),
    })
}

pub fn plan(source: &Path, id: &str, dest: &Path) -> io::Result<Value> {
    Ok(prepare(source, id, dest)?.summary())
}

struct BatchPlan {
    plans: Vec<Plan>,
    hash: String,
}

impl BatchPlan {
    fn summary(&self) -> Value {
        json!({
            "schema": 1,
            "digest": self.hash,
            "sessions": self.plans.iter().map(Plan::summary).collect::<Vec<_>>(),
            "total_sessions": self.plans.len(),
            "total_turns": self.plans.iter().map(|p| p.turns.len()).sum::<usize>(),
            "total_text_bytes": self.plans.iter().map(Plan::text_bytes).sum::<usize>(),
            "total_draft_bytes": self.plans.iter().map(Plan::draft_bytes).sum::<usize>(),
            "mode": "offline_history_only",
            "provider_bound": false,
            "model_calls": 0,
            "timestamps": "normalized_to_import_time",
            "note": "Selected visible messages, valid custom titles and explicit text drafts are imported together; projects, flags, settings and credentials are not imported."
        })
    }
}

fn prepare_batch(source: &Path, ids: &[String], dest: &Path) -> io::Result<BatchPlan> {
    if ids.is_empty() || ids.len() > MAX_BATCH_SESSIONS {
        return Err(reject("select 1–16 explicit distinct session IDs"));
    }
    let mut sorted = ids.to_vec();
    sorted.sort_unstable();
    if sorted.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(reject("duplicate snapshot session ID"));
    }
    let mut plans = Vec::with_capacity(sorted.len());
    let mut turns = 0;
    let mut bytes = 0;
    let mut hash = Sha256::new();
    hash.update(b"threadcrest-offline-batch-import-v1");
    for id in &sorted {
        let p = prepare(source, id, dest)?;
        turns += p.turns.len();
        bytes += p.text_bytes();
        if turns > MAX_BATCH_TURNS || bytes > MAX_BATCH_TEXT {
            return Err(reject("selected sessions exceed the batch history limit"));
        }
        hash.update(p.hash.as_bytes());
        plans.push(p);
    }
    Ok(BatchPlan {
        plans,
        hash: format!("{:x}", hash.finalize()),
    })
}

pub fn plan_batch(source: &Path, ids: &[String], dest: &Path) -> io::Result<Value> {
    Ok(prepare_batch(source, ids, dest)?.summary())
}

#[cfg(target_os = "linux")]
fn write_session(lab: &mut Lab, p: &Plan) -> io::Result<String> {
    let id = lab.create()?;
    for (u, a) in &p.turns {
        lab.submit_response(
            &id,
            u,
            &json!({
                "response": {"status": "completed", "usage": null},
                "digest": {"calls": [], "text": a, "kept": [{"role":"assistant","content":a}]}
            }),
        )?;
    }
    if let Some(title) = &p.title {
        lab.edit_session_metadata(&id, "title", &json!({"title": title}))?;
    }
    Ok(id)
}

#[cfg(target_os = "linux")]
fn stage_and_publish(
    plans: &[Plan],
    mut receipt: Value,
    batch: bool,
    recheck: impl FnOnce() -> io::Result<()>,
) -> io::Result<Value> {
    use cap_fs_ext::DirExt;
    use std::io::Write;
    let p = plans
        .first()
        .ok_or_else(|| reject("no selected sessions"))?;
    use std::os::unix::fs::PermissionsExt;
    let stage = tempfile::Builder::new()
        .permissions(std::fs::Permissions::from_mode(0o700))
        .prefix(".threadcrest-import-")
        .tempdir_in(&p.parent_path)?;
    let mut adopted = Vec::new();
    {
        let mut lab = Lab::open(stage.path())?;
        let mut drafts = serde_json::Map::new();
        for plan in plans {
            let id = write_session(&mut lab, plan)?;
            if let Some(text) = &plan.draft
                && !text.is_empty()
            {
                drafts.insert(id.clone(), json!(text));
            }
            adopted.push(json!({"source_session": plan.source_id, "native_session": id}));
        }
        if !drafts.is_empty() {
            // Same durable Workbench state path as an ordinary typed draft.
            // Never append the text to history, queue it, or invoke a provider.
            lab.save_ui(&json!({
                "client": "native-import", "seq": 1,
                "changes": {"freehand.drafts": drafts}
            }))?;
        }
    }
    if batch {
        receipt["adopted_sessions"] = json!(adopted);
    } else {
        receipt["native_session"] = adopted[0]["native_session"].clone();
    }
    // Commit the receipt before publishing the isolated staged state.
    let mut file = std::fs::File::create(stage.path().join("native-import-receipt.json"))?;
    file.write_all(&serde_json::to_vec_pretty(&receipt).map_err(io::Error::other)?)?;
    file.sync_all()?;
    std::fs::File::open(stage.path())?.sync_all()?;
    recheck()?;
    let stage_name = stage
        .path()
        .file_name()
        .ok_or_else(|| reject("invalid staging directory"))?;
    // Require the directory capability and staged filesystem object to still agree.
    let expected = p.parent.open_dir_nofollow(stage_name)?.dir_metadata()?;
    let observed = legacy_store::root(stage.path())
        .map_err(io::Error::other)?
        .dir_metadata()?;
    use cap_std::fs::MetadataExt;
    if expected.dev() != observed.dev() || expected.ino() != observed.ino() {
        return Err(reject("staging directory changed during import"));
    }
    rustix::fs::renameat_with(
        &p.parent,
        stage_name,
        &p.parent,
        &p.leaf,
        rustix::fs::RenameFlags::NOREPLACE,
    )?;
    // The name no longer exists at the staging path; do not delete any later occupant.
    let _ = stage.keep();
    p.parent.open(".")?.sync_all()?;
    Ok(receipt)
}

#[cfg(target_os = "linux")]
pub fn adopt(source: &Path, id: &str, dest: &Path, digest: &str) -> io::Result<Value> {
    let p = prepare(source, id, dest)?;
    if p.hash != digest {
        return Err(reject("snapshot or destination changed since review"));
    }
    let receipt = p.summary();
    stage_and_publish(&[p], receipt, false, || {
        if prepare(source, id, dest)?.hash != digest {
            return Err(reject("snapshot changed during import"));
        }
        Ok(())
    })
}

#[cfg(target_os = "linux")]
pub fn adopt_batch(source: &Path, ids: &[String], dest: &Path, digest: &str) -> io::Result<Value> {
    let batch = prepare_batch(source, ids, dest)?;
    if batch.hash != digest {
        return Err(reject(
            "snapshot selection or destination changed since review",
        ));
    }
    stage_and_publish(&batch.plans, batch.summary(), true, || {
        if prepare_batch(source, ids, dest)?.hash != digest {
            return Err(reject("snapshot selection changed during import"));
        }
        Ok(())
    })
}

#[cfg(not(target_os = "linux"))]
pub fn adopt(_: &Path, _: &str, _: &Path, _: &str) -> io::Result<Value> {
    Err(reject("atomic offline adoption currently requires Linux"))
}

#[cfg(not(target_os = "linux"))]
pub fn adopt_batch(_: &Path, _: &[String], _: &Path, _: &str) -> io::Result<Value> {
    Err(reject("atomic offline adoption currently requires Linux"))
}
