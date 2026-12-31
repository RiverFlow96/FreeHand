//! User-supplied raster attachments for deterministic native turns. Never sent
//! to a provider. The same durable redo that commits the transcript first
//! materializes numbered images, so reload and journal offsets stay in sync.
use base64::{Engine, engine::general_purpose::STANDARD};
use cap_fs_ext::DirExt;
use cap_std::fs::Dir;
use serde_json::{Value, json};
use std::io;

pub const MAX_TOTAL: usize = 4_000_000;
const MAX_COUNT: usize = 4;
fn invalid(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, msg)
}
#[derive(Clone)]
pub struct Picture {
    pub bytes: Vec<u8>,
    pub extension: &'static str,
    pub mime: &'static str,
}
impl Picture {
    pub(crate) fn from_bytes(bytes: Vec<u8>) -> io::Result<Self> {
        if bytes.len() > MAX_TOTAL {
            return Err(io::Error::new(
                io::ErrorKind::FileTooLarge,
                "Attachment exceeds limit",
            ));
        }
        let Some((extension, mime)) = ["png", "jpg", "gif", "webp"]
            .into_iter()
            .find_map(|e| crate::files::image_mime(&bytes, e).map(|m| (e, m)))
        else {
            return Err(invalid("Unsupported or invalid raster attachment"));
        };
        Ok(Self {
            bytes,
            extension,
            mime,
        })
    }
    pub fn base64(&self) -> String {
        STANDARD.encode(&self.bytes)
    }
}
fn decode(s: &str) -> io::Result<Vec<u8>> {
    if s.len() > MAX_TOTAL.div_ceil(3) * 4 {
        return Err(io::Error::new(
            io::ErrorKind::FileTooLarge,
            "Attachment exceeds limit",
        ));
    }
    STANDARD
        .decode(s)
        .map_err(|_| invalid("Invalid attachment encoding"))
}
pub fn valid_name(s: &str) -> bool {
    s.rsplit_once('.').is_some_and(|(n, e)| {
        n.len() == 4
            && n.bytes().all(|b| b.is_ascii_digit())
            && n != "0000"
            && matches!(e, "png" | "jpg" | "gif" | "webp")
    })
}
pub fn input(data: &Value, load: impl Fn(&str) -> io::Result<Vec<u8>>) -> io::Result<Vec<Picture>> {
    let array = |k: &str| -> io::Result<&[Value]> {
        match data.get(k) {
            None | Some(Value::Null) => Ok(&[]),
            Some(v) => v
                .as_array()
                .map(Vec::as_slice)
                .ok_or_else(|| invalid("Invalid attachment list")),
        }
    };
    let images = array("images")?;
    let previous = array("pictures")?;
    if images.len() + previous.len() > MAX_COUNT {
        return Err(invalid("At most four images per native preview turn"));
    }
    let mut total = 0;
    let mut out = Vec::new();
    for item in images {
        if item
            .as_object()
            .is_none_or(|o| o.keys().any(|k| !["name", "data"].contains(&k.as_str())))
        {
            return Err(invalid("Unexpected image fields"));
        }
        let bytes = decode(
            item["data"]
                .as_str()
                .ok_or_else(|| invalid("Missing base64 data"))?,
        )?;
        total += bytes.len();
        if total > MAX_TOTAL {
            return Err(io::Error::new(
                io::ErrorKind::FileTooLarge,
                "Total images exceed limit",
            ));
        }
        out.push(Picture::from_bytes(bytes)?);
    }
    for name in previous {
        let name = name
            .as_str()
            .filter(|s| valid_name(s))
            .ok_or_else(|| invalid("Invalid previous picture name"))?;
        let bytes = load(name)?;
        total += bytes.len();
        if total > MAX_TOTAL {
            return Err(io::Error::new(
                io::ErrorKind::FileTooLarge,
                "Total images exceed limit",
            ));
        }
        out.push(Picture::from_bytes(bytes)?);
    }
    Ok(out)
}
pub fn numbered(dir: &Dir, start: usize, pics: &[Picture]) -> io::Result<Vec<Value>> {
    let images = dir.open_dir_nofollow("images")?;
    let mut numbers = std::collections::BTreeSet::new();
    for entry in images.entries()? {
        let e = entry?;
        let Some(name) = e.file_name().to_str().map(str::to_owned) else {
            return Err(invalid("Invalid picture entry"));
        };
        if name.starts_with(".native-") && name.ends_with(".tmp") {
            continue;
        }
        if !valid_name(&name) || !e.file_type()?.is_file() {
            return Err(invalid("Unexpected attachment entry"));
        }
        if !numbers.insert(
            name[..4]
                .parse::<usize>()
                .map_err(|_| invalid("Invalid attachment number"))?,
        ) {
            return Err(invalid("Duplicate picture number"));
        }
    }
    if numbers.len() != start || numbers.iter().copied().ne(1..=start) {
        return Err(invalid("Attachment files do not match journal history"));
    }
    let mut out = Vec::new();
    for (i, pic) in pics.iter().enumerate() {
        let n = start
            .checked_add(i + 1)
            .filter(|n| *n <= 9999)
            .ok_or_else(|| invalid("Attachment count limit reached"))?;
        out.push(json!({"name":format!("{n:04}.{}",pic.extension),"data":pic.base64()}));
    }
    Ok(out)
}
pub fn redo_item(v: &Value) -> io::Result<(String, Vec<u8>)> {
    let name = v["name"]
        .as_str()
        .filter(|s| valid_name(s))
        .ok_or_else(|| invalid("Invalid pending picture filename"))?;
    let bytes = decode(
        v["data"]
            .as_str()
            .ok_or_else(|| invalid("Invalid pending image bytes"))?,
    )?;
    let pic = Picture::from_bytes(bytes)?;
    if !name.ends_with(&format!(".{}", pic.extension)) {
        return Err(invalid("Pending picture format mismatch"));
    }
    Ok((name.to_owned(), pic.bytes))
}
