//! Read-only commit graph for one explicitly chosen repository root.
//! The HTTP caller never selects a path, executable, revision expression or Git option.
#![forbid(unsafe_code)]
use cap_fs_ext::{DirExt, FollowSymlinks, OpenOptionsFollowExt};
use cap_std::{
    ambient_authority,
    fs::{Dir, OpenOptions},
};
use gitgraph_process_rs::{MAX_BYTES, read_workspace};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeSet, HashMap},
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::sync::Mutex;

type Result<T> = std::result::Result<T, GraphError>;
const MAX_COMMITS: usize = 1000;
const MAX_METADATA_ENTRIES: usize = 200_000;
const MAX_TAG_RESOLVES: usize = 256;
#[derive(Debug)]
pub struct GraphError {
    pub status: u16,
    pub code: &'static str,
    pub message: String,
}
impl GraphError {
    fn new(status: u16, message: impl Into<String>) -> Self {
        Self {
            status,
            code: "workbench",
            message: message.into(),
        }
    }
    fn stale() -> Self {
        Self {
            status: 409,
            code: "graph_stale",
            message: "History changed. Refresh the graph.".into(),
        }
    }
    fn from_git(e: gitgraph_process_rs::ReadError) -> Self {
        Self::new(409, e.message())
    }
}
impl std::fmt::Display for GraphError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}
impl std::error::Error for GraphError {}
fn bad(message: &str) -> GraphError {
    GraphError::new(409, message)
}
fn scope_err() -> GraphError {
    GraphError::new(
        403,
        "Git metadata points outside the explicitly approved repository.",
    )
}
fn oid(s: &str) -> bool {
    matches!(s.len(), 40 | 64)
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn args(a: &[&str]) -> Vec<String> {
    a.iter().map(|x| x.to_string()).collect()
}

#[derive(Clone, PartialEq, Eq)]
struct Identity {
    canonical: PathBuf,
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
}
fn identity(path: &Path) -> Result<Identity> {
    let m = fs::symlink_metadata(path).map_err(|_| bad("Git repository directory is missing."))?;
    if !m.is_dir() || m.file_type().is_symlink() {
        return Err(scope_err());
    }
    let canonical = path
        .canonicalize()
        .map_err(|_| bad("Could not resolve Git repository."))?;
    #[cfg(unix)]
    use std::os::unix::fs::MetadataExt;
    Ok(Identity {
        canonical,
        #[cfg(unix)]
        dev: m.dev(),
        #[cfg(unix)]
        ino: m.ino(),
    })
}
fn path_value(path: &Path) -> Value {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let mut raw = path.as_os_str().as_bytes();
        let mut units = Vec::new();
        loop {
            match std::str::from_utf8(raw) {
                Ok(s) => {
                    units.extend(s.chars().map(u32::from));
                    break;
                }
                Err(e) => {
                    let good = e.valid_up_to();
                    units.extend(
                        std::str::from_utf8(&raw[..good])
                            .unwrap_or("")
                            .chars()
                            .map(u32::from),
                    );
                    let n = e.error_len().unwrap_or(raw.len() - good);
                    units.extend(raw[good..good + n].iter().map(|b| 0xdc00 + u32::from(*b)));
                    raw = &raw[good + n..];
                }
            }
        }
        if path.to_str().is_none() {
            return json!({"$codepoints":units});
        }
    }
    json!(path.to_string_lossy())
}
fn absent(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Ok(_) => Err(scope_err()),
        Err(_) => Err(bad("Could not inspect Git metadata.")),
    }
}
fn file_or_missing(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Ok(m) if m.is_file() && !m.file_type().is_symlink() => Ok(()),
        Ok(_) => Err(scope_err()),
        Err(_) => Err(bad("Could not inspect Git metadata.")),
    }
}
fn scan_metadata(git: &Path) -> Result<()> {
    // Read no worktree file, only Git's refs/object metadata. Linked worktrees,
    // alternates and config includes require separate capability approval.
    for name in [
        "commondir",
        "objects/info/alternates",
        "objects/info/http-alternates",
        "config.worktree",
        "info/grafts",
    ] {
        absent(&git.join(name))?;
    }
    for name in ["HEAD", "config", "packed-refs", "shallow"] {
        file_or_missing(&git.join(name))?;
    }
    let mut stack = vec![git.join("objects"), git.join("refs")];
    let mut entries = 0usize;
    while let Some(dir) = stack.pop() {
        let m = fs::symlink_metadata(&dir).map_err(|_| bad("Could not read Git metadata."))?;
        if !m.is_dir() || m.file_type().is_symlink() {
            return Err(scope_err());
        }
        for item in fs::read_dir(&dir).map_err(|_| bad("Could not read Git metadata."))? {
            let item = item.map_err(|_| bad("Could not read Git metadata."))?;
            entries += 1;
            if entries > MAX_METADATA_ENTRIES {
                return Err(bad("Repository metadata exceeds read-only preview limit."));
            }
            let ty = item
                .file_type()
                .map_err(|_| bad("Could not read Git metadata."))?;
            if ty.is_symlink() {
                return Err(scope_err());
            }
            if ty.is_dir() {
                stack.push(item.path());
            } else if !ty.is_file() {
                return Err(scope_err());
            }
        }
    }
    Ok(())
}

pub struct WorkspaceGit {
    root: PathBuf,
    root_identity: Identity,
    git_identity: Identity,
    root_value: Value,
    gate: Mutex<()>,
}
struct State {
    head: Value,
    refs: Vec<Value>,
    snapshot: String,
    shallow: bool,
}
impl WorkspaceGit {
    /// The shell/Tauri caller must explicitly choose this directory. Requests
    /// can only select the fixed session associated with the resulting capability.
    pub fn open(path: &Path) -> Result<Self> {
        let root = path
            .canonicalize()
            .map_err(|_| GraphError::new(404, "Approved repository does not exist."))?;
        let root_identity = identity(&root)?;
        let git_identity = identity(&root.join(".git"))?;
        // A linked worktree (.git file) has separate repository metadata and is
        // deliberately refused until an additional common-directory capability exists.
        if git_identity.canonical != root.join(".git") {
            return Err(scope_err());
        }
        scan_metadata(&git_identity.canonical)?;
        Ok(Self {
            root_value: path_value(&root),
            root,
            root_identity,
            git_identity,
            gate: Mutex::new(()),
        })
    }
    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn display_root(&self) -> String {
        self.root.to_string_lossy().into_owned()
    }
    pub fn binding(&self) -> String {
        let mut hash = Sha256::new();
        hash.update(self.root_value.to_string().as_bytes());
        #[cfg(unix)]
        {
            for n in [
                self.root_identity.dev,
                self.root_identity.ino,
                self.git_identity.dev,
                self.git_identity.ino,
            ] {
                hash.update(n.to_le_bytes());
            }
        }
        format!("{:x}", hash.finalize())
    }
    fn verify_identity(&self) -> Result<()> {
        if identity(&self.root)? != self.root_identity
            || identity(&self.root.join(".git"))? != self.git_identity
        {
            return Err(scope_err());
        }
        Ok(())
    }
    async fn read(&self, a: &[&str], stdin: &[u8], optional: bool) -> Result<String> {
        self.verify_identity()?;
        let result = read_workspace(&self.root, &args(a), stdin, optional)
            .await
            .map_err(GraphError::from_git)?;
        self.verify_identity()?;
        Ok(result)
    }
    async fn prepare(&self) -> Result<()> {
        self.verify_identity()?;
        let git = self.git_identity.canonical.clone();
        tokio::task::spawn_blocking(move || scan_metadata(&git))
            .await
            .map_err(|_| bad("Could not inspect Git metadata."))??;
        // Never allow Git to load repository redirects or recursively include
        // external configuration. This reads only local config without includes.
        let config = self
            .read(
                &["config", "--local", "--no-includes", "--null", "--list"],
                b"",
                false,
            )
            .await?;
        for entry in config.split('\0').filter(|s| !s.is_empty()) {
            let (key, value) = entry.split_once('\n').unwrap_or((entry, ""));
            let key = key.to_ascii_lowercase();
            if key == "include.path"
                || key.starts_with("includeif.")
                || key == "core.worktree"
                || (key == "extensions.worktreeconfig" && value != "false")
                || (key == "core.bare" && value != "false")
            {
                return Err(scope_err());
            }
        }
        let actual = self
            .read(&["rev-parse", "--show-toplevel"], b"", false)
            .await?;
        if actual.trim_end_matches(['\r', '\n']) != self.display_root() {
            return Err(scope_err());
        }
        Ok(())
    }
    fn boundary(&self) -> Result<Vec<u8>> {
        let root =
            Dir::open_ambient_dir(&self.root, ambient_authority()).map_err(|_| scope_err())?;
        let git = root.open_dir_nofollow(".git").map_err(|_| scope_err())?;
        let mut options = OpenOptions::new();
        options.read(true).follow(FollowSymlinks::No);
        let file = git
            .open_with("shallow", &options)
            .map_err(|_| bad("Could not read shallow boundary."))?;
        if !file
            .metadata()
            .map_err(|_| bad("Could not read shallow boundary."))?
            .is_file()
        {
            return Err(scope_err());
        }
        let mut data = vec![];
        file.take((MAX_BYTES + 1) as u64)
            .read_to_end(&mut data)
            .map_err(|_| bad("Could not read shallow boundary."))?;
        if data.len() > MAX_BYTES {
            return Err(bad("Shallow boundary too large."));
        }
        Ok(data)
    }
    async fn state(&self, scope: &str) -> Result<State> {
        let head = self
            .read(&["rev-parse", "--verify", "HEAD"], b"", true)
            .await?
            .trim()
            .to_owned();
        let branch = self
            .read(&["symbolic-ref", "--short", "HEAD"], b"", true)
            .await?
            .trim()
            .to_owned();
        if branch.is_empty() && head.is_empty() {
            return Err(bad("Could not resolve Git HEAD."));
        }
        if !head.is_empty() && !oid(&head) {
            return Err(bad("Invalid Git HEAD."));
        }
        let shallow = self
            .read(&["rev-parse", "--is-shallow-repository"], b"", false)
            .await?
            .trim()
            == "true";
        let raw=self.read(&["for-each-ref","--format=%(objectname)%09%(objecttype)%09%(*objectname)%09%(*objecttype)%09%(refname)%09%(symref)","refs/heads","refs/remotes","refs/tags"],b"",false).await?;
        let mut refs = vec![];
        let mut resolved = 0;
        for line in raw.split('\n').filter(|s| !s.is_empty()) {
            let parsed = gitgraph_records_rs::port::parse_ref_record(line.to_owned())
                .map_err(|e| bad(&e))?;
            if let Some(e) = parsed["error"].as_str() {
                return Err(bad(e));
            }
            let fields = parsed["fields"]
                .as_array()
                .ok_or_else(|| bad("Invalid Git ref data."))?;
            let v = fields
                .iter()
                .map(|x| x.as_str().unwrap_or(""))
                .collect::<Vec<_>>();
            let [object, kind, peeled, peeled_kind, name, symref] = v.as_slice() else {
                return Err(bad("Invalid Git ref data."));
            };
            if !symref.is_empty() {
                continue;
            }
            let mut target = object.to_string();
            if *kind == "tag" {
                if *peeled_kind == "commit" {
                    target = peeled.to_string();
                } else if *peeled_kind == "tag" {
                    if !oid(object) {
                        return Err(bad("Invalid Git ref ID."));
                    }
                    resolved += 1;
                    if resolved > MAX_TAG_RESOLVES {
                        return Err(bad("Too many nested tags."));
                    }
                    target = self
                        .read(
                            &["rev-parse", "--verify", &format!("{object}^{{commit}}")],
                            b"",
                            true,
                        )
                        .await?
                        .trim()
                        .to_owned();
                    if target.is_empty() {
                        continue;
                    }
                } else {
                    continue;
                }
            } else if *kind != "commit" {
                continue;
            }
            if !oid(&target) {
                return Err(bad("Invalid Git ref ID."));
            }
            let (namespace, label) = name
                .strip_prefix("refs/")
                .and_then(|v| v.split_once('/'))
                .ok_or_else(|| bad("Invalid Git ref name."))?;
            let kind = match namespace {
                "heads" => "local",
                "remotes" => "remote",
                "tags" => "tag",
                _ => return Err(bad("Invalid Git ref namespace.")),
            };
            refs.push(json!({"name":name,"label":label,"kind":kind,"oid":target}));
        }
        if head.is_empty()
            && refs
                .iter()
                .any(|r| r["name"] == format!("refs/heads/{branch}"))
        {
            return Err(bad("Could not resolve Git HEAD."));
        }
        let boundary = if shallow {
            let path = self
                .read(&["rev-parse", "--git-path", "shallow"], b"", false)
                .await?;
            if ![
                ".git/shallow".to_owned(),
                self.git_identity
                    .canonical
                    .join("shallow")
                    .to_string_lossy()
                    .into_owned(),
            ]
            .iter()
            .any(|p| p == path.trim_end_matches(['\r', '\n']))
            {
                return Err(scope_err());
            }
            self.boundary()?
        } else {
            Vec::new()
        };
        let snapshot = gitgraph_state_rs::port::state_fingerprint(
            self.root_value.clone(),
            scope.to_owned(),
            head.clone(),
            branch.clone(),
            raw,
            shallow,
            boundary,
        )
        .map_err(|e| bad(&e))?;
        Ok(State {
            head: json!({"oid":if head.is_empty(){None}else{Some(head)},"detached":branch.is_empty(),"branch":if branch.is_empty(){None}else{Some(branch)}}),
            refs,
            snapshot,
            shallow,
        })
    }
    async fn graph_inner(&self, query: &HashMap<String, String>) -> Result<Value> {
        let scope = query.get("scope").map_or("all", String::as_str);
        let raw_limit = query.get("limit").cloned().unwrap_or("100".into());
        let expected = query.get("snapshot").cloned();
        let parsed =
            gitgraph_state_rs::port::validate_query(json!(scope), raw_limit, expected.clone())
                .map_err(|e| GraphError::new(400, e))?;
        if let Some(e) = parsed["error"].as_str() {
            return Err(GraphError::new(400, e));
        }
        let limit = parsed["limit"]
            .as_u64()
            .ok_or_else(|| GraphError::new(400, "Invalid graph limit."))?
            as usize;
        self.prepare().await?;
        let state = self.state(scope).await?;
        if expected.as_ref().is_some_and(|v| v != &state.snapshot) {
            return Err(GraphError::stale());
        }
        let mut tips = BTreeSet::new();
        if let Some(head) = state.head["oid"].as_str() {
            tips.insert(head.to_owned());
        }
        if scope == "all" {
            tips.extend(
                state
                    .refs
                    .iter()
                    .filter_map(|v| v["oid"].as_str().map(str::to_owned)),
            );
        }
        let mut commits = Vec::new();
        if !tips.is_empty() {
            let input = tips.into_iter().collect::<Vec<_>>().join("\n") + "\n";
            if input.len() > MAX_BYTES {
                return Err(bad("Too many Git history tips."));
            }
            let raw = self
                .read(
                    &[
                        "log",
                        "--no-color",
                        "--no-notes",
                        "--no-decorate",
                        "--topo-order",
                        &format!("--max-count={}", limit + 1),
                        "-z",
                        "--format=%H%x00%P%x00%ct%x00%an%x00%s",
                        "--stdin",
                        "--",
                    ],
                    input.as_bytes(),
                    false,
                )
                .await?;
            let parsed =
                gitgraph_records_rs::port::parse_commit_records(raw).map_err(|e| bad(&e))?;
            if let Some(e) = parsed["error"].as_str() {
                return Err(bad(e));
            }
            commits = parsed["commits"]
                .as_array()
                .ok_or_else(|| bad("Invalid Git history records."))?
                .clone();
        }
        if self.state(scope).await?.snapshot != state.snapshot {
            return Err(GraphError::stale());
        }
        let more = commits.len() > limit;
        commits.truncate(limit);
        Ok(
            json!({"repo":true,"head":state.head,"refs":state.refs,"commits":commits,"snapshot":state.snapshot,"has_more":more,"limit":limit,"shallow":state.shallow,"capped":more&&limit==MAX_COMMITS}),
        )
    }
    pub async fn graph(&self, query: &HashMap<String, String>) -> Result<Value> {
        let _guard = self
            .gate
            .try_lock()
            .map_err(|_| bad("Git history read already running."))?;
        tokio::time::timeout(Duration::from_secs(25), self.graph_inner(query))
            .await
            .map_err(|_| bad("Git history timed out."))?
    }
    pub async fn summary(&self) -> Result<Value> {
        let _guard = self
            .gate
            .try_lock()
            .map_err(|_| bad("Git history read already running."))?;
        tokio::time::timeout(Duration::from_secs(25),async{
            let graph=self.graph_inner(&HashMap::from([("limit".into(),"30".into()),("scope".into(),"current".into())])).await?;
            let stashes=self.read(&["stash","list","--format=%gd%x09%s"],b"",false).await?;
            let log=graph["commits"].as_array().unwrap().iter().map(|c|format!("{}\t{}\t{}",c["oid"].as_str().unwrap_or(""),c["author"].as_str().unwrap_or(""),c["subject"].as_str().unwrap_or(""))).collect::<Vec<_>>().join("\n");
            Ok(json!({"repo":true,"read_only":true,"root":self.display_root(),"branch":graph["head"]["branch"],"head":graph["head"]["oid"],
                "branches":graph["refs"].as_array().unwrap().iter().filter(|r|r["kind"]=="local").map(|r|r["label"].clone()).collect::<Vec<_>>(),
                "files":[],"log":log,"stashes":stashes.lines().collect::<Vec<_>>(),"upstream":"","ahead":0,"behind":0,"remotes":[],"worktrees":[]}))
        }).await.map_err(|_|bad("Git history timed out."))?
    }
    pub async fn commit(&self, revision: &str) -> Result<Value> {
        if !(4..=64).contains(&revision.len()) || !revision.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(GraphError::new(400, "Invalid commit ID."));
        }
        let _guard = self
            .gate
            .try_lock()
            .map_err(|_| bad("Git history read already running."))?;
        tokio::time::timeout(Duration::from_secs(25), async {
            self.prepare().await?;
            let target = self
                .read(
                    &["rev-parse", "--verify", &format!("{revision}^{{commit}}")],
                    b"",
                    false,
                )
                .await?
                .trim()
                .to_owned();
            if !oid(&target) {
                return Err(bad("Invalid Git commit ID."));
            }
            let patch = self
                .read(
                    &[
                        "show",
                        "--no-ext-diff",
                        "--no-textconv",
                        "--no-color",
                        "--no-notes",
                        "--no-use-mailmap",
                        &target,
                        "--",
                    ],
                    b"",
                    false,
                )
                .await?;
            let cut = patch.chars().count() > 400_000;
            Ok(json!({"patch":patch.chars().take(400_000).collect::<String>(),"cut":cut}))
        })
        .await
        .map_err(|_| bad("Git history timed out."))?
    }
}
