//! Explicitly approved, session-local synthetic workspace tool. No shell,
//! caller-selected roots, deletion, recursive operations, or arbitrary OS access.
use cap_fs_ext::{DirExt, FollowSymlinks, OpenOptionsFollowExt};
use cap_std::fs::{Dir, Metadata, OpenOptions};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::io::{self, Read, Write};

const MAX_FILE: usize = 64 * 1024;
const MAX_FILES: usize = 64;
pub(crate) const MARKER: &str = "native-workspace-fixture-v1";
const BINDING: &str = "native-workspace-binding.json";
const FOLDER: &str = "fixture-workspace";

fn refuse(why: &str) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, why)
}
fn invalid(why: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, why)
}
fn digest(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}
fn valid_name(name: &str) -> bool {
    name.len() <= 96
        && name
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        && !name.contains("..")
        && matches!(
            name.rsplit_once('.').map(|(_, e)| e),
            Some("txt" | "md" | "json" | "rs" | "py" | "csv")
        )
        && !crate::files::blocked(name)
}
#[cfg(unix)]
fn identity(m: &Metadata) -> io::Result<Value> {
    use cap_std::fs::MetadataExt;
    if !m.is_dir() {
        return Err(refuse("workspace is not a directory"));
    }
    Ok(json!({"dev":m.dev(),"ino":m.ino()}))
}
#[cfg(not(unix))]
fn identity(_: &Metadata) -> io::Result<Value> {
    Err(refuse("workspace tool currently requires Unix"))
}
#[cfg(unix)]
fn safe_file(m: &Metadata, root: &Value) -> bool {
    use cap_std::fs::MetadataExt;
    m.is_file() && m.nlink() == 1 && Some(m.dev()) == root["dev"].as_u64()
}
#[cfg(not(unix))]
fn safe_file(_: &Metadata, _: &Value) -> bool {
    false
}

pub(crate) struct Workspace {
    parent: Dir,
    dir: Dir,
    identity: Value,
}
impl Workspace {
    pub(crate) fn session(session: &Dir) -> io::Result<Self> {
        if !cfg!(target_os = "linux") {
            return Err(refuse("workspace fixture requires Linux"));
        }
        let state = session.open_dir_nofollow(".state")?;
        let bound = match crate::lab::fetch(&state, BINDING) {
            Ok(v) => v,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                // Never adopt a directory that was not initialized by this mode.
                crate::lab::private_dir(session, FOLDER)?;
                let d = session.open_dir_nofollow(FOLDER)?;
                let id = identity(&d.dir_metadata()?)?;
                crate::lab::write_json(&state, BINDING, &id)?;
                id
            }
            Err(e) => return Err(e),
        };
        let dir = session.open_dir_nofollow(FOLDER)?;
        if identity(&dir.dir_metadata()?)? != bound
            || identity(&session.dir_metadata()?)?["dev"] != bound["dev"]
        {
            return Err(refuse("workspace root replaced or crosses device"));
        }
        Ok(Self {
            parent: session.try_clone()?,
            dir,
            identity: bound,
        })
    }
    fn revalidate(&self) -> io::Result<()> {
        let current = self.parent.open_dir_nofollow(FOLDER)?;
        if identity(&current.dir_metadata()?)? != self.identity
            || identity(&self.dir.dir_metadata()?)? != self.identity
        {
            return Err(refuse("workspace root replaced"));
        }
        Ok(())
    }
    fn read(&self, name: &str) -> io::Result<Vec<u8>> {
        let m = self.dir.symlink_metadata(name)?;
        if !safe_file(&m, &self.identity) {
            return Err(refuse("not a single-link regular fixture file"));
        }
        let mut opts = OpenOptions::new();
        opts.read(true).follow(FollowSymlinks::No);
        #[cfg(unix)]
        {
            use cap_std::fs::OpenOptionsExt;
            opts.custom_flags(rustix::fs::OFlags::NONBLOCK.bits() as i32);
        }
        let f = self.dir.open_with(name, &opts)?;
        let m = f.metadata()?;
        if !safe_file(&m, &self.identity) {
            return Err(refuse("not a single-link regular fixture file"));
        }
        if m.len() > MAX_FILE as u64 {
            return Err(invalid("fixture file exceeds 64 KiB"));
        }
        let mut data = Vec::new();
        f.take(MAX_FILE as u64 + 1).read_to_end(&mut data)?;
        if data.len() > MAX_FILE {
            return Err(invalid("fixture file exceeds 64 KiB"));
        }
        std::str::from_utf8(&data).map_err(|_| invalid("fixture file is not UTF-8"))?;
        Ok(data)
    }
    fn list(&self) -> io::Result<Value> {
        let mut files = Vec::new();
        for (i, entry) in self.dir.entries()?.enumerate() {
            if i >= MAX_FILES {
                return Err(invalid("workspace entry limit reached"));
            }
            let entry = entry?;
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if valid_name(&name)
                && entry.file_type()?.is_file()
                && safe_file(&entry.metadata()?, &self.identity)
            {
                files.push(name)
            }
        }
        files.sort();
        Ok(json!({"files":files}))
    }
    fn write(&self, name: &str, text: &str, expected: Option<&str>) -> io::Result<Value> {
        if text.len() > MAX_FILE {
            return Err(invalid("fixture text exceeds 64 KiB"));
        }
        self.revalidate()?;
        if let Some(expected) = expected {
            if expected.len() != 64 || !expected.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(invalid("expected_sha256 required for replace"));
            }
            if digest(&self.read(name)?) != expected {
                return Err(refuse("fixture file revision changed"));
            }
        } else {
            if self.dir.entries()?.take(MAX_FILES).count() >= MAX_FILES {
                return Err(invalid("workspace entry limit reached"));
            }
            match self.dir.symlink_metadata(name) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Ok(_) => return Err(refuse("fixture file already exists")),
                Err(e) => return Err(e),
            }
        }
        let temp = format!(".native-{}.tmp", crate::token()?);
        let mut options = OpenOptions::new();
        options
            .create_new(true)
            .write(true)
            .follow(FollowSymlinks::No);
        #[cfg(unix)]
        {
            use cap_std::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut f = self.dir.open_with(&temp, &options)?;
        let result = (|| {
            f.write_all(text.as_bytes())?;
            f.sync_all()?;
            drop(f);
            self.revalidate()?;
            if let Some(expected) = expected {
                if digest(&self.read(name)?) != expected {
                    return Err(refuse("fixture file revision changed"));
                }
                self.dir.rename(&temp, &self.dir, name)?;
            } else {
                // Linux atomic no-clobber rename, without following the target.
                #[cfg(target_os = "linux")]
                rustix::fs::renameat_with(
                    &self.dir,
                    &temp,
                    &self.dir,
                    name,
                    rustix::fs::RenameFlags::NOREPLACE,
                )?;
                #[cfg(not(target_os = "linux"))]
                return Err(refuse("atomic create is supported on Linux only"));
            }
            self.dir.open(".").and_then(|f| f.sync_all()).map_err(|e| {
                io::Error::other(format!(
                    "mutation may have occurred; directory sync failed: {e}"
                ))
            })?;
            Ok(json!({"name":name,"sha256":digest(text.as_bytes()),"bytes":text.len()}))
        })();
        if result.is_err() {
            let _ = self.dir.remove_file(&temp);
        }
        result
    }
    pub(crate) fn tool(&self, args: &Value) -> io::Result<Value> {
        self.revalidate()?;
        let o = args
            .as_object()
            .ok_or_else(|| invalid("workspace arguments must be an object"))?;
        let op = args["operation"]
            .as_str()
            .ok_or_else(|| invalid("operation required"))?;
        if op == "list" && o.len() == 1 {
            return self.list();
        }
        let name = args["name"]
            .as_str()
            .filter(|s| valid_name(s))
            .ok_or_else(|| refuse("only flat approved fixture filenames"))?;
        match op {
            "read" if o.len() == 2 => {
                let data = self.read(name)?;
                Ok(
                    json!({"name":name,"text":std::str::from_utf8(&data).map_err(io::Error::other)?,"sha256":digest(&data),"bytes":data.len()}),
                )
            }
            "create" if o.len() == 3 => self.write(
                name,
                args["text"]
                    .as_str()
                    .ok_or_else(|| invalid("text required"))?,
                None,
            ),
            "replace" if o.len() == 4 => self.write(
                name,
                args["text"]
                    .as_str()
                    .ok_or_else(|| invalid("text required"))?,
                Some(
                    args["expected_sha256"]
                        .as_str()
                        .ok_or_else(|| invalid("expected_sha256 required"))?,
                ),
            ),
            _ => Err(invalid("workspace operation or fields not allowed")),
        }
    }
}
pub(crate) fn schema() -> Value {
    json!({"type":"object","properties":{"operation":{"type":"string","enum":["list","read","create","replace"]},"name":{"type":"string"},"text":{"type":"string"},"expected_sha256":{"type":"string"}},"required":["operation"],"additionalProperties":false})
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use cap_std::ambient_authority;
    #[test]
    fn capacity_and_filename_bounds_are_fail_closed() {
        let t = tempfile::tempdir().unwrap();
        let session = Dir::open_ambient_dir(t.path(), ambient_authority()).unwrap();
        crate::lab::private_dir(&session, ".state").unwrap();
        let ws = Workspace::session(&session).unwrap();
        for n in 0..MAX_FILES {
            ws.tool(&json!({"operation":"create","name":format!("f{n}.txt"),"text":"a"}))
                .unwrap();
        }
        assert_eq!(
            ws.tool(&json!({"operation":"list"})).unwrap()["files"]
                .as_array()
                .unwrap()
                .len(),
            MAX_FILES
        );
        assert!(
            ws.tool(&json!({"operation":"create","name":"overflow.txt","text":"a"}))
                .is_err()
        );
        assert!(
            ws.tool(&json!({"operation":"create","name":".env.txt","text":"a"}))
                .is_err()
        );
        assert!(!ws.dir.exists("overflow.txt"));
        assert!(ws.tool(&json!({"operation":"replace","name":"f0.txt","text":"b","expected_sha256":digest(b"a")})).is_ok());
        assert_eq!(ws.read("f0.txt").unwrap(), b"b");
        session.rename(FOLDER, &session, "old").unwrap();
        crate::lab::private_dir(&session, FOLDER).unwrap();
        assert!(
            ws.tool(&json!({"operation":"read","name":"f0.txt"}))
                .is_err()
        );
        assert!(Workspace::session(&session).is_err());
    }
}
