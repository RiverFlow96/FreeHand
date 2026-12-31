//! Explicit, directory-descriptor-bound development capability.
//! Never exposes a shell, absolute paths, hidden files, or provider credentials.
use serde_json::{Value, json};
#[cfg(not(target_os = "linux"))]
use std::{io, path::Path};

pub(crate) const TOOL: &str = "workspace_files";
pub(crate) const MAX_ROUNDS: u64 = 8;
pub(crate) fn schema() -> Value {
    json!({"type":"object","properties":{
        "operation":{"type":"string","enum":["list","read","create","replace"]},
        "path":{"type":"string","description":"Relative path within the approved root; '.' lists the root."},
        "text":{"type":"string"},
        "expected_sha256":{"type":"string"}},
        "required":["operation","path"],"additionalProperties":false})
}

#[cfg(target_os = "linux")]
mod linux {
    use cap_fs_ext::{DirExt, FollowSymlinks, OpenOptionsFollowExt};
    use cap_std::fs::{Dir, Metadata, MetadataExt, OpenOptions, OpenOptionsExt};
    use serde_json::{Value, json};
    use sha2::{Digest, Sha256};
    use std::{
        io::{self, Read, Write},
        path::{Path, PathBuf},
        sync::Mutex,
    };

    const MAX_FILE: usize = 64 * 1024;
    const MAX_ENTRIES: usize = 512;
    const FIXTURE: &str = ".native-bound-workspace-fixture";

    fn denied(message: &'static str) -> io::Error {
        io::Error::new(io::ErrorKind::PermissionDenied, message)
    }
    fn invalid(message: &'static str) -> io::Error {
        io::Error::new(io::ErrorKind::InvalidInput, message)
    }
    fn unknown(message: &'static str) -> io::Error {
        io::Error::other(format!("mutation may have occurred; {message}"))
    }
    fn digest(data: &[u8]) -> String {
        format!("{:x}", Sha256::digest(data))
    }
    fn identity(m: &Metadata) -> (u64, u64) {
        (m.dev(), m.ino())
    }
    fn mount_id(fd: impl std::os::fd::AsFd, path: &str) -> io::Result<u64> {
        use rustix::fs::{AtFlags, StatxFlags, statx};
        let flags = AtFlags::SYMLINK_NOFOLLOW
            | if path.is_empty() {
                AtFlags::EMPTY_PATH
            } else {
                AtFlags::empty()
            };
        let info = statx(fd, path, flags, StatxFlags::MNT_ID)?;
        if info.stx_mask & StatxFlags::MNT_ID.bits() == 0 {
            return Err(denied("workspace requires Linux mount identity checks"));
        }
        Ok(info.stx_mnt_id)
    }
    fn owned(m: &Metadata, device: u64) -> bool {
        m.dev() == device && m.uid() == rustix::process::getuid().as_raw() && m.mode() & 0o022 == 0
    }
    fn regular(m: &Metadata, device: u64) -> bool {
        owned(m, device) && m.is_file() && m.nlink() == 1
    }
    fn permitted_component(name: &str) -> bool {
        !name.is_empty()
            && name.len() <= 120
            && !name.starts_with('.')
            && !name.contains("..")
            && !crate::files::blocked(name)
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
    }
    fn permitted_file(name: &str) -> bool {
        permitted_component(name)
            && (matches!(name, "README" | "LICENSE" | "Makefile" | "Dockerfile")
                || name.rsplit_once('.').is_some_and(|(_, ext)| {
                    matches!(
                        ext.to_ascii_lowercase().as_str(),
                        "txt"
                            | "md"
                            | "json"
                            | "toml"
                            | "yaml"
                            | "yml"
                            | "rs"
                            | "py"
                            | "js"
                            | "jsx"
                            | "ts"
                            | "tsx"
                            | "css"
                            | "html"
                            | "csv"
                            | "c"
                            | "h"
                            | "cpp"
                            | "go"
                            | "gd"
                            | "java"
                            | "sql"
                            | "sh"
                    )
                }))
    }
    fn parts(path: &str, list: bool) -> io::Result<Vec<&str>> {
        if list && path == "." {
            return Ok(vec![]);
        }
        let parts = path.split('/').collect::<Vec<_>>();
        if path.len() > 1024 || parts.len() > 12 || parts.iter().any(|p| !permitted_component(p)) {
            return Err(denied("path must be a visible relative workspace path"));
        }
        if !list && !permitted_file(parts.last().copied().unwrap_or_default()) {
            return Err(denied(
                "file type is not approved for workspace text operations",
            ));
        }
        Ok(parts)
    }

    pub(crate) struct Workspace {
        root: PathBuf,
        dir: Dir,
        id: (u64, u64),
        mount: u64,
        lock: std::fs::File,
        serial: Mutex<()>,
        fixture: bool,
    }
    impl Workspace {
        pub(crate) fn open(path: &Path, fixture: bool) -> io::Result<Self> {
            if path
                .components()
                .any(|c| c.as_os_str().to_str().is_some_and(crate::files::blocked))
            {
                return Err(denied(
                    "workspace cannot be a credential or internal directory",
                ));
            }
            let dir = crate::legacy_store::root(path).map_err(io::Error::other)?;
            let id = identity(&dir.dir_metadata()?);
            let mount = mount_id(&dir, "")?;
            match (fixture, dir.symlink_metadata(FIXTURE)) {
                (false, Err(e)) if e.kind() == io::ErrorKind::NotFound => {}
                (true, Ok(m)) if regular(&m, id.0) && m.len() <= 64 => {
                    let mut opts = OpenOptions::new();
                    opts.read(true)
                        .follow(FollowSymlinks::No)
                        .custom_flags(rustix::fs::OFlags::NONBLOCK.bits() as i32);
                    let mut f = dir.open_with(FIXTURE, &opts)?;
                    if !regular(&f.metadata()?, id.0) || mount_id(&f, "")? != mount {
                        return Err(denied("invalid synthetic workspace marker"));
                    }
                    let mut marker = Vec::new();
                    Read::by_ref(&mut f).take(65).read_to_end(&mut marker)?;
                    if marker != b"native synthetic workspace\n" {
                        return Err(denied("invalid synthetic workspace marker"));
                    }
                }
                _ => return Err(denied("workspace marker does not match connection mode")),
            }
            // Linux flock on the directory inode itself: a second native
            // runtime cannot acquire it, and startup creates no project file.
            let lock = dir.open(".")?.into_std();
            let lock_meta = lock.metadata()?;
            if !lock_meta.is_dir()
                || (lock_meta.dev(), lock_meta.ino()) != id
                || mount_id(&lock, "")? != mount
            {
                return Err(denied("invalid workspace directory lock"));
            }
            lock.try_lock()
                .map_err(|_| denied("workspace already in use by another native runtime"))?;
            let workspace = Self {
                root: path.to_path_buf(),
                dir,
                id,
                mount,
                lock,
                serial: Mutex::new(()),
                fixture,
            };
            workspace.verify_root()?;
            Ok(workspace)
        }
        pub(crate) fn binding(&self) -> Value {
            json!({"path":self.root,"device":self.id.0,"inode":self.id.1,"mode":"bounded-text-files","fixture":self.fixture})
        }
        pub(crate) fn verify_root(&self) -> io::Result<()> {
            let current = crate::legacy_store::root(&self.root).map_err(io::Error::other)?;
            let lock_meta = self.lock.metadata()?;
            if identity(&current.dir_metadata()?) != self.id
                || mount_id(&current, "")? != self.mount
                || mount_id(&self.dir, "")? != self.mount
                || mount_id(&self.lock, "")? != self.mount
                || identity(&self.dir.dir_metadata()?) != self.id
                || !lock_meta.is_dir()
                || (lock_meta.dev(), lock_meta.ino()) != self.id
                || lock_meta.nlink() == 0
            {
                return Err(denied("approved workspace identity changed"));
            }
            Ok(())
        }
        pub(crate) fn shell_identity(&self) -> io::Result<Value> {
            self.verify_root()?;
            Ok(json!({"dev":self.id.0,"ino":self.id.1,"mount":self.mount}))
        }
        fn directory(&self, parts: &[&str]) -> io::Result<Dir> {
            self.verify_root()?;
            let mut dir = self.dir.try_clone()?;
            for component in parts {
                dir = dir.open_dir_nofollow(component)?;
                let m = dir.dir_metadata()?;
                if !owned(&m, self.id.0) || !m.is_dir() || mount_id(&dir, "")? != self.mount {
                    return Err(denied("workspace directory ownership or device changed"));
                }
            }
            Ok(dir)
        }
        fn verify_parent(&self, parent: &Dir, parts: &[&str]) -> io::Result<()> {
            if identity(&self.directory(parts)?.dir_metadata()?)
                != identity(&parent.dir_metadata()?)
            {
                return Err(denied("workspace parent replaced"));
            }
            Ok(())
        }
        fn read(&self, dir: &Dir, name: &str) -> io::Result<(Vec<u8>, Metadata)> {
            let before = dir.symlink_metadata(name)?;
            if !regular(&before, self.id.0)
                || before.len() > MAX_FILE as u64
                || mount_id(dir, name)? != self.mount
            {
                return Err(denied(
                    "file is not an approved single-link bounded text file",
                ));
            }
            let mut opts = OpenOptions::new();
            opts.read(true)
                .follow(FollowSymlinks::No)
                .custom_flags(rustix::fs::OFlags::NONBLOCK.bits() as i32);
            let mut f = dir.open_with(name, &opts)?;
            let opened = f.metadata()?;
            if !regular(&opened, self.id.0)
                || identity(&opened) != identity(&before)
                || mount_id(&f, "")? != self.mount
            {
                return Err(denied("file identity changed"));
            }
            let mut bytes = Vec::new();
            Read::by_ref(&mut f)
                .take(MAX_FILE as u64 + 1)
                .read_to_end(&mut bytes)?;
            let after = f.metadata()?;
            if bytes.len() > MAX_FILE
                || !regular(&after, self.id.0)
                || identity(&after) != identity(&opened)
                || after.len() != opened.len()
                || after.modified()? != opened.modified()?
                || identity(&dir.symlink_metadata(name)?) != identity(&after)
            {
                return Err(denied("file changed during read"));
            }
            std::str::from_utf8(&bytes).map_err(|_| invalid("file must be UTF-8 text"))?;
            Ok((bytes, after))
        }
        fn list(&self, dir: &Dir) -> io::Result<Value> {
            let mut entries = Vec::new();
            for (i, entry) in dir.entries()?.enumerate() {
                if i >= MAX_ENTRIES {
                    return Err(invalid("directory entry limit reached"));
                }
                let entry = entry?;
                let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                    continue;
                };
                if !permitted_component(&name) {
                    continue;
                }
                let m = dir.symlink_metadata(&name)?;
                if mount_id(dir, &name)? != self.mount {
                    continue;
                }
                if owned(&m, self.id.0) && m.is_dir() {
                    entries.push(json!({"name":name,"kind":"directory"}));
                } else if permitted_file(&name)
                    && regular(&m, self.id.0)
                    && m.len() <= MAX_FILE as u64
                {
                    entries.push(json!({"name":name,"kind":"file","bytes":m.len()}));
                }
            }
            entries.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
            Ok(json!({"entries":entries}))
        }
        fn write(
            &self,
            dir: &Dir,
            parent: &[&str],
            name: &str,
            text: &str,
            expected: Option<&str>,
        ) -> io::Result<Value> {
            if text.len() > MAX_FILE {
                return Err(invalid("workspace file exceeds 64 KiB"));
            }
            let prior = if let Some(expected) = expected {
                if expected.len() != 64 || !expected.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Err(invalid("replace requires a SHA-256 revision"));
                }
                let (old, metadata) = self.read(dir, name)?;
                if digest(&old) != expected {
                    return Err(denied("workspace file revision changed"));
                }
                Some(metadata)
            } else {
                if dir.entries()?.take(MAX_ENTRIES).count() >= MAX_ENTRIES {
                    return Err(invalid("directory entry limit reached"));
                }
                None
            };
            let temp = format!(".native-bound-{}.tmp", crate::token()?);
            let mut opts = OpenOptions::new();
            opts.write(true)
                .create_new(true)
                .follow(FollowSymlinks::No)
                .mode(prior.as_ref().map_or(0o600, |m| m.mode() & 0o777));
            let mut f = dir.open_with(&temp, &opts)?;
            let new_id = identity(&f.metadata()?);
            let mut exchanged = false;
            let result = (|| {
                f.write_all(text.as_bytes())?;
                f.sync_all()?;
                drop(f);
                self.verify_parent(dir, parent)?;
                if let Some(old) = &prior {
                    let (now, metadata) = self.read(dir, name)?;
                    if identity(&metadata) != identity(old)
                        || digest(&now) != expected.unwrap_or_default()
                    {
                        return Err(denied("workspace file changed before replace"));
                    }
                    // Exchange instead of overwriting: preserve the former file
                    // until its identity and content are checked after the swap.
                    rustix::fs::renameat_with(
                        dir,
                        &temp,
                        dir,
                        name,
                        rustix::fs::RenameFlags::EXCHANGE,
                    )?;
                    exchanged = true;
                    let original_matches = self.read(dir, &temp).is_ok_and(|(bytes, m)| {
                        identity(&m) == identity(old)
                            && digest(&bytes) == expected.unwrap_or_default()
                    });
                    let new_matches = self
                        .read(dir, name)
                        .is_ok_and(|(bytes, m)| identity(&m) == new_id && bytes == text.as_bytes());
                    if !original_matches || !new_matches {
                        if new_matches
                            && self.verify_parent(dir, parent).is_ok()
                            && rustix::fs::renameat_with(
                                dir,
                                &temp,
                                dir,
                                name,
                                rustix::fs::RenameFlags::EXCHANGE,
                            )
                            .is_ok()
                        {
                            exchanged = false;
                            return Err(denied(
                                "concurrent workspace edit; replace was rolled back",
                            ));
                        }
                        return Err(unknown(
                            "concurrent edit; previous entry was preserved in the workspace",
                        ));
                    }
                    self.verify_parent(dir, parent)
                        .map_err(|_| unknown("workspace parent changed after replacement"))?;
                    dir.remove_file(&temp)
                        .map_err(|_| unknown("previous entry could not be finalized"))?;
                    exchanged = false;
                } else {
                    rustix::fs::renameat_with(
                        dir,
                        &temp,
                        dir,
                        name,
                        rustix::fs::RenameFlags::NOREPLACE,
                    )?;
                    self.verify_parent(dir, parent)
                        .map_err(|_| unknown("workspace parent changed after creation"))?;
                }
                dir.open(".")
                    .and_then(|f| f.sync_all())
                    .map_err(|_| unknown("directory sync failed"))?;
                Ok(json!({"path":name,"sha256":digest(text.as_bytes()),"bytes":text.len()}))
            })();
            // Never discard the preserved original if the exchange outcome is uncertain.
            if result.is_err() && !exchanged {
                let _ = dir.remove_file(&temp);
            }
            result
        }
        pub(crate) fn tool(&self, args: &Value) -> io::Result<Value> {
            let _serial = self
                .serial
                .lock()
                .map_err(|_| invalid("workspace lock poisoned"))?;
            let fields = args
                .as_object()
                .ok_or_else(|| invalid("workspace arguments must be an object"))?;
            let operation = args["operation"]
                .as_str()
                .ok_or_else(|| invalid("operation required"))?;
            let path = args["path"]
                .as_str()
                .ok_or_else(|| invalid("path required"))?;
            let parts = parts(path, operation == "list")?;
            if operation == "list" && fields.len() == 2 {
                let dir = self.directory(&parts)?;
                return self.list(&dir);
            }
            let (name, parent) = parts
                .split_last()
                .ok_or_else(|| invalid("file path required"))?;
            let dir = self.directory(parent)?;
            let mut value = match operation {
                "read" if fields.len() == 2 => {
                    let (bytes, _) = self.read(&dir, name)?;
                    self.verify_parent(&dir, parent)?;
                    json!({"text":std::str::from_utf8(&bytes).map_err(io::Error::other)?,
                        "bytes":bytes.len(),"sha256":digest(&bytes)})
                }
                "create" if fields.len() == 3 => self.write(
                    &dir,
                    parent,
                    name,
                    args["text"]
                        .as_str()
                        .ok_or_else(|| invalid("text required"))?,
                    None,
                )?,
                "replace" if fields.len() == 4 => self.write(
                    &dir,
                    parent,
                    name,
                    args["text"]
                        .as_str()
                        .ok_or_else(|| invalid("text required"))?,
                    Some(
                        args["expected_sha256"]
                            .as_str()
                            .ok_or_else(|| invalid("revision required"))?,
                    ),
                )?,
                _ => return Err(invalid("workspace operation or fields not allowed")),
            };
            value["path"] = json!(path);
            Ok(value)
        }
    }
    // For File metadata comparisons after converting the private lock descriptor.
    use std::os::unix::fs::MetadataExt as StdMetadataExt;
}
#[cfg(target_os = "linux")]
pub(crate) use linux::Workspace;

#[cfg(not(target_os = "linux"))]
pub(crate) struct Workspace;
#[cfg(not(target_os = "linux"))]
impl Workspace {
    pub(crate) fn open(_: &Path, _: bool) -> io::Result<Self> {
        Err(io::Error::other("bound workspace currently requires Linux"))
    }
    pub(crate) fn binding(&self) -> Value {
        Value::Null
    }
    pub(crate) fn verify_root(&self) -> io::Result<()> {
        Err(io::Error::other("bound workspace unavailable"))
    }
    pub(crate) fn tool(&self, _: &Value) -> io::Result<Value> {
        Err(io::Error::other("bound workspace unavailable"))
    }
}
