//! Validates explicitly detached finalized conversational histories. Only
//! visible message text and allowlisted historical tool metadata may survive.
use crate::{
    image_import::{Approvals, MAX_TURN_IMAGES},
    pictures::Picture,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashSet, VecDeque},
    io,
};

pub(crate) const MAX_TEXT: usize = 128_000;
const MAX_TURNS: usize = 256;
const MAX_EVENTS: usize = 4096;
const MAX_TURN_EVENTS: usize = 128;
const MAX_TOOL_CALLS: usize = 1024;
const MAX_DURATION_TENTHS: u64 = 864_000;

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
            return Err(reject("only one plain text message block is supported"));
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum ToolKind {
    Bash,
    Question,
}
impl ToolKind {
    fn parse(v: &Value) -> io::Result<Self> {
        match v.as_str() {
            Some("bash") => Ok(Self::Bash),
            Some("request_user_input") => Ok(Self::Question),
            _ => Err(reject("unsupported historical tool")),
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum QuestionStatus {
    Answered,
    Skipped,
}
impl QuestionStatus {
    fn parse(value: &Value) -> io::Result<Self> {
        match value.as_str() {
            Some("answered") => Ok(Self::Answered),
            Some("skipped") => Ok(Self::Skipped),
            _ => Err(reject("historical question is unresolved or unsupported")),
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::Answered => "answered",
            Self::Skipped => "skipped",
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) enum HistoricalTool {
    Bash {
        exit_code: i32,
        killed: bool,
        duration_tenths: u64,
    },
    Question {
        answered: bool,
    },
}
impl HistoricalTool {
    pub(crate) fn record(&self, at: f64, turn: &Value) -> Value {
        match self {
            Self::Bash {
                exit_code,
                killed,
                duration_tenths,
            } => json!({"kind":"imported_tool","ts":at,"turn":turn,"tool":"bash",
                    "exit_code":exit_code,"killed":killed,"duration_tenths":duration_tenths}),
            Self::Question { answered } => {
                json!({"kind":"imported_tool","ts":at,"turn":turn,"tool":"request_user_input",
                    "status":if *answered {"answered"} else {"skipped"}})
            }
        }
    }
}

/// Never interpret original command arguments, outputs, links or tool IDs
/// as executable records. Render only fixed labels and strictly bounded metadata.
pub(crate) fn tool_view(record: &Value) -> io::Result<Value> {
    let kind = ToolKind::parse(&record["tool"])?;
    let (name, args, ok, status, output) = match kind {
        ToolKind::Bash => {
            let exit = record["exit_code"]
                .as_i64()
                .and_then(|v| i32::try_from(v).ok())
                .ok_or_else(|| reject("invalid historical exit status"))?;
            let killed = record["killed"]
                .as_bool()
                .ok_or_else(|| reject("invalid historical kill status"))?;
            let duration = record["duration_tenths"]
                .as_u64()
                .filter(|v| *v <= MAX_DURATION_TENTHS)
                .ok_or_else(|| reject("invalid historical duration"))?;
            let took = format!("{}.{:01}s", duration / 10, duration % 10);
            (
                "bash",
                json!({"description":"Imported historical Bash (arguments omitted)"}),
                exit == 0 && !killed,
                if killed {
                    format!("Historical · killed · {took}")
                } else {
                    format!("Historical · exit {exit} · {took}")
                },
                "Original command and output withheld. No command was run during adoption.",
            )
        }
        ToolKind::Question => {
            let status = QuestionStatus::parse(&record["status"])?;
            (
                "request_user_input",
                json!({"questions":[{"title":"Imported historical question"}]}),
                true,
                format!("Historical · {}", status.label()),
                "Original question and answer withheld. No question was sent during adoption.",
            )
        }
    };
    Ok(
        json!({"type":"tool","name":name,"args":args,"done":true,"ok":ok,
        "status":status,"output":output,"at":record["ts"].as_f64().filter(|v| v.is_finite() && *v >= 0.0)}),
    )
}

#[derive(Clone, Debug)]
pub(crate) enum ImportedEvent {
    Assistant(String),
    Tool(HistoricalTool),
}
pub(crate) struct ImportedTurn {
    pub(crate) user: String,
    pub(crate) pictures: Vec<Picture>,
    pub(crate) events: Vec<ImportedEvent>,
}
impl ImportedTurn {
    pub(crate) fn text_bytes(&self) -> usize {
        self.user.len()
            + self
                .events
                .iter()
                .map(|e| match e {
                    ImportedEvent::Assistant(s) => s.len(),
                    ImportedEvent::Tool(_) => 0,
                })
                .sum::<usize>()
    }
    pub(crate) fn tool_count(&self) -> usize {
        self.events
            .iter()
            .filter(|e| matches!(e, ImportedEvent::Tool(_)))
            .count()
    }
}

enum Evidence {
    User(String, Vec<Picture>),
    Assistant(String),
    Tool {
        kind: ToolKind,
        args: Value,
        result: Option<ResultEvidence>,
    },
}
enum ResultEvidence {
    Bash {
        exit_code: Option<i32>,
        duration_tenths: Option<u64>,
    },
    Question {
        status: QuestionStatus,
        digest: String,
    },
}

fn command_args(value: &Value) -> io::Result<Value> {
    let raw = value
        .as_str()
        .filter(|s| s.len() <= MAX_TEXT)
        .ok_or_else(|| reject("invalid or oversized historical tool arguments"))?;
    let args = serde_json::from_str::<Value>(raw)
        .map_err(|_| reject("malformed historical tool arguments"))?;
    if !args.is_object() {
        return Err(reject("historical tool arguments are not an object"));
    }
    Ok(args)
}

fn terminal_tenths(value: &str) -> Option<u64> {
    let (whole, frac) = value.split_once('.')?;
    if frac.len() != 1
        || !frac.bytes().all(|b| b.is_ascii_digit())
        || whole.is_empty()
        || !whole.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let tenths = whole
        .parse::<u64>()
        .ok()?
        .checked_mul(10)?
        .checked_add(frac.parse().ok()?)?;
    (tenths <= MAX_DURATION_TENTHS).then_some(tenths)
}

fn question_result(raw: &str) -> io::Result<QuestionStatus> {
    let data: Value =
        serde_json::from_str(raw).map_err(|_| reject("invalid historical question result"))?;
    let status = QuestionStatus::parse(&data["status"])?;
    if status == QuestionStatus::Answered
        && data["answers"]
            .as_array()
            .is_none_or(|v| v.is_empty() || v.len() > 32)
    {
        return Err(reject("invalid historical question answers"));
    }
    Ok(status)
}

fn result_evidence(kind: ToolKind, raw: &Value) -> io::Result<ResultEvidence> {
    let output = raw
        .as_str()
        .filter(|s| s.len() <= MAX_TEXT)
        .ok_or_else(|| reject("invalid or oversized historical tool result"))?;
    match kind {
        ToolKind::Bash => {
            // Original Python runtime includes a final exit or timeout marker
            // in the tool result. Cross-check it with journal metadata.
            let tail = output
                .lines()
                .last()
                .ok_or_else(|| reject("missing historical Bash status"))?;
            if let Some(rest) = tail
                .strip_prefix("[exit ")
                .and_then(|s| s.strip_suffix("s]"))
            {
                let (exit, duration) = rest
                    .split_once(", ")
                    .ok_or_else(|| reject("invalid historical Bash status"))?;
                let exit_code = exit
                    .parse::<i32>()
                    .map_err(|_| reject("invalid historical Bash exit code"))?;
                let duration = terminal_tenths(duration)
                    .ok_or_else(|| reject("invalid historical Bash duration"))?;
                Ok(ResultEvidence::Bash {
                    exit_code: Some(exit_code),
                    duration_tenths: Some(duration),
                })
            } else if let Some(timeout) = tail
                .strip_prefix("[killed after ")
                .and_then(|s| s.strip_suffix("s timeout]"))
                && timeout
                    .parse::<f64>()
                    .ok()
                    .is_some_and(|v| v.is_finite() && v > 0.0 && v <= 86400.0)
            {
                Ok(ResultEvidence::Bash {
                    exit_code: None,
                    duration_tenths: None,
                })
            } else {
                Err(reject(
                    "historical Bash result lacks original terminal marker",
                ))
            }
        }
        ToolKind::Question => Ok(ResultEvidence::Question {
            status: question_result(output)?,
            digest: format!("{:x}", Sha256::digest(output.as_bytes())),
        }),
    }
}

fn digest_result(evidence: ResultEvidence, journal: &Value) -> io::Result<HistoricalTool> {
    match evidence {
        ResultEvidence::Bash {
            exit_code,
            duration_tenths,
        } => {
            let actual = journal["exit_code"]
                .as_i64()
                .and_then(|v| i32::try_from(v).ok())
                .ok_or_else(|| reject("invalid journal Bash exit status"))?;
            let killed = journal["killed"]
                .as_bool()
                .ok_or_else(|| reject("invalid journal Bash kill status"))?;
            let duration = journal["duration_s"]
                .as_f64()
                .filter(|v| v.is_finite() && *v >= 0.0 && *v <= 86400.0)
                .and_then(|v| terminal_tenths(&format!("{v:.1}")))
                .ok_or_else(|| reject("invalid journal Bash duration"))?;
            if killed != exit_code.is_none()
                || exit_code.is_some_and(|v| v != actual)
                || duration_tenths.is_some_and(|v| v != duration)
            {
                return Err(reject("journal and transcript tool results differ"));
            }
            Ok(HistoricalTool::Bash {
                exit_code: actual,
                killed,
                duration_tenths: duration,
            })
        }
        ResultEvidence::Question { status, digest } => {
            let result = journal["result"]
                .as_str()
                .filter(|s| s.len() <= MAX_TEXT)
                .ok_or_else(|| reject("invalid journal question result"))?;
            if question_result(result)? != status
                || format!("{:x}", Sha256::digest(result.as_bytes())) != digest
            {
                return Err(reject("journal and transcript question results differ"));
            }
            Ok(HistoricalTool::Question {
                answered: status == QuestionStatus::Answered,
            })
        }
    }
}

fn call_id(value: &Value) -> io::Result<&str> {
    value
        .as_str()
        .filter(|s| {
            !s.is_empty()
                && s.len() <= 160
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        })
        .ok_or_else(|| reject("invalid historical call ID"))
}

fn user_message(
    content: &Value,
    approved: &mut Approvals,
    load: &impl Fn(&str) -> io::Result<Vec<u8>>,
) -> io::Result<(String, Vec<Picture>)> {
    if let Some(parts) = content.as_array()
        && parts.len() > 1
    {
        if parts.len() > MAX_TURN_IMAGES + 1
            || !matches!(parts[0]["type"].as_str(), Some("input_text" | "text"))
        {
            return Err(reject("unsupported historical user image message"));
        }
        let message = text(&parts[0]["text"], "user")?;
        let mut pictures = Vec::new();
        for block in &parts[1..] {
            pictures.push(approved.picture(block, load)?);
        }
        Ok((message, pictures))
    } else {
        Ok((text(content, "user")?, Vec::new()))
    }
}

fn transcript_evidence(
    tx: &Value,
    approved: &mut Approvals,
    load: &impl Fn(&str) -> io::Result<Vec<u8>>,
) -> io::Result<Vec<Evidence>> {
    let items = tx["items"]
        .as_array()
        .ok_or_else(|| reject("missing transcript items"))?;
    if items.len() > MAX_EVENTS * 4 {
        return Err(reject("transcript record limit exceeded"));
    }
    let mut expected = Vec::new();
    let mut seen = HashSet::new();
    let mut pending = VecDeque::<(&str, usize)>::new();
    let mut started = false;
    for item in items {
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
        match item["type"].as_str() {
            Some("function_call") if item["role"].is_null() && started => {
                let id = call_id(&item["call_id"])?;
                if seen.len() >= MAX_TOOL_CALLS || !seen.insert(id) {
                    return Err(reject("duplicate or excessive historical tool calls"));
                }
                let kind = ToolKind::parse(&item["name"])?;
                pending.push_back((id, expected.len()));
                expected.push(Evidence::Tool {
                    kind,
                    args: command_args(&item["arguments"])?,
                    result: None,
                });
            }
            Some("function_call_output") if item["role"].is_null() => {
                let id = call_id(&item["call_id"])?;
                let (wanted, index) = pending
                    .pop_front()
                    .ok_or_else(|| reject("orphan historical tool result"))?;
                if wanted != id {
                    return Err(reject("historical call/result order mismatch"));
                }
                let Evidence::Tool { kind, result, .. } = &mut expected[index] else {
                    return Err(reject("invalid historical tool evidence"));
                };
                *result = Some(result_evidence(*kind, &item["output"])?);
            }
            None | Some("message")
                if pending.is_empty()
                    && item
                        .get("tool_calls")
                        .is_none_or(|x| x.is_null() || x.as_array().is_some_and(Vec::is_empty)) =>
            {
                match item["role"].as_str() {
                    Some("user")
                        if !started || matches!(expected.last(), Some(Evidence::Assistant(_))) =>
                    {
                        let (s, pictures) = user_message(&item["content"], approved, load)?;
                        if s.trim() != s {
                            return Err(reject(
                                "message whitespace cannot be losslessly committed",
                            ));
                        }
                        expected.push(Evidence::User(s, pictures));
                        started = true;
                    }
                    Some("assistant") if started => {
                        expected.push(Evidence::Assistant(text(&item["content"], "assistant")?))
                    }
                    _ => return Err(reject("unsupported role or unfinished turn")),
                }
            }
            _ => return Err(reject("unsupported history record or unfinished tool call")),
        }
        if expected.len() > MAX_EVENTS {
            return Err(reject("visible history event limit exceeded"));
        }
    }
    if !pending.is_empty() || !matches!(expected.last(), Some(Evidence::Assistant(_))) {
        return Err(reject("unfinished or empty transcript history"));
    }
    Ok(expected)
}

fn push_turn(turns: &mut Vec<ImportedTurn>, current: ImportedTurn) -> io::Result<()> {
    if !matches!(current.events.last(), Some(ImportedEvent::Assistant(_)))
        || turns.len() >= MAX_TURNS
    {
        return Err(reject("unfinished or oversized turn sequence"));
    }
    turns.push(current);
    Ok(())
}

pub(crate) fn parse(
    tx: &Value,
    journal: &[u8],
    approved: &mut Approvals,
    load: impl Fn(&str) -> io::Result<Vec<u8>>,
) -> io::Result<Vec<ImportedTurn>> {
    let mut expected = transcript_evidence(tx, approved, &load)?.into_iter();
    approved.finish()?;
    if !journal.ends_with(b"\n") {
        return Err(reject("journal has an incomplete trailing record"));
    }
    let mut turns = Vec::new();
    let mut current = None::<ImportedTurn>;
    let mut pending = None::<(ToolKind, ResultEvidence)>;
    for (count, raw) in journal[..journal.len() - 1]
        .split(|b| *b == b'\n')
        .enumerate()
    {
        if count >= MAX_EVENTS * 4 {
            return Err(reject("journal record limit exceeded"));
        }
        let v = serde_json::from_slice::<Value>(raw).map_err(|_| reject("invalid journal JSON"))?;
        if pending.is_some() && !matches!(v["kind"].as_str(), Some("tool_result" | "reasoning")) {
            return Err(reject("unfinished journal tool call"));
        }
        match v["kind"].as_str() {
            Some("user")
                if ["queued", "steered", "context_only"]
                    .iter()
                    .all(|k| v[*k].is_null() || v[*k] == false) =>
            {
                let s = text(&v["text"], "user")?;
                let Some(Evidence::User(expected_user, pictures)) = expected.next() else {
                    return Err(reject("journal and transcript user messages differ"));
                };
                let count = if v["images"].is_null() {
                    0
                } else {
                    v["images"]
                        .as_u64()
                        .ok_or_else(|| reject("invalid historical image count"))?
                };
                if expected_user != s || count != pictures.len() as u64 {
                    return Err(reject(
                        "journal and transcript user messages or image counts differ",
                    ));
                }
                if let Some(turn) = current.take() {
                    push_turn(&mut turns, turn)?;
                }
                current = Some(ImportedTurn {
                    user: s,
                    pictures,
                    events: Vec::new(),
                });
            }
            Some("assistant") => {
                let s = text(&v["text"], "assistant")?;
                if !matches!(expected.next(), Some(Evidence::Assistant(e)) if e == s) {
                    return Err(reject("journal and transcript assistant messages differ"));
                }
                current
                    .as_mut()
                    .ok_or_else(|| reject("missing historical user turn"))?
                    .events
                    .push(ImportedEvent::Assistant(s));
            }
            Some("tool_call") => {
                let kind = ToolKind::parse(&v["tool"])?;
                let args = command_args(&v["args"])?;
                let Some(Evidence::Tool {
                    kind: wanted,
                    args: expected_args,
                    result: Some(result),
                }) = expected.next()
                else {
                    return Err(reject(
                        "journal lacks matching finalized transcript tool call",
                    ));
                };
                if kind != wanted || args != expected_args || current.is_none() {
                    return Err(reject("journal and transcript tool calls differ"));
                }
                pending = Some((kind, result));
            }
            Some("tool_result") => {
                let kind = ToolKind::parse(&v["tool"])?;
                let (wanted, result) = pending
                    .take()
                    .ok_or_else(|| reject("orphan historical journal tool result"))?;
                if kind != wanted {
                    return Err(reject("journal tool result does not match invocation"));
                }
                let tool = digest_result(result, &v)?;
                current
                    .as_mut()
                    .ok_or_else(|| reject("missing historical user turn"))?
                    .events
                    .push(ImportedEvent::Tool(tool));
            }
            Some("model_call") if v["status"] == "completed" && v["purpose"].is_null() => (),
            Some("reasoning") => (),
            Some("turn_end" | "finish")
                if matches!(v["status"].as_str(), Some("replied" | "done"))
                    && current.as_ref().is_some_and(|t| {
                        matches!(t.events.last(), Some(ImportedEvent::Assistant(_)))
                    }) => {}
            _ => {
                return Err(reject(
                    "journal contains unsupported or unfinished activity",
                ));
            }
        }
        if current
            .as_ref()
            .is_some_and(|t| t.events.len() > MAX_TURN_EVENTS)
        {
            return Err(reject("historical turn exceeds event limit"));
        }
    }
    if pending.is_some() || expected.next().is_some() {
        return Err(reject(
            "journal and transcript history differ or are incomplete",
        ));
    }
    push_turn(
        &mut turns,
        current.ok_or_else(|| reject("empty finalized history"))?,
    )?;
    Ok(turns)
}
