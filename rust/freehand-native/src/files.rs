//! Read-only, capability-scoped Workbench files. No path traversal, symlinks,
//! hardlinks, mount crossing, special files, known secret paths or execution.
//! Explicit user-approved roots are not content classifiers or a general OS sandbox.
use cap_fs_ext::{DirExt, FollowSymlinks, OpenOptionsFollowExt};
use cap_std::{
    ambient_authority,
    fs::{Dir, Metadata, OpenOptions},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    io::{self, Read},
    path::{Component, Path, PathBuf},
    time::UNIX_EPOCH,
};

const MAX_LIST: usize = 2000;
const MAX_SCAN: usize = 20_000;
const MAX_TEXT: u64 = 2_000_000;
pub(crate) const MAX_IMAGE: u64 = 4_000_000;
const MAX_DOWNLOAD: u64 = 16_000_000;
fn denied() -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        "File is outside the approved preview scope",
    )
}
fn invalid(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, msg)
}
fn too_large() -> io::Error {
    io::Error::new(
        io::ErrorKind::FileTooLarge,
        "File exceeds the native preview size limit",
    )
}
pub(crate) const PREVIEW_UNAVAILABLE: &str = "Only safe UTF-8 text, CSV/TSV or raster images have inline previews. Download the file instead.";
fn binary() -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, PREVIEW_UNAVAILABLE)
}

pub(crate) fn blocked(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    matches!(
        n.as_str(),
        ".git"
            | ".ssh"
            | ".aws"
            | ".gnupg"
            | ".codex"
            | ".freehand"
            | ".config"
            | ".docker"
            | ".kube"
            | ".state"
            | ".npmrc"
            | ".pypirc"
            | ".netrc"
            | ".git-credentials"
            | ".gitconfig"
            | ".htpasswd"
            | "credentials"
            | "secrets"
            | "auth.json"
            | "credentials.json"
            | "secrets.json"
            | "token.json"
            | "tokens.json"
            | "id_rsa"
            | "id_ed25519"
            | "id_dsa"
            | "id_ecdsa"
    ) || n.starts_with(".native-")
        || n == ".env"
        || n.starts_with(".env.")
        || n.starts_with(".env-")
        || n.starts_with("credentials.")
        || n.starts_with("secrets.")
        || n.starts_with("service-account")
        || n.starts_with("id_rsa.")
        || n.starts_with("id_ed25519.")
        || [".pem", ".key", ".p12", ".pfx", ".keystore"]
            .iter()
            .any(|e| n.ends_with(e))
}
fn valid_component(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && !name.chars().any(char::is_control)
        && !name.contains(['\\', ':'])
        && !blocked(name)
}
#[cfg(unix)]
fn device(m: &Metadata) -> u64 {
    use cap_std::fs::MetadataExt;
    m.dev()
}
#[cfg(not(unix))]
fn device(_: &Metadata) -> u64 {
    0
}
fn regular_file(m: &Metadata, dev: u64) -> bool {
    #[cfg(unix)]
    {
        use cap_std::fs::MetadataExt;
        m.is_file() && m.dev() == dev && m.nlink() == 1
    }
    #[cfg(not(unix))]
    {
        let _ = (m, dev);
        false
    }
}
fn directory(m: &Metadata, dev: u64) -> bool {
    m.is_dir() && !m.file_type().is_symlink() && device(m) == dev
}
pub struct FileRoot {
    dir: Dir,
    display: PathBuf,
    device: u64,
}
impl FileRoot {
    pub fn project(display: &Path, binding: &str) -> io::Result<Self> {
        if display.parent().is_none()
            || std::env::var_os("HOME").is_some_and(|h| display == Path::new(&h))
            || display
                .components()
                .any(|c| matches!(c,Component::Normal(n) if n.to_str().is_none_or(blocked)))
        {
            return Err(denied());
        }
        let dir = Dir::open_ambient_dir(display, ambient_authority())?;
        let m = dir.dir_metadata()?;
        #[cfg(unix)]
        {
            use cap_std::fs::MetadataExt;
            let mut hash = Sha256::new();
            hash.update(display.to_str().ok_or_else(denied)?.as_bytes());
            hash.update([0]);
            hash.update(m.dev().to_le_bytes());
            hash.update(m.ino().to_le_bytes());
            if format!("{:x}", hash.finalize()) != binding {
                return Err(denied());
            }
        }
        #[cfg(not(unix))]
        {
            return Err(denied());
        }
        if display.canonicalize()? != display || !directory(&m, device(&m)) {
            return Err(denied());
        }
        Ok(Self {
            dir,
            display: display.to_owned(),
            device: device(&m),
        })
    }
    pub fn session_images(dir: Dir, display: PathBuf) -> io::Result<Self> {
        let m = dir.dir_metadata()?;
        Ok(Self {
            dir,
            display,
            device: device(&m),
        })
    }
    pub fn contains_absolute(&self, raw: &str) -> bool {
        Path::new(raw).is_absolute() && Path::new(raw).starts_with(&self.display)
    }
    fn relative(&self, raw: &str) -> io::Result<PathBuf> {
        if raw.len() > 4096
            || raw.is_empty()
            || raw.chars().any(char::is_control)
            || raw.contains(['\\', ':'])
            || raw.starts_with("//")
        {
            return Err(denied());
        }
        // Reject even normalized-away traversal components, never percent-decode a second time.
        if raw.split('/').any(|p| p == "..") {
            return Err(denied());
        }
        let path = Path::new(raw);
        let path = if path.is_absolute() {
            path.strip_prefix(&self.display).map_err(|_| denied())?
        } else {
            path
        };
        let mut out = PathBuf::new();
        let mut depth = 0;
        for c in path.components() {
            match c {
                Component::CurDir => {}
                Component::Normal(n) if n.to_str().is_some_and(valid_component) => {
                    depth += 1;
                    if depth > 64 {
                        return Err(denied());
                    }
                    out.push(n);
                }
                _ => return Err(denied()),
            }
        }
        Ok(out)
    }
    fn open_folder(&self, relative: &Path) -> io::Result<Dir> {
        let mut dir = self.dir.try_clone()?;
        for c in relative.components() {
            let Component::Normal(n) = c else {
                return Err(denied());
            };
            let meta = dir.symlink_metadata(n)?;
            if !directory(&meta, self.device) {
                return Err(denied());
            }
            let next = dir.open_dir_nofollow(n)?;
            if !directory(&next.dir_metadata()?, self.device) {
                return Err(denied());
            }
            dir = next;
        }
        Ok(dir)
    }
    fn open_file(&self, raw: &str) -> io::Result<(cap_std::fs::File, PathBuf, Metadata)> {
        let rel = self.relative(raw)?;
        let name = rel.file_name().ok_or_else(denied)?;
        let dir = self.open_folder(rel.parent().ok_or_else(denied)?)?;
        let meta = dir.symlink_metadata(name)?;
        if !regular_file(&meta, self.device) {
            return Err(denied());
        }
        let mut opts = OpenOptions::new();
        opts.read(true).follow(FollowSymlinks::No);
        // Avoid blocking if a concurrent process swaps a regular file for a FIFO.
        #[cfg(unix)]
        {
            use cap_std::fs::OpenOptionsExt;
            opts.custom_flags(rustix::fs::OFlags::NONBLOCK.bits() as i32);
        }
        let file = dir.open_with(name, &opts)?;
        let m = file.metadata()?;
        if !regular_file(&m, self.device) {
            return Err(denied());
        }
        Ok((file, self.display.join(rel), m))
    }
    fn info_of(path: &Path, m: &Metadata) -> Value {
        json!({"name":path.file_name().and_then(|v|v.to_str()).unwrap_or("file"),"path":path,"size":m.len(),
            "can_open":false,"can_browse":false,"can_edit":false,"can_preview":false,"read_only":true,"reveal_label":"Read-only native preview"})
    }
    pub fn info(&self, raw: &str) -> io::Result<Value> {
        let (file, path, m) = self.open_file(raw)?;
        drop(file);
        Ok(Self::info_of(&path, &m))
    }
    fn read_bounded(&self, raw: &str, max: u64) -> io::Result<(Vec<u8>, PathBuf, Metadata)> {
        let (file, path, m) = self.open_file(raw)?;
        if m.len() > max {
            return Err(too_large());
        }
        let mut bytes = Vec::new();
        file.take(max + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > max {
            return Err(too_large());
        }
        Ok((bytes, path, m))
    }
    pub fn preview(&self, raw: &str) -> io::Result<Value> {
        let (_, path, meta) = self.open_file(raw)?;
        let mut out = Self::info_of(&path, &meta);
        let ext = extension(&path);
        if ["png", "jpg", "jpeg", "gif", "webp"].contains(&ext.as_str()) {
            let (data, _, _) = self.read_bounded(raw, MAX_IMAGE)?;
            if image_mime(&data, &ext).is_none() {
                return Err(binary());
            }
            out["kind"] = json!("image");
            out["size"] = json!(data.len());
            return Ok(out);
        }
        if ["pdf", "docx", "xlsx", "pptx", "odt", "ods", "odp", "zip"].contains(&ext.as_str()) {
            return Err(binary());
        }
        let (bytes, _, _) = self.read_bounded(raw, MAX_TEXT)?;
        let text = std::str::from_utf8(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes))
            .map_err(|_| binary())?;
        if text
            .chars()
            .any(|c| c < ' ' && !matches!(c, '\n' | '\r' | '\t' | '\u{000c}'))
        {
            return Err(binary());
        }
        out["size"] = json!(bytes.len());
        if matches!(ext.as_str(), "csv" | "tsv") {
            let mut reader = csv::ReaderBuilder::new()
                .has_headers(false)
                .flexible(true)
                .delimiter(if ext == "tsv" { b'\t' } else { b',' })
                .from_reader(text.as_bytes());
            let mut rows = Vec::new();
            let mut cut = false;
            for record in reader.records() {
                let record = record.map_err(|_| binary())?;
                if rows.len() == 1000 {
                    cut = true;
                    break;
                }
                rows.push(
                    record
                        .iter()
                        .take(100)
                        .map(str::to_owned)
                        .collect::<Vec<_>>(),
                );
            }
            out["kind"] = json!("csv");
            out["rows"] = json!(rows);
            out["cut"] = json!(cut);
        } else {
            out["kind"] = json!("text");
            out["text"] = json!(text);
        } // HTML is source only.
        Ok(out)
    }
    pub fn raster(&self, raw: &str) -> io::Result<(Vec<u8>, &'static str)> {
        let (bytes, path, _) = self.read_bounded(raw, MAX_IMAGE)?;
        let kind = image_mime(&bytes, &extension(&path)).ok_or_else(binary)?;
        Ok((bytes, kind))
    }
    pub fn download(&self, raw: &str) -> io::Result<(Vec<u8>, String)> {
        let (bytes, path, _) = self.read_bounded(raw, MAX_DOWNLOAD)?;
        Ok((
            bytes,
            path.file_name()
                .and_then(|x| x.to_str())
                .unwrap_or("download")
                .to_owned(),
        ))
    }
    pub fn list(&self, raw: &str) -> io::Result<Value> {
        let rel = self.relative(raw)?;
        let dir = self.open_folder(&rel)?;
        let mut rows = Vec::new();
        let mut cut = false;
        for (i, entry) in dir.entries()?.enumerate() {
            if i >= MAX_SCAN {
                cut = true;
                break;
            }
            let entry = entry?;
            let name = entry.file_name();
            let Some(name) = name.to_str().filter(|s| valid_component(s)) else {
                continue;
            };
            let Ok(m) = dir.symlink_metadata(name) else {
                continue;
            };
            if !(directory(&m, self.device) || regular_file(&m, self.device)) {
                continue;
            }
            let modified = m
                .modified()
                .ok()
                .and_then(|t| t.into_std().duration_since(UNIX_EPOCH).ok())
                .map_or(0.0, |t| t.as_secs_f64());
            rows.push(json!({"name":name,"path":self.display.join(&rel).join(name),"directory":m.is_dir(),"bytes":m.len(),"modified":modified,"symlink":false}));
        }
        rows.sort_by(|a, b| {
            (
                !a["directory"].as_bool().unwrap(),
                a["name"].as_str().unwrap().to_lowercase(),
                a["name"].as_str().unwrap(),
            )
                .cmp(&(
                    !b["directory"].as_bool().unwrap(),
                    b["name"].as_str().unwrap().to_lowercase(),
                    b["name"].as_str().unwrap(),
                ))
        });
        cut |= rows.len() > MAX_LIST;
        rows.truncate(MAX_LIST);
        Ok(
            json!({"root":self.display,"folder":self.display.join(rel),"items":rows,"cut":cut,"read_only":true}),
        )
    }
    pub fn search(&self, q: &str) -> io::Result<Value> {
        if q.chars().count() > 200 || q.chars().any(char::is_control) {
            return Err(invalid("Search query too long"));
        }
        let needle = q.to_lowercase();
        let absolute = Path::new(q).is_absolute();
        let mut pending = vec![PathBuf::new()];
        let mut hits = Vec::new();
        let mut count = 0;
        let mut cut = false;
        'scan: while let Some(rel) = pending.pop() {
            let Ok(dir) = self.open_folder(&rel) else {
                continue;
            };
            for entry in dir.entries()? {
                count += 1;
                if count > MAX_SCAN {
                    cut = true;
                    break 'scan;
                }
                let entry = entry?;
                let name = entry.file_name();
                let Some(name) = name.to_str().filter(|s| valid_component(s)) else {
                    continue;
                };
                let Ok(m) = dir.symlink_metadata(name) else {
                    continue;
                };
                let path = rel.join(name);
                if directory(&m, self.device) {
                    if path.components().count() < 32
                        && !name.starts_with('.')
                        && !matches!(
                            name,
                            "node_modules" | "__pycache__" | "target" | "build" | "dist"
                        )
                    {
                        pending.push(path);
                    }
                } else if regular_file(&m, self.device) {
                    let shown = path.to_str().ok_or_else(denied)?.to_owned();
                    let search = if absolute {
                        self.display.join(&path).to_string_lossy().into_owned()
                    } else {
                        shown.clone()
                    };
                    if search.to_lowercase().contains(&needle) {
                        let n = name.to_lowercase();
                        hits.push((
                            !n.contains(&needle),
                            !n.starts_with(&needle),
                            search.chars().count(),
                            shown,
                        ));
                    }
                }
            }
        }
        hits.sort();
        hits.truncate(30);
        Ok(json!({"files":hits.into_iter().map(|(_,_,_,s)|s).collect::<Vec<_>>(),"cut":cut}))
    }
}
fn extension(p: &Path) -> String {
    p.extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}
pub(crate) fn image_mime(bytes: &[u8], ext: &str) -> Option<&'static str> {
    // Require format signatures and matching filename extension. SVG and HTML
    // never enter this path. Limits and browser raster decoding remain separate.
    match ext {
        "png"
            if bytes.len() >= 24
                && bytes.starts_with(b"\x89PNG\r\n\x1a\n")
                && &bytes[12..16] == b"IHDR"
                && dimensions(
                    u32::from_be_bytes(bytes[16..20].try_into().ok()?),
                    u32::from_be_bytes(bytes[20..24].try_into().ok()?),
                ) =>
        {
            Some("image/png")
        }
        "jpg" | "jpeg"
            if bytes.len() > 4
                && bytes.starts_with(b"\xff\xd8\xff")
                && jpeg_dimensions(bytes).is_some_and(|(w, h)| dimensions(w, h)) =>
        {
            Some("image/jpeg")
        }
        "gif"
            if bytes.len() >= 10
                && (bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a"))
                && dimensions(
                    u16::from_le_bytes(bytes[6..8].try_into().ok()?) as u32,
                    u16::from_le_bytes(bytes[8..10].try_into().ok()?) as u32,
                ) =>
        {
            Some("image/gif")
        }
        "webp"
            if bytes.len() >= 30
                && bytes.starts_with(b"RIFF")
                && &bytes[8..12] == b"WEBP"
                && webp_dimensions(bytes).is_some_and(|(w, h)| dimensions(w, h)) =>
        {
            Some("image/webp")
        }
        _ => None,
    }
}
fn dimensions(w: u32, h: u32) -> bool {
    w > 0 && h > 0 && w <= 8192 && h <= 8192 && u64::from(w) * u64::from(h) <= 16_000_000
}
fn jpeg_dimensions(b: &[u8]) -> Option<(u32, u32)> {
    let mut i = 2;
    while i + 4 < b.len() {
        if b[i] != 0xff {
            return None;
        }
        while i < b.len() && b[i] == 0xff {
            i += 1;
        }
        let m = *b.get(i)?;
        i += 1;
        if matches!(m, 0xd8..=0xda) {
            return None;
        }
        let len = u16::from_be_bytes(b.get(i..i + 2)?.try_into().ok()?) as usize;
        if len < 2 || i.checked_add(len)? > b.len() {
            return None;
        }
        if matches!(m,0xc0..=0xc3|0xc5..=0xc7|0xc9..=0xcb|0xcd..=0xcf) && len >= 7 {
            let h = u16::from_be_bytes(b.get(i + 3..i + 5)?.try_into().ok()?) as u32;
            let w = u16::from_be_bytes(b.get(i + 5..i + 7)?.try_into().ok()?) as u32;
            return Some((w, h));
        }
        i += len;
    }
    None
}
fn webp_dimensions(b: &[u8]) -> Option<(u32, u32)> {
    let x = |p: usize| -> Option<u32> {
        Some(u32::from_le_bytes([*b.get(p)?, *b.get(p + 1)?, *b.get(p + 2)?, 0]) + 1)
    };
    match b.get(12..16)? {
        b"VP8X" => Some((x(24)?, x(27)?)),
        b"VP8L" if *b.get(20)? == 0x2f => {
            let v = u32::from_le_bytes(b.get(21..25)?.try_into().ok()?);
            Some(((v & 0x3fff) + 1, ((v >> 14) & 0x3fff) + 1))
        }
        b"VP8 " if b.get(23..26)? == b"\x9d\x01\x2a" => Some((
            (u16::from_le_bytes(b.get(26..28)?.try_into().ok()?) & 0x3fff) as u32,
            (u16::from_le_bytes(b.get(28..30)?.try_into().ok()?) & 0x3fff) as u32,
        )),
        _ => None,
    }
}
