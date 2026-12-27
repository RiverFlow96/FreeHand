//! Git command batching with CreateProcessW UTF-16 command length accounting.
#![forbid(unsafe_code)]

fn quoted_units(argv: &[String]) -> usize {
    let mut count = 1; // terminating NUL
    for (i, arg) in argv.iter().enumerate() {
        if i > 0 {
            count += 1;
        }
        let quoted = arg.is_empty() || arg.contains([' ', '\t']);
        if quoted {
            count += 2;
        }
        let mut slash = 0;
        for c in arg.chars() {
            match c {
                '\\' => slash += 1,
                '"' => {
                    count += slash * 2 + 2;
                    slash = 0;
                }
                _ => {
                    count += slash + c.len_utf16();
                    slash = 0;
                }
            }
        }
        count += slash * if quoted { 2 } else { 1 };
    }
    count
}

fn group_paths(
    prefix: &[String],
    paths: &[String],
    limit: Option<usize>,
) -> Result<Vec<Vec<String>>, String> {
    let Some(limit) = limit else {
        return Ok(paths.chunks(200).map(<[String]>::to_vec).collect());
    };
    let available = limit.saturating_sub(quoted_units(prefix));
    let mut groups: Vec<Vec<String>> = Vec::new();
    let mut room = 0;
    for path in paths {
        let size = quoted_units(std::slice::from_ref(path));
        if size > available {
            return Err("freehand.gitpaths.TooLong: A path is too long for Git on Windows. Shorten the working or session folder path.".into());
        }
        if groups.last().is_none_or(|group| group.len() >= 200) || size > room {
            groups.push(Vec::new());
            room = available;
        }
        if let Some(last) = groups.last_mut() {
            last.push(path.clone());
        }
        room -= size;
    }
    Ok(groups)
}

pub fn batches_for_limit(
    prefix: Vec<String>,
    paths: Vec<String>,
    limit: serde_json::Value,
) -> Result<Vec<Vec<String>>, String> {
    // Python permits arbitrary precision integers. A positive budget larger than
    // usize::MAX cannot be exhausted by an in-memory vector on this platform.
    let budget = if limit.is_null() {
        None
    } else if let Some(n) = limit.as_i64() {
        Some(usize::try_from(n).unwrap_or(if n < 0 { 0 } else { usize::MAX }))
    } else if let Some(n) = limit.as_u64() {
        Some(usize::try_from(n).unwrap_or(usize::MAX))
    } else if let Some(n) = limit.get("$int").and_then(serde_json::Value::as_str) {
        Some(if n.starts_with('-') {
            0
        } else {
            n.parse::<usize>().unwrap_or(usize::MAX)
        })
    } else {
        return Err("TypeError: unsupported limit".into());
    };
    group_paths(&prefix, &paths, budget)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn batches_at_most_200_and_preserves_order() {
        let paths: Vec<_> = (0..401).map(|n| format!("file {n}.txt")).collect();
        let groups = batches_for_limit(vec![], paths.clone(), serde_json::Value::Null).unwrap();
        assert_eq!(
            groups.iter().map(Vec::len).collect::<Vec<_>>(),
            [200, 200, 1]
        );
        assert_eq!(groups.concat(), paths);
    }
    #[test]
    fn windows_counts_quotes_and_utf16() {
        assert_eq!(quoted_units(&["a".into(), "b c".into()]), 8);
        assert_eq!(quoted_units(&["😀".into()]), 3);
        assert_eq!(quoted_units(&["".into()]), 3);
        let prefix = vec!["git".into(), "checkout".into()];
        let paths: Vec<String> = vec!["path with spaces".into(), "second file".into()];
        let limit = quoted_units(&prefix) + quoted_units(&[paths[0].clone()]);
        let groups =
            batches_for_limit(prefix.clone(), paths.clone(), serde_json::json!(limit)).unwrap();
        assert_eq!(groups.len(), 2);
        assert!(
            groups
                .into_iter()
                .all(|g| quoted_units(&[prefix.clone(), g].concat()) <= limit)
        );
        assert!(batches_for_limit(prefix.clone(), paths.clone(), serde_json::json!(5)).is_err());
    }
}
