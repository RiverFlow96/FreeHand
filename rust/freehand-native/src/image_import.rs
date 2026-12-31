//! Explicitly selected user PNGs from detached snapshots. Never load a
//! filesystem path or URL from transcript text. Exact source hashes authorize
//! each occurrence; output is a bounded, inert raster with metadata removed.
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{collections::HashSet, io};

use crate::pictures::{MAX_TOTAL, Picture};

const MAX_SESSION_IMAGES: usize = 64;
pub(crate) const MAX_TURN_IMAGES: usize = 4;

fn reject(reason: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

pub(crate) fn digest_name(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub(crate) struct Approvals {
    digests: Vec<String>,
    consumed: usize,
    bytes: usize,
}

impl Approvals {
    pub(crate) fn parse(raw: Option<&[u8]>) -> io::Result<Self> {
        let mut digests = Vec::new();
        if let Some(raw) = raw {
            let data: Value = serde_json::from_slice(raw)
                .map_err(|_| reject("invalid historical image approval JSON"))?;
            if data.as_object().is_none_or(|o| o.len() != 2) || data["schema"] != 1 {
                return Err(reject("invalid historical image approval schema"));
            }
            let values = data["sha256"]
                .as_array()
                .filter(|v| v.len() <= MAX_SESSION_IMAGES)
                .ok_or_else(|| reject("invalid or oversized historical image approval list"))?;
            for v in values {
                digests.push(
                    v.as_str()
                        .filter(|s| digest_name(s))
                        .ok_or_else(|| reject("invalid historical image approval digest"))?
                        .to_owned(),
                );
            }
        }
        Ok(Self {
            digests,
            consumed: 0,
            bytes: 0,
        })
    }

    pub(crate) fn source_bytes(&self) -> usize {
        self.bytes
    }

    pub(crate) fn finish(&self) -> io::Result<()> {
        if self.consumed != self.digests.len() {
            return Err(reject(
                "historical image approval does not match selected history",
            ));
        }
        Ok(())
    }

    pub(crate) fn picture(
        &mut self,
        block: &Value,
        load: &impl Fn(&str) -> io::Result<Vec<u8>>,
    ) -> io::Result<Picture> {
        let digest = self.digests.get(self.consumed).ok_or_else(|| {
            reject("historical image requires an explicit matching SHA-256 approval")
        })?;
        if block["type"] != "input_image"
            || block.as_object().is_none_or(|o| {
                o.keys()
                    .any(|k| !matches!(k.as_str(), "type" | "image_url" | "detail"))
            })
            || !matches!(
                block["detail"].as_str(),
                None | Some("auto" | "low" | "high")
            )
            || block
                .get("detail")
                .is_some_and(|d| !d.is_string() && !d.is_null())
        {
            return Err(reject("unsupported historical image block"));
        }
        let url = block["image_url"]
            .as_str()
            .ok_or_else(|| reject("invalid historical image reference"))?;
        let raw = if let Some(encoded) = url.strip_prefix("data:image/png;base64,") {
            if encoded.len() > MAX_TOTAL.div_ceil(3) * 4 {
                return Err(reject("historical image exceeds byte limit"));
            }
            STANDARD
                .decode(encoded)
                .map_err(|_| reject("invalid historical PNG encoding"))?
        } else if let Some(reference) = url.strip_prefix("freehand-image:") {
            if !digest_name(reference) || reference != digest {
                return Err(reject(
                    "historical image reference does not match explicit approval",
                ));
            }
            load(reference)?
        } else {
            return Err(reject(
                "only approved embedded PNGs or exact local snapshot digests are supported",
            ));
        };
        self.bytes = self
            .bytes
            .checked_add(raw.len())
            .filter(|n| *n <= MAX_TOTAL)
            .ok_or_else(|| reject("historical images exceed session byte limit"))?;
        if format!("{:x}", Sha256::digest(&raw)) != *digest {
            return Err(reject(
                "historical image bytes do not match explicit approval",
            ));
        }
        let normalized = normalize_png(&raw)?;
        self.consumed += 1;
        Picture::from_bytes(normalized)
    }
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut value = u32::MAX;
    for b in bytes {
        value ^= u32::from(*b);
        for _ in 0..8 {
            value = (value >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(value & 1));
        }
    }
    !value
}

/// Validate framing before any native browser receives the bytes. Keep only
/// known visual PNG chunks, remove recognized private metadata. No image
/// decompression or arbitrary profile parser is used in the importer.
fn normalize_png(raw: &[u8]) -> io::Result<Vec<u8>> {
    const MAGIC: &[u8] = b"\x89PNG\r\n\x1a\n";
    if raw.len() > MAX_TOTAL
        || !raw.starts_with(MAGIC)
        || crate::files::image_mime(raw, "png") != Some("image/png")
    {
        return Err(reject(
            "historical PNG signature, size or dimensions invalid",
        ));
    }
    let mut out = MAGIC.to_vec();
    let mut pos = MAGIC.len();
    let mut chunks = 0;
    let mut seen = HashSet::new();
    let mut color = 0;
    let mut depth = 0;
    let mut palette = 0;
    let mut idat = false;
    let mut idat_bytes = 0usize;
    let mut closed_idat = false;
    while pos < raw.len() {
        chunks += 1;
        if chunks > 4096 || raw.len() - pos < 12 {
            return Err(reject("truncated or excessive historical PNG chunks"));
        }
        let n = u32::from_be_bytes(raw[pos..pos + 4].try_into().unwrap()) as usize;
        let end = pos
            .checked_add(n)
            .and_then(|v| v.checked_add(12))
            .filter(|v| *v <= raw.len())
            .ok_or_else(|| reject("invalid historical PNG chunk length"))?;
        let kind = &raw[pos + 4..pos + 8];
        let data = &raw[pos + 8..end - 4];
        let checksum = u32::from_be_bytes(raw[end - 4..end].try_into().unwrap());
        if checksum != crc32(&raw[pos + 4..end - 4]) {
            return Err(reject("historical PNG checksum mismatch"));
        }
        if chunks == 1 && kind != b"IHDR" {
            return Err(reject("historical PNG header must be first"));
        }
        if idat && kind != b"IDAT" {
            closed_idat = true;
        }
        // IDAT may repeat contiguously; known metadata chunks may also repeat.
        let stripped = matches!(kind, b"tEXt" | b"zTXt" | b"iTXt" | b"eXIf" | b"tIME");
        if kind != b"IDAT" && !stripped && !seen.insert(kind) {
            return Err(reject("duplicate historical PNG chunk"));
        }
        match kind {
            b"IHDR" if chunks == 1 && n == 13 => {
                depth = data[8];
                color = data[9];
                let valid = match color {
                    0 => matches!(depth, 1 | 2 | 4 | 8 | 16),
                    2 | 4 | 6 => matches!(depth, 8 | 16),
                    3 => matches!(depth, 1 | 2 | 4 | 8),
                    _ => false,
                };
                if !valid || data[10] != 0 || data[11] != 0 || data[12] > 1 {
                    return Err(reject("unsupported historical PNG header"));
                }
            }
            b"PLTE"
                if !idat
                    && matches!(color, 2 | 3 | 6)
                    && n > 0
                    && n <= 768
                    && n.is_multiple_of(3) =>
            {
                palette = n / 3;
                if color == 3 && palette > (1usize << depth) {
                    return Err(reject("historical PNG palette exceeds bit depth"));
                }
            }
            b"tRNS"
                if !idat
                    && match color {
                        0 => n == 2,
                        2 => n == 6,
                        3 => palette > 0 && n > 0 && n <= palette,
                        _ => false,
                    } =>
            {
                ()
            }
            b"sRGB" if !idat && n == 1 && data[0] <= 3 => (),
            b"gAMA" if !idat && n == 4 => (),
            b"cHRM" if !idat && n == 32 => (),
            b"pHYs" if !idat && n == 9 && data[8] <= 1 => (),
            b"IDAT" if !closed_idat && (color != 3 || palette > 0) => {
                idat = true;
                idat_bytes += n;
            }
            b"IEND" if idat && idat_bytes > 0 && n == 0 && end == raw.len() => {
                out.extend_from_slice(&raw[pos..end]);
                return Ok(out);
            }
            // Strip text, EXIF and modification-time metadata, never copy it.
            _ if stripped => {
                pos = end;
                continue;
            }
            // Unknown chunks, profiles and animated PNG require explicit future support.
            _ => return Err(reject("unsupported or incomplete historical PNG structure")),
        }
        out.extend_from_slice(&raw[pos..end]);
        pos = end;
    }
    Err(reject("historical PNG missing complete image end"))
}
