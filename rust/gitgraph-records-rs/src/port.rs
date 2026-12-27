//! Pure Git record parsing. Git process settings, timeout and bounds remain in the caller.
#![forbid(unsafe_code)]
use serde_json::{Value, json};

fn oid(s: &str) -> bool {
    matches!(s.len(), 40 | 64)
        && s.bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

// Python's Unicode whitespace also includes the four information separators.
fn py_whitespace(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

// Unicode decimal digits accepted by Python re \d and int(), from Python 3.12 Unicode data.
// Each entry represents one contiguous ten-digit set.
fn decimal(c: char) -> Option<u32> {
    let cp = c as u32;
    DECIMAL_ZEROS
        .iter()
        .find_map(|&z| (cp >= z && cp - z < 10).then(|| cp - z))
}

fn timestamp(s: &str) -> Option<Value> {
    let (negative, digits) = s.strip_prefix('-').map_or((false, s), |v| (true, v));
    let count = digits.chars().count();
    if !(1..=20).contains(&count) {
        return None;
    }
    let mut n = 0_i128;
    for c in digits.chars() {
        n = n * 10 + i128::from(decimal(c)?);
    }
    if negative {
        n = -n;
    }
    if let Ok(small) = i64::try_from(n)
        && small.unsigned_abs() <= 9_007_199_254_740_992
    {
        return Some(json!(small));
    }
    // rust-anything Python bridge preserves integers outside the JSON safe range.
    Some(json!({"$int":n.to_string()}))
}

pub fn parse_ref_record(line: String) -> Result<Value, String> {
    let fields: Vec<_> = line.split('\t').collect();
    if fields.len() != 6 {
        return Ok(json!({"error":"Invalid Git ref data."}));
    }
    Ok(json!({"fields":fields}))
}

pub fn parse_commit_records(raw: String) -> Result<Value, String> {
    let fields: Vec<_> = raw.split('\0').collect();
    if fields.last() != Some(&"") || (fields.len() - 1) % 5 != 0 {
        return Ok(json!({"error":"Invalid Git history records."}));
    }
    let mut commits = Vec::with_capacity((fields.len() - 1) / 5);
    for row in fields[..fields.len() - 1].as_chunks::<5>().0 {
        let parents: Vec<_> = row[1]
            .split(py_whitespace)
            .filter(|s| !s.is_empty())
            .collect();
        let Some(stamp) = timestamp(row[2]) else {
            return Ok(json!({"error":"Invalid Git commit data."}));
        };
        if !oid(row[0]) || !parents.iter().all(|s| oid(s)) {
            return Ok(json!({"error":"Invalid Git commit data."}));
        }
        commits.push(json!({
            "oid":row[0],
            "parents":parents,
            "time":stamp,
            "author":row[3].chars().take(500).collect::<String>(),
            "subject":row[4].chars().take(2000).collect::<String>()
        }));
    }
    Ok(json!({"commits":commits}))
}

const DECIMAL_ZEROS: [u32; 68] = [
    0x30, 0x660, 0x6f0, 0x7c0, 0x966, 0x9e6, 0xa66, 0xae6, 0xb66, 0xbe6, 0xc66, 0xce6, 0xd66,
    0xde6, 0xe50, 0xed0, 0xf20, 0x1040, 0x1090, 0x17e0, 0x1810, 0x1946, 0x19d0, 0x1a80, 0x1a90,
    0x1b50, 0x1bb0, 0x1c40, 0x1c50, 0xa620, 0xa8d0, 0xa900, 0xa9d0, 0xa9f0, 0xaa50, 0xabf0, 0xff10,
    0x104a0, 0x10d30, 0x11066, 0x110f0, 0x11136, 0x111d0, 0x112f0, 0x11450, 0x114d0, 0x11650,
    0x116c0, 0x11730, 0x118e0, 0x11950, 0x11c50, 0x11d50, 0x11da0, 0x11f50, 0x16a60, 0x16ac0,
    0x16b50, 0x1d7ce, 0x1d7d8, 0x1d7e2, 0x1d7ec, 0x1d7f6, 0x1e140, 0x1e2f0, 0x1e4f0, 0x1e950,
    0x1fbf0,
];
