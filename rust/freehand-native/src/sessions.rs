//! Read-only session snapshots in FreeHand's on-disk format.
//! No settings/config/credential readers. All files resolve beneath an explicit directory capability.
use cap_fs_ext::{DirExt, FollowSymlinks, OpenOptionsFollowExt};
use cap_std::{
    ambient_authority,
    fs::{Dir, OpenOptions},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::{self, Read},
    path::Path,
    time::UNIX_EPOCH,
};

const MAX_JSON: u64 = 64_000_000;
const MAX_JOURNAL: u64 = 64_000_000;
const MAX_IMAGE: u64 = 20_000_000;
const MAX_SESSIONS: usize = 10_000;
const LINES: usize = 420;
const BYTES: usize = 512 * 1024;
const TURNS: usize = 32;

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}
fn unsupported(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, message)
}
pub fn valid_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 160
        && s != "."
        && s != ".."
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
}
fn snapshot_dir(parent: &Dir, name: &str) -> io::Result<Dir> {
    let dir = parent.open_dir_nofollow(name)?;
    #[cfg(unix)]
    {
        use cap_std::fs::MetadataExt;
        if dir.dir_metadata()?.dev() != parent.dir_metadata()?.dev() {
            return Err(invalid("snapshot directory crosses a device boundary"));
        }
    }
    Ok(dir)
}
fn read_file(dir: &Dir, file: &str, max: u64) -> io::Result<(Vec<u8>, f64)> {
    if !dir.symlink_metadata(file)?.is_file() {
        return Err(invalid("not a regular snapshot file"));
    }
    let mut opts = OpenOptions::new();
    opts.read(true).follow(FollowSymlinks::No);
    #[cfg(unix)]
    {
        use cap_std::fs::OpenOptionsExt;
        opts.custom_flags(rustix::fs::OFlags::NONBLOCK.bits() as i32);
    }
    let f = dir.open_with(file, &opts)?;
    let info = f.metadata()?;
    if !info.is_file() || info.len() > max {
        return Err(invalid("snapshot file exceeds limit or is not regular"));
    }
    #[cfg(unix)]
    {
        use cap_std::fs::MetadataExt;
        if info.nlink() != 1 || info.dev() != dir.dir_metadata()?.dev() {
            return Err(invalid("snapshot file crosses its approved scope"));
        }
    }
    let mtime = info
        .modified()?
        .into_std()
        .duration_since(UNIX_EPOCH)
        .map_or_else(|e| -e.duration().as_secs_f64(), |d| d.as_secs_f64());
    let mut raw = Vec::new();
    f.take(max + 1).read_to_end(&mut raw)?;
    if raw.len() as u64 > max {
        return Err(invalid("snapshot file exceeds limit"));
    }
    Ok((raw, mtime))
}
/// Explicitly selected detached snapshot. Never enumerate other sessions
/// or read configuration, credentials, tool output files, or project paths.
pub(crate) fn import_files(root: &Dir, id: &str) -> io::Result<[Vec<u8>; 4]> {
    if !valid_id(id) {
        return Err(invalid("invalid snapshot session ID"));
    }
    let session = snapshot_dir(root, id)?;
    let state = snapshot_dir(&session, ".state")?;
    let log = snapshot_dir(&session, "log")?;
    // An unresolved native transaction is not an importable session.
    for name in ["native-turn.pending.json", "native-agent-turn.json"] {
        match state.symlink_metadata(name) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            _ => return Err(invalid("snapshot has unresolved native state")),
        }
    }
    Ok([
        read_file(&session, "session.json", 256_000)?.0,
        read_file(&state, "meta.json", 256_000)?.0,
        read_file(&session, "transcript.json", 8_000_000)?.0,
        read_file(&log, "journal.jsonl", 8_000_000)?.0,
    ])
}
/// Optional explicit export from Workbench's "Export current draft" command.
pub(crate) fn import_draft(root: &Dir, id: &str) -> io::Result<Option<Vec<u8>>> {
    if !valid_id(id) {
        return Err(invalid("invalid snapshot session ID"));
    }
    let dir = snapshot_dir(root, id)?;
    match dir.symlink_metadata("draft.json") {
        Ok(_) => Ok(Some(read_file(&dir, "draft.json", 1_000_000)?.0)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}
/// Read only the explicit per-session historical image approval manifest.
pub(crate) fn import_image_approval(root: &Dir, id: &str) -> io::Result<Option<Vec<u8>>> {
    if !valid_id(id) {
        return Err(invalid("invalid snapshot session ID"));
    }
    let dir = snapshot_dir(root, id)?;
    match dir.symlink_metadata("import-images.json") {
        Ok(_) => Ok(Some(read_file(&dir, "import-images.json", 16_000)?.0)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}
/// An original freehand-image reference is exactly a hash-named regular file;
/// never read source project paths, numbered picture paths or arbitrary names.
pub(crate) fn import_image_blob(root: &Dir, id: &str, digest: &str) -> io::Result<Vec<u8>> {
    if !valid_id(id) || !crate::image_import::digest_name(digest) {
        return Err(invalid("invalid historical image reference"));
    }
    let session = snapshot_dir(root, id)?;
    let blobs = snapshot_dir(&session, "image-blobs")?;
    Ok(read_file(&blobs, digest, crate::pictures::MAX_TOTAL as u64)?.0)
}
pub(crate) fn import_marker(root: &Dir) -> io::Result<Vec<u8>> {
    Ok(read_file(root, ".threadcrest-detached-snapshot-v1", 64)?.0)
}
fn optional_file(dir: &Dir, file: &str, max: u64) -> io::Result<Option<(Vec<u8>, f64)>> {
    match read_file(dir, file, max) {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}
fn optional_json(dir: &Dir, file: &str) -> io::Result<(Value, f64)> {
    Ok(match optional_file(dir, file, MAX_JSON)? {
        Some((raw, ts)) => (serde_json::from_slice(&raw).unwrap_or(Value::Null), ts),
        None => (Value::Null, 0.0),
    })
}
fn truth(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}
fn number(v: &Value) -> Option<f64> {
    v.as_f64()
        .or_else(|| v.as_str()?.trim().parse().ok())
        .or_else(|| v.as_bool().map(|b| if b { 1.0 } else { 0.0 }))
        .filter(|n| n.is_finite())
}
fn int(v: &Value) -> i64 {
    number(v).unwrap_or(0.0) as i64
}
fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "None".into(),
        Value::Bool(b) => {
            if *b {
                "True".into()
            } else {
                "False".into()
            }
        }
        _ => v.to_string(),
    }
}
fn text_field(v: &Value, k: &str) -> String {
    v.get(k).map_or(String::new(), text)
}
fn or_text(v: &Value, k: &str) -> String {
    v.get(k).filter(|v| truth(v)).map_or(String::new(), text)
}
fn or_value(v: &Value, k: &str, default: Value) -> Value {
    v.get(k).filter(|v| truth(v)).cloned().unwrap_or(default)
}
fn project(v: &Value) -> Value {
    v.get("project").unwrap_or(&v["cwd"]).clone()
}
fn leaf(p: &str) -> &str {
    Path::new(p)
        .file_name()
        .and_then(|x| x.to_str())
        .unwrap_or(p)
}
fn user_text(s: &str) -> io::Result<String> {
    let value =
        journal_text_rs::port::user_text(json!(s)).map_err(|_| invalid("Invalid journal text"))?;
    value
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| invalid("Invalid journal text"))
}
fn comma(n: i64) -> String {
    let raw = n.unsigned_abs().to_string();
    let mut r = String::new();
    if n < 0 {
        r.push('-');
    }
    for (i, c) in raw.chars().enumerate() {
        if i > 0 && (raw.len() - i).is_multiple_of(3) {
            r.push(',');
        }
        r.push(c);
    }
    r
}
fn clip(s: &str, max: usize) -> String {
    let n = s.chars().count();
    if n <= max {
        return s.to_owned();
    }
    let left: String = s.chars().take(max / 2).collect();
    let right: String = s.chars().skip(n - max / 2).collect();
    format!(
        "{left}\n… {} characters …\n{right}",
        comma((n - max) as i64)
    )
}
#[derive(Clone, Debug)]
struct Row {
    id: String,
    metadata: Value,
    meta: Value,
    row: Value,
    listed: bool,
}

pub struct Sessions {
    root: Dir,
    rows: Vec<Row>,
}
impl Sessions {
    pub fn open(path: &Path) -> io::Result<Self> {
        let root = Dir::open_ambient_dir(path, ambient_authority())?;
        Self::from_dir(root)
    }
    pub(crate) fn from_dir(root: Dir) -> io::Result<Self> {
        let mut rows = Vec::new();
        for (index, entry) in root.entries()?.enumerate() {
            if index >= MAX_SESSIONS {
                return Err(invalid("too many entries in session snapshot"));
            }
            let entry = entry?;
            let Some(id) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if !valid_id(&id) || !entry.file_type()?.is_dir() {
                continue;
            }
            let dir = snapshot_dir(&root, &id)?;
            let (data, session_ts) = optional_json(&dir, "session.json")?;
            if !data.is_object() || data["id"].as_str() != Some(&id) {
                continue;
            }
            let (meta, meta_ts) = match snapshot_dir(&dir, ".state") {
                Ok(d) => optional_json(&d, "meta.json")?,
                Err(e) if e.kind() == io::ErrorKind::NotFound => (Value::Null, 0.0),
                Err(e) => return Err(e),
            };
            let meta = if meta.is_object() { meta } else { json!({}) };
            let updated = if truth(&meta) { meta_ts } else { session_ts };
            let (messages, _) = optional_json(&dir, "messages.json")?;
            let last = messages
                .as_array()
                .and_then(|a| a.last())
                .and_then(|v| number(&v["time"]));
            let has_messages = last.is_some();
            let asked = last.filter(|v| *v != 0.0).unwrap_or(updated);
            let calls = meta.get("turn").cloned().unwrap_or(json!(0));
            let listed = truth(&calls)
                || has_messages
                || data["native_git_binding"].as_str().is_some()
                || data["native_listed"] == true;
            let title = if truth(&data["title"]) {
                data["title"].clone()
            } else {
                let (raw, _) = optional_json(&dir, "transcript.json")?;
                crate::inspect_history(raw).map_err(|_|invalid("transcript cannot be read"))?["title"].clone()
            };
            let folder = project(&data);
            let row = json!({"id":id,"title":title,"updated":updated,"asked":asked,
                "project":folder.as_str().map(leaf).unwrap_or("No project"),
                "branch":or_value(&data["worktree"],"branch",json!("")),"calls":calls,"busy":false,
                "question_count":0,"pinned":truth(&data["pinned"]),"archived":truth(&data["archived"])});
            rows.push(Row {
                id,
                metadata: data,
                meta,
                row,
                listed,
            });
        }
        rows.sort_by(|a, b| {
            number(&b.row["asked"])
                .unwrap_or(0.0)
                .total_cmp(&number(&a.row["asked"]).unwrap_or(0.0))
        });
        Ok(Self { root, rows })
    }
    pub fn contains(&self, id: &str) -> bool {
        self.rows.iter().any(|r| r.id == id)
    }
    fn get(&self, id: &str) -> io::Result<&Row> {
        self.rows
            .iter()
            .find(|r| r.id == id)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "No such session."))
    }
    pub fn state(&self, id: &str) -> io::Result<Value> {
        let row = self.get(id)?;
        let dir = snapshot_dir(&self.root, id)?;
        let (data, _) = optional_json(&dir, "transcript.json")?;
        let items = crate::inspect_history(data)
            .map_err(|_| invalid("transcript cannot be read"))?["items"]
            .as_array()
            .map_or(0, Vec::len);
        let m = &row.meta;
        Ok(
            json!({"id":id,"title":row.row["title"],"cwd":row.metadata["cwd"],"project":project(&row.metadata),
            "busy":false,"stopping":false,"elsewhere":false,"pinned":row.row["pinned"],"archived":row.row["archived"],
            "model":null,"reasoning_effort":null,"efforts":[],"provider":"offline-snapshot","models_scope":"offline-snapshot",
            "connection":"current","service":"Read-only session snapshot","context_tokens":or_value(m,"last_context_tokens",json!(0)),
            "context_window":null,"context_share":null,"cost":"","model_calls":or_value(m,"model_calls",json!(0)),
            "commands":or_value(m,"bash_calls",json!(0)),"items":items,"steer":false,"undo_off":true,
            "queued":[],"questions":[],"queued_messages":[],"pending":{},"progress_updates":false,"next_question":false,"image_max_bytes":0}),
        )
    }
    pub fn overview(&self, query: &std::collections::HashMap<String, String>) -> Value {
        self.overview_projects(query, &BTreeMap::new(), &[], &[])
    }
    pub(crate) fn overview_projects(
        &self,
        query: &std::collections::HashMap<String, String>,
        approved: &BTreeMap<String, bool>,
        added: &[String],
        hidden: &[String],
    ) -> Value {
        let mut groups: Vec<(Option<String>, Vec<Value>, usize)> = vec![(None, vec![], 0)];
        for r in &self.rows {
            if !r.listed || !truth(&r.metadata["interactive"]) {
                continue;
            }
            let p = project(&r.metadata).as_str().map(str::to_owned);
            let i = groups.iter().position(|g| g.0 == p).unwrap_or_else(|| {
                groups.push((p, vec![], 0));
                groups.len() - 1
            });
            if truth(&r.row["archived"]) {
                groups[i].2 += 1;
            } else {
                groups[i].1.push(r.row.clone());
            }
        }
        // Empty projects are listed after projects with conversations. An explicitly
        // selected valid project always stays visible, even when hidden.
        for path in query
            .get("cwd")
            .filter(|p| approved.get(*p) == Some(&true))
            .into_iter()
            .chain(added.iter())
        {
            if !groups.iter().any(|g| g.0.as_ref() == Some(path)) {
                groups.push((Some(path.clone()), vec![], 0));
            }
        }
        let selected = query
            .get("cwd")
            .filter(|p| groups.iter().any(|g| g.0.as_ref() == Some(p)))
            .cloned();
        let every = query
            .get("all")
            .map_or(vec![], |v| v.lines().collect::<Vec<_>>());
        let limit = query
            .get("projects")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(60)
            .max(1);
        let group = |path: &Option<String>, rs: &[Value], archived: usize| {
            let mut rows = rs.to_vec();
            rows.sort_by_key(|v| !truth(&v["pinned"]));
            let count = rows.len();
            let all = path
                .as_ref()
                .map_or(query.get("all_no_project").is_some_and(|s| s == "1"), |p| {
                    every.contains(&p.as_str())
                });
            if !all {
                rows.truncate(60);
            }
            // A copied snapshot cannot establish whether a recorded project still exists; do not touch those paths.
            let name = path.as_deref().map(leaf).unwrap_or("No project");
            json!({"path":path,"name":name,"missing":path.as_ref().is_some_and(|p|approved.get(p)!=Some(&true)),"sessions":rows,"count":count,"archived":archived})
        };
        let loose = group(&groups[0].0, &groups[0].1, groups[0].2);
        let mut projects: Vec<_> = groups[1..]
            .iter()
            .filter(|(p, _, _)| {
                p.as_ref()
                    .is_none_or(|p| !hidden.contains(p) || selected.as_ref() == Some(p))
            })
            .map(|(p, r, a)| group(p, r, *a))
            .collect();
        let names: Vec<_> = projects.iter().map(|g| text(&g["name"])).collect();
        for (i, g) in projects.iter_mut().enumerate() {
            if names.iter().filter(|n| **n == names[i]).count() > 1
                && let Some(parent) = Path::new(g["path"].as_str().unwrap())
                    .parent()
                    .and_then(Path::file_name)
                    .and_then(|p| p.to_str())
            {
                g["name"] = json!(format!("{parent}/{}", names[i]));
            }
        }
        let total = projects.len();
        let rows = selected.as_ref().map_or_else(
            || loose["sessions"].clone(),
            |p| {
                projects
                    .iter()
                    .find(|g| g["path"].as_str() == Some(p))
                    .map_or(json!([]), |g| g["sessions"].clone())
            },
        );
        let visible: Vec<_> = projects.iter().filter_map(|p| p["path"].as_str()).collect();
        let pinned: Vec<_> = self
            .rows
            .iter()
            .filter(|r| {
                r.listed
                    && truth(&r.metadata["interactive"])
                    && truth(&r.row["pinned"])
                    && !truth(&r.row["archived"])
                    && project(&r.metadata)
                        .as_str()
                        .is_none_or(|p| visible.contains(&p))
            })
            .map(|r| r.row.clone())
            .collect();
        projects.truncate(limit);
        json!({"version":crate::version(),"message_modes":[],"cwd":selected,"home":"","sessions":rows,"no_project":loose,"projects":projects,
            "projects_total":total,"pinned":pinned,"trust":null,"project":selected,"theme":"dark","show_thinking":"full","ready":false,"git":false,
            "image_input_max":0,"image_max_bytes":0,"model":null,"models_scope":"offline-snapshot","connection":"current","connection_names":{},
            "service":"Read-only session snapshot","efforts":[],"default_efforts":[]})
    }

    pub(crate) fn sidebar(
        &self,
        query: &std::collections::HashMap<String, String>,
        overview: &Value,
    ) -> io::Result<Value> {
        let kind = query.get("kind").map(String::as_str).unwrap_or("");
        let mut rows:Vec<Value>=match kind {
            "projects"=>overview["projects"].as_array().unwrap().iter().map(|p|json!({"path":p["path"],"name":p["name"],"count":p["count"],"archived":p["archived"],"missing":p["missing"]})).collect(),
            "sessions" | "conversations"=>{
                let project_path=if kind=="sessions" {Some(query.get("path").filter(|p|!p.is_empty()).ok_or_else(||invalid("Project path required"))?.as_str())}else{None};
                let mut result:Vec<_>=self.rows.iter().filter(|r|r.listed&&truth(&r.metadata["interactive"])&&!truth(&r.row["archived"])&&project(&r.metadata).as_str()==project_path).map(|r|r.row.clone()).collect();
                result.sort_by_key(|r|!truth(&r["pinned"]));result
            },
            _=>return Err(invalid("Unknown sidebar list"))
        };
        let total = rows.len();
        let needle = query
            .get("q")
            .map_or("", String::as_str)
            .trim()
            .to_lowercase();
        if needle.chars().count() > 200 {
            return Err(invalid("Search is too long"));
        }
        let key = if kind == "projects" { "name" } else { "title" };
        rows.retain(|r| {
            r[key]
                .as_str()
                .unwrap_or("")
                .to_lowercase()
                .contains(&needle)
        });
        let matches = rows.len();
        let offset = query
            .get("offset")
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(0);
        let pages = query
            .get("pages")
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(1)
            .clamp(1, 20);
        Ok(
            json!({"rows":rows.into_iter().skip(offset).take(pages*60).collect::<Vec<_>>(),"total":total,"matches":matches}),
        )
    }
    pub(crate) fn trash_entries(&self) -> io::Result<Value> {
        Ok(
            json!({"items":self.rows.iter().map(|r|json!({"id":r.id,"title":r.row["title"],"cwd":r.metadata["cwd"],"updated":r.row["updated"]})).collect::<Vec<_>>(),"can_purge":false}),
        )
    }
    pub(crate) fn archived(&self, project_path: Option<&str>) -> Value {
        json!({"hits":self.rows.iter().filter(|r|r.listed&&truth(&r.metadata["interactive"]) && truth(&r.row["archived"])&&project(&r.metadata).as_str()==project_path).map(|r|r.row.clone()).collect::<Vec<_>>()})
    }
    pub(crate) fn search(&self, q: &str, overview: &Value) -> io::Result<Value> {
        let needle = q
            .trim()
            .chars()
            .take(200)
            .collect::<String>()
            .to_lowercase();
        if needle.is_empty() {
            return Ok(json!({"hits":[],"projects":[]}));
        }
        let mut hits = Vec::new();
        for row in self
            .rows
            .iter()
            .filter(|r| r.listed && truth(&r.metadata["interactive"]))
        {
            let mut line = String::new();
            if !["title", "project"].iter().any(|k| {
                row.row[*k]
                    .as_str()
                    .unwrap_or("")
                    .to_lowercase()
                    .contains(&needle)
            }) {
                let dir = snapshot_dir(&self.root, &row.id)?;
                let (raw, _) = optional_json(&dir, "transcript.json")?;
                let items =
                    crate::inspect_history(raw).map_err(|_| invalid("Invalid transcript"))?;
                let mut found = false;
                for it in items["items"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|i| matches!(i["role"].as_str(), Some("user" | "assistant")))
                {
                    let texts = if let Some(s) = it["content"].as_str() {
                        vec![s]
                    } else {
                        it["content"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|b| b["text"].as_str())
                            .collect()
                    };
                    for text in texts {
                        if let Some(ln) = text.lines().find(|l| l.to_lowercase().contains(&needle))
                        {
                            // Preserve Unicode boundaries in context; keep a compact excerpt around the hit.
                            let lower = ln.to_lowercase();
                            let pos = lower.find(&needle).unwrap_or(0);
                            let at = lower[..pos].chars().count();
                            let start = at.saturating_sub(40);
                            line = format!(
                                "{}{}",
                                if start > 0 { "…" } else { "" },
                                ln.chars().skip(start).take(120).collect::<String>()
                            );
                            found = true;
                            break;
                        }
                    }
                    if found {
                        break;
                    }
                }
                if !found {
                    continue;
                }
            }
            let mut hit = row.row.clone();
            hit["line"] = json!(line);
            hits.push(hit);
            if hits.len() == 40 {
                break;
            }
        }
        let projects = overview["projects"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| {
                p["missing"] != true
                    && p["name"]
                        .as_str()
                        .unwrap_or("")
                        .to_lowercase()
                        .contains(&needle)
            })
            .take(10)
            .map(|p| json!({"path":p["path"],"name":p["name"],"count":p["count"]}))
            .collect::<Vec<_>>();
        Ok(json!({"hits":hits,"projects":projects}))
    }
    pub fn image(&self, id: &str, name: &str) -> io::Result<(Vec<u8>, &'static str)> {
        self.get(id)?;
        let (stem, ext) = name
            .rsplit_once('.')
            .ok_or_else(|| invalid("Invalid image name"))?;
        if stem.len() != 4 || !stem.bytes().all(|c| c.is_ascii_digit()) {
            return Err(invalid("Invalid image name"));
        }
        let kind = match ext {
            "png" => "image/png",
            "jpg" => "image/jpeg",
            "gif" => "image/gif",
            "webp" => "image/webp",
            _ => return Err(invalid("Invalid image name")),
        };
        let dir = snapshot_dir(&snapshot_dir(&self.root, id)?, "images")?;
        let (bytes, _) = read_file(&dir, name, MAX_IMAGE)?;
        Ok((bytes, kind))
    }
    pub fn page(&self, id: &str, mode: &str, before: &str) -> io::Result<Value> {
        self.get(id)?;
        let d = snapshot_dir(&self.root, id)?;
        let log = match snapshot_dir(&d, "log") {
            Ok(l) => l,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return empty_history(before);
            }
            Err(e) => return Err(e),
        };
        let Some((raw, _)) = optional_file(&log, "journal.jsonl", MAX_JOURNAL)? else {
            return empty_history(before);
        };
        let raw = session_history_rs::port::journal_prefix(raw)
            .map_err(|_| invalid("Invalid journal"))?;
        let mut records = Vec::new();
        let mut turns: Vec<Turn> = Vec::new();
        let mut offset = 0;
        let mut images = 0usize;
        for line in raw.split_inclusive(|b| *b == b'\n') {
            let pos = offset;
            offset += line.len();
            let Ok(ev) = serde_json::from_slice::<Value>(line) else {
                continue;
            };
            if !ev.is_object() {
                continue;
            }
            if ev["kind"] == "user" {
                if !truth(&ev["context_only"]) && !truth(&ev["queued"]) {
                    turns.push(Turn {
                        offset: pos,
                        line: records.len(),
                        images,
                        preview: user_text(&text_field(&ev, "text"))?
                            .chars()
                            .take(240)
                            .collect(),
                        at: or_value(&ev, "ts", json!(0)),
                    });
                }
                images = images
                    .checked_add(int(&ev["images"]).max(0) as usize)
                    .ok_or_else(|| invalid("Invalid image count"))?;
            } else if ev["kind"] == "rewind" {
                turns.truncate(int(&ev["users"]).max(0) as usize);
            }
            records.push((pos, ev));
        }
        let end = if before.is_empty() {
            turns.len()
        } else {
            let n = before
                .split_once(':')
                .and_then(|(n, _)| n.parse::<usize>().ok())
                .ok_or_else(|| invalid("Invalid history cursor."))?;
            if n == 0 || n >= turns.len() || before != format!("{n}:{}", turns[n].offset) {
                return Err(io::Error::new(
                    io::ErrorKind::WouldBlock,
                    "Conversation changed. Reopen it to see earlier messages.",
                ));
            }
            n
        };
        let stop = if before.is_empty() {
            Turn {
                offset: raw.len(),
                line: records.len(),
                images,
                preview: String::new(),
                at: Value::Null,
            }
        } else {
            turns[end].clone()
        };
        let mut first = if mode == "recent" || mode == "sent" {
            end.saturating_sub(1)
        } else {
            0
        };
        while first > end.saturating_sub(TURNS) {
            let prev = &turns[first - 1];
            if stop.line - prev.line > LINES || stop.offset - prev.offset > BYTES {
                break;
            }
            first -= 1;
        }
        let start = if first == 0 {
            Turn {
                offset: 0,
                line: 0,
                images: 0,
                preview: String::new(),
                at: Value::Null,
            }
        } else {
            turns[first].clone()
        };
        let older = if first > 0 {
            json!(format!("{first}:{}", start.offset))
        } else {
            Value::Null
        };
        let previews = if before.is_empty() {
            json!(
                turns[..first]
                    .iter()
                    .map(|t| json!({"text":t.preview,"at":t.at}))
                    .collect::<Vec<_>>()
            )
        } else {
            json!([])
        };
        let records = records
            .into_iter()
            .filter(|(pos, _)| *pos >= start.offset && *pos < stop.offset)
            .map(|(_, v)| v);
        if mode == "sent" {
            let mut out: Vec<Value> = Vec::new();
            let mut starts: Vec<usize> = Vec::new();
            for ev in records {
                if ev["kind"] == "rewind" {
                    rewind(&mut out, &mut starts, int(&ev["users"]), first);
                }
                if ev["kind"] == "user" && !truth(&ev["context_only"]) {
                    if !truth(&ev["queued"]) {
                        starts.push(out.len());
                    }
                    out.push(json!(user_text(&text_field(&ev, "text"))?));
                }
            }
            return Ok(json!({"sent":out,"older":older}));
        }
        let history = render(records, &d, &log, first, start.images)?;
        Ok(json!({"history":history,"previews":previews,"older":older}))
    }
}

#[derive(Clone)]
struct Turn {
    offset: usize,
    line: usize,
    images: usize,
    preview: String,
    at: Value,
}
fn rewind(out: &mut Vec<Value>, starts: &mut Vec<usize>, n: i64, first: usize) {
    let n = n.saturating_sub(first as i64).max(0) as usize;
    if n < starts.len() {
        out.truncate(starts[n]);
        starts.truncate(n);
    }
}
fn picture_names(d: &Dir) -> io::Result<BTreeMap<usize, String>> {
    let dir = match snapshot_dir(d, "images") {
        Ok(v) => v,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(e) => return Err(e),
    };
    let mut pairs = Vec::new();
    for entry in dir.entries()? {
        let entry = entry?;
        let Some(s) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if !entry.file_type()?.is_file() {
            continue;
        }
        if let Some((num, ext)) = s.rsplit_once('.')
            && num.len() == 4
            && num.bytes().all(|b| b.is_ascii_digit())
            && matches!(ext, "png" | "jpg" | "gif" | "webp")
        {
            pairs.push((num.parse::<usize>().unwrap(), s));
        }
    }
    pairs.sort();
    Ok(pairs.into_iter().collect())
}
fn render(
    records: impl Iterator<Item = Value>,
    d: &Dir,
    log: &Dir,
    first: usize,
    offset: usize,
) -> io::Result<Vec<Value>> {
    let pictures = picture_names(d)?;
    let mut next = offset + 1;
    let mut out = Vec::<Value>::new();
    let mut starts = Vec::<usize>::new();
    let mut pending: Option<Value> = None;
    for ev in records {
        let kind = ev["kind"].as_str().unwrap_or("");
        if matches!(
            kind,
            "user" | "interrupt" | "assistant" | "rewind" | "tool_call"
        ) && let Some(call) = pending.take()
            && let Some(item) = tool(call, None, kind == "interrupt", log)?
        {
            out.push(item);
        }
        let item = match kind {
            "user" => {
                let n = int(&ev["images"]).max(0) as usize;
                let end = next
                    .checked_add(n)
                    .ok_or_else(|| invalid("Invalid image count"))?;
                let names: Vec<_> = pictures.range(next..end).map(|(_, p)| p).collect();
                next = end;
                if truth(&ev["context_only"]) {
                    json!({"type":"shared","text":clip(&text_field(&ev,"text"),20000)})
                } else {
                    let queued = truth(&ev["queued"]);
                    let mut item = json!({"type":"user","text":user_text(&text_field(&ev,"text"))?,"queued":queued,"images":n,"at":ev["ts"],"pictures":names});
                    if !queued {
                        item["n"] = json!(first + starts.len());
                        starts.push(out.len());
                    }
                    item
                }
            }
            "assistant" => {
                let mut text = text_field(&ev, "text");
                if text.chars().count() == 4000 {
                    let key = text.clone();
                    let (transcript, _) = optional_json(d, "transcript.json")?;
                    let items = session_history_rs::port::transcript_items(transcript)
                        .map_err(|_| invalid("Invalid transcript"))?;
                    for item in items {
                        if item["role"] != "assistant" {
                            continue;
                        }
                        if let Some(parts) = item["content"].as_array() {
                            let whole: String = parts
                                .iter()
                                .filter(|p| p.is_object())
                                .map(|p| or_text(p, "text"))
                                .collect();
                            if whole.chars().count() > 4000 && whole.starts_with(&key) {
                                text = whole;
                            }
                        }
                    }
                }
                json!({"type":"assistant","text":text,"at":ev["ts"],"turn":ev["turn"]})
            }
            "reasoning" => json!({"type":"thought","text":text_field(&ev,"text"),"at":ev["ts"]}),
            "turn_end" => {
                json!({"type":"turn_end","status":ev["status"],"summary":ev.get("summary").cloned().unwrap_or(json!("")),"at":ev["ts"],"turn":ev["turn"]})
            }
            "interrupt" => {
                if let Some(last) = out.last_mut()
                    && last["type"] == "assistant"
                {
                    last["cut"] = json!(true);
                }
                json!({"type":"interrupt","at":ev["ts"]})
            }
            "turn_resume" => json!({"type":"turn_resume","at":ev["ts"]}),
            "refusal" => json!({"type":"turn_end","status":"stopped_refusal","summary":""}),
            "changes" => {
                json!({"type":"changes","files":or_value(&ev,"files",json!([])),"commit":ev["commit"],"to":ev["to"]})
            }
            "rewind" => {
                rewind(&mut out, &mut starts, int(&ev["users"]), first);
                continue;
            }
            "imported_tool" => crate::history_import::tool_view(&ev)?,
            "tool_call" => {
                if ev["tool"] == "finish" {
                    let args = args(&ev)?;
                    json!({"type":"finish","summary":text_field(&args,"summary"),"at":ev["ts"]})
                } else {
                    pending = Some(ev);
                    continue;
                }
            }
            "tool_result" => {
                if pending.as_ref().is_some_and(|p| p["tool"] == ev["tool"])
                    && let Some(item) = tool(pending.take().unwrap(), Some(ev), false, log)?
                {
                    out.push(item);
                }
                continue;
            }
            "compaction" | "compaction_failed" => {
                let note = if truth(&ev["error"]) {
                    format!("Context compaction skipped: {}", text(&ev["error"]))
                } else {
                    format!(
                        "Context compacted: {} → ~{} tokens; original transcript archived",
                        comma(int(&ev["tokens_before"])),
                        comma(int(&ev["estimated_tokens_after"]))
                    )
                };
                json!({"type":"compaction","note":note})
            }
            "transcript_edit" => edit_event(&ev)?,
            _ => continue, // same non-display journal kinds as the Python timeline
        };
        out.push(item);
    }
    if let Some(call) = pending
        && let Some(item) = tool(call, None, false, log)?
    {
        out.push(item);
    }
    Ok(out)
}
fn args(call: &Value) -> io::Result<Value> {
    let raw = or_text(call, "args");
    if raw.is_empty() {
        return Ok(json!({}));
    }
    match serde_json::from_str::<Value>(&raw) {
        Ok(v) => Ok(if v.is_object() { v } else { json!({}) }),
        Err(_) => Err(unsupported(
            "Legacy clipped tool arguments require transcript restoration",
        )),
    }
}
fn tool(call: Value, result: Option<Value>, stopped: bool, log: &Dir) -> io::Result<Option<Value>> {
    let name = call["tool"].as_str().unwrap_or("");
    // Explicit synthetic lab records have no file/output paths and never invoke real tools.
    if call["fixture"] == true {
        let args = args(&call)?;
        let done = result.is_some();
        let r = result.unwrap_or(Value::Null);
        return Ok(Some(
            json!({"type":"tool","name":name,"args":args,"done":done,
            "ok":done&&r["error"]==false,"status":if !done{"no result"}else if let Some(status)=r["process"]["status"].as_str(){status}else if r["execution_unknown"]==true{"unknown outcome"}else if r["executed"]==true{"fixture"}else{"not run"},
            "at":r["ts"],"output":clip(&text_field(&r,"result"),20000)}),
        ));
    }
    if !matches!(
        name,
        "bash" | "apply_patch" | "view_image" | "request_user_input"
    ) {
        return Ok(None);
    }
    let args = args(&call)?;
    let done = result.is_some();
    let r = result.unwrap_or(Value::Null);
    let mut entry = json!({"type":"tool","name":name,"args":args,"done":done,"ok":true,"status":"","at":r["ts"]});
    if !done {
        entry["ok"] = json!(false);
        entry["status"] = json!(if stopped { "stopped" } else { "no result" });
    } else if name == "bash" {
        let took = format!("{:.1}s", number(&r["duration_s"]).unwrap_or(0.0));
        let ok = r["exit_code"].as_i64() == Some(0) && !truth(&r["killed"]);
        entry["ok"] = json!(ok);
        entry["status"] = json!(if truth(&r["killed"]) {
            format!("killed after {took}")
        } else if ok {
            took
        } else {
            format!("exit {} · {took}", text(&r["exit_code"]))
        });
        // Only accept the recorded output's filename within this session's log/outputs directory.
        let path = or_text(&r, "output");
        let basename = leaf(&path);
        let mut body = String::new();
        if valid_id(basename)
            && path.replace('\\', "/").contains("/log/outputs/")
            && let Ok(outputs) = snapshot_dir(log, "outputs")
            && let Some((raw, _)) = optional_file(&outputs, basename, MAX_JSON)?
        {
            let content = String::from_utf8_lossy(&raw);
            let prefix = args["command"].as_str().map(|c| format!("$ {c}\n"));
            body = prefix
                .as_ref()
                .and_then(|p| content.strip_prefix(p))
                .unwrap_or_else(|| {
                    content
                        .split_once('\n')
                        .map_or(content.as_ref(), |(_, r)| r)
                })
                .trim_end_matches('\n')
                .to_owned();
        }
        entry["output"] = json!(clip(&body, 20000));
    } else if name == "request_user_input" {
        let result = text_field(&r, "result");
        let (status, output) = match serde_json::from_str::<Value>(&result) {
            Err(_) => ("".to_owned(), result),
            Ok(v) if v["status"] == "pending" => {
                ("Asked".into(), "Sent to the conversation".into())
            }
            Ok(v) if v["status"] == "skipped" => ("Skipped".into(), "Skipped".into()),
            Ok(v) => (
                "Answered".into(),
                v["answers"]
                    .as_array()
                    .ok_or_else(|| invalid("Invalid question receipt"))?
                    .iter()
                    .map(|a| format!("{} → {}", text(&a["question"]), text(&a["answer"])))
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
        };
        entry["status"] = json!(status);
        entry["output"] = json!(output);
    }
    Ok(Some(entry))
}

fn kfmt(n: f64) -> String {
    if n >= 1_000_000.0 {
        format!("{:.1}M", n / 1_000_000.0)
    } else if n >= 1000.0 {
        format!("{:.1}K", n / 1000.0)
    } else {
        format!("{}", n as i64)
    }
}
fn edit_event(ev: &Value) -> io::Result<Value> {
    let viewed = ev["viewed"].as_array().filter(|a| !a.is_empty());
    let mut out = if let Some(images) = viewed {
        let sizes: Vec<_> = images
            .iter()
            .take(3)
            .map(|v| {
                if truth(&v["w"]) {
                    format!("{}×{}", text(&v["w"]), text(&v["h"]))
                } else {
                    format!("{} KB", text(&v.get("kb").cloned().unwrap_or(json!(0))))
                }
            })
            .collect();
        let mut shown = sizes.join(", ");
        if images.len() > 3 {
            shown.push_str(&format!(", +{}", images.len() - 3));
        }
        json!({"type":"context_edit","viewed":true,"note":format!("{} image{} · {shown}",images.len(),if images.len()==1{""}else{"s"})})
    } else {
        let before = int(&ev["tokens_before"]);
        let mut note = if before != 0 && !ev["tokens_after_est"].is_null() {
            let after = number(&ev["tokens_after_est"])
                .ok_or_else(|| invalid("Invalid context token count"))?;
            format!(
                "{} → ≈{} tokens ({:+.0}%)",
                kfmt(before as f64),
                kfmt(after),
                100.0 * (after - before as f64) / before as f64
            )
        } else {
            format!(
                "{} → {} items",
                text(&ev["items_before"]),
                text(&ev["items_after"])
            )
        };
        let images = int(&ev["images_after"]).saturating_sub(int(&ev["images_before"]));
        if images != 0 {
            note.push_str(&format!(
                " · {images:+} image{}",
                if images.abs_diff(0) == 1 { "" } else { "s" }
            ));
        }
        json!({"type":"context_edit","you":ev["when"]=="between turns","note":note,
            "tokens_before":ev["tokens_before"],"tokens_after":ev["tokens_after_est"]})
    };
    if truth(&ev["previews"]) {
        out["previews"] = ev["previews"].clone();
    }
    Ok(out)
}

fn empty_history(before: &str) -> io::Result<Value> {
    if before.is_empty() {
        Ok(json!({"history":[],"older":null}))
    } else {
        Err(io::Error::new(
            io::ErrorKind::WouldBlock,
            "Conversation changed. Reopen it to see earlier messages.",
        ))
    }
}
