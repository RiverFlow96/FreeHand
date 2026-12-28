//! Bounded, persist-before-send steering inbox. A transport ambiguity is not
//! a queue retry: intent/accepted/incorporated entries survive for reconciliation.
#![forbid(unsafe_code)]
use crate::provider::{Failure, Result};
use serde_json::{Value, json};

const MAX_MESSAGES: usize = 64;
const MAX_TEXT: usize = 64 * 1024;
const MAX_INBOX: usize = 256 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SteerInput {
    pub id: String,
    pub text: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Queued,
    Sending,
    Accepted,
    Incorporated,
    Deferred,
}
impl State {
    fn name(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Sending => "sending",
            Self::Accepted => "accepted",
            Self::Incorporated => "incorporated",
            Self::Deferred => "deferred",
        }
    }
    fn parse(v: &str) -> Option<Self> {
        Some(match v {
            "queued" => Self::Queued,
            "sending" => Self::Sending,
            "accepted" => Self::Accepted,
            "incorporated" => Self::Incorporated,
            "deferred" => Self::Deferred,
            _ => return None,
        })
    }
}
#[derive(Clone)]
struct Entry {
    input: SteerInput,
    state: State,
}
#[derive(Clone, Default)]
pub struct SteeringInbox {
    entries: Vec<Entry>,
}
pub type PersistFn<'a> = dyn FnMut(&Value) -> Result<()> + Send + 'a;
pub type Persist<'a> = &'a mut PersistFn<'a>;

fn bad() -> Failure {
    Failure::new("Protocol", "invalid steering inbox")
}

impl SteeringInbox {
    pub fn snapshot(&self) -> Value {
        Value::Array(
            self.entries
                .iter()
                .map(|e| {
                    json!({
                        "id":e.input.id, "text":e.input.text, "state":e.state.name()
                    })
                })
                .collect(),
        )
    }
    /// Restoring does not retry ambiguous sends or accepted messages.
    pub fn restore(snapshot: &Value) -> Result<Self> {
        let a = snapshot.as_array().ok_or_else(bad)?;
        let mut inbox = Self::default();
        for item in a {
            let input = SteerInput {
                id: item["id"].as_str().ok_or_else(bad)?.to_owned(),
                text: item["text"].as_str().ok_or_else(bad)?.to_owned(),
            };
            let state = State::parse(item["state"].as_str().ok_or_else(bad)?).ok_or_else(bad)?;
            inbox.add(input)?;
            inbox.entries.last_mut().expect("item added").state = state;
        }
        if inbox
            .entries
            .iter()
            .filter(|e| matches!(e.state, State::Sending | State::Accepted))
            .count()
            > 1
        {
            return Err(bad());
        }
        Ok(inbox)
    }
    fn add(&mut self, input: SteerInput) -> Result<()> {
        if input.id.is_empty()
            || input.id.len() > 128
            || !input
                .id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
            || input.text.trim().is_empty()
            || input.text.len() > MAX_TEXT
            || self.entries.len() >= MAX_MESSAGES
            || self
                .entries
                .iter()
                .map(|e| e.input.text.len())
                .sum::<usize>()
                + input.text.len()
                > MAX_INBOX
            || self.entries.iter().any(|e| e.input.id == input.id)
        {
            return Err(bad());
        }
        self.entries.push(Entry {
            input,
            state: State::Queued,
        });
        Ok(())
    }
    fn commit(&mut self, next: Self, persist: Persist<'_>) -> Result<()> {
        persist(&next.snapshot())?;
        *self = next;
        Ok(())
    }
    pub fn enqueue(&mut self, input: SteerInput, persist: Persist<'_>) -> Result<()> {
        let mut next = self.clone();
        next.add(input)?;
        self.commit(next, persist)
    }
    /// A restored sending/accepted entry is unresolved; do not start a fresh
    /// conversation using an inbox that contains ambiguous previous delivery.
    pub(crate) fn can_start(&self) -> bool {
        !self.entries.iter().any(|e| {
            matches!(
                e.state,
                State::Sending | State::Accepted | State::Incorporated
            )
        })
    }
    pub fn contains_secret(&self, secret: &str) -> bool {
        self.entries
            .iter()
            .any(|e| e.input.id.contains(secret) || e.input.text.contains(secret))
    }
    pub(crate) fn waiting(&self) -> bool {
        self.entries
            .iter()
            .any(|e| matches!(e.state, State::Sending | State::Accepted))
    }
    /// One outstanding steer per response. Extra user messages stay durably
    /// queued until the server starts a continuation or the next normal turn.
    pub(crate) fn next_send(&mut self, persist: Persist<'_>) -> Result<Option<SteerInput>> {
        if self.waiting() {
            return Ok(None);
        }
        let Some(index) = self.entries.iter().position(|e| e.state == State::Queued) else {
            return Ok(None);
        };
        let mut next = self.clone();
        next.entries[index].state = State::Sending;
        let input = next.entries[index].input.clone();
        self.commit(next, persist)?;
        Ok(Some(input))
    }
    pub(crate) fn ack(&mut self, accepted: bool, persist: Persist<'_>) -> Result<()> {
        let mut next = self.clone();
        let item = next
            .entries
            .iter_mut()
            .find(|e| e.state == State::Sending)
            .ok_or_else(bad)?;
        item.state = if accepted {
            State::Accepted
        } else {
            State::Deferred
        };
        self.commit(next, persist)
    }
    pub(crate) fn continuation(&mut self, persist: Persist<'_>) -> Result<SteerInput> {
        let mut next = self.clone();
        let item = next
            .entries
            .iter_mut()
            .find(|e| e.state == State::Accepted)
            .ok_or_else(bad)?;
        item.state = State::Incorporated;
        let input = item.input.clone();
        self.commit(next, persist)?;
        Ok(input)
    }
    /// On a successful terminal response, unknown/unconsumed messages can be
    /// handled by the next caller. In particular a tool-call terminal prevents
    /// a server continuation, even after an accepted steer.
    pub(crate) fn finish(&mut self, tool_terminal: bool, persist: Persist<'_>) -> Result<()> {
        let mut next = self.clone();
        for e in &mut next.entries {
            if e.state == State::Queued
                || (tool_terminal && matches!(e.state, State::Sending | State::Accepted))
            {
                e.state = State::Deferred;
            }
        }
        if next.waiting() {
            return Err(bad());
        }
        self.commit(next, persist)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn input(id: &str) -> SteerInput {
        SteerInput {
            id: id.into(),
            text: format!("msg {id}"),
        }
    }
    #[test]
    fn intent_must_be_persisted_before_send() {
        let mut q = SteeringInbox::default();
        q.enqueue(input("a"), &mut |_| Ok(())).unwrap();
        let before = q.snapshot();
        assert!(
            q.next_send(&mut |_| Err(Failure::new("Storage", "failed")))
                .is_err()
        );
        assert_eq!(q.snapshot(), before);
        assert_eq!(q.next_send(&mut |_| Ok(())).unwrap().unwrap().id, "a");
        let restored = SteeringInbox::restore(&q.snapshot()).unwrap();
        assert!(!restored.can_start());
    }
    #[test]
    fn accepted_then_tool_terminal_defers_without_consuming() {
        let mut q = SteeringInbox::default();
        q.enqueue(input("a"), &mut |_| Ok(())).unwrap();
        q.next_send(&mut |_| Ok(())).unwrap();
        q.ack(true, &mut |_| Ok(())).unwrap();
        q.finish(true, &mut |_| Ok(())).unwrap();
        assert_eq!(q.snapshot()[0]["state"], "deferred");
    }
    #[test]
    fn continuation_consumes_only_confirmed_message() {
        let mut q = SteeringInbox::default();
        for id in ["a", "b"] {
            q.enqueue(input(id), &mut |_| Ok(())).unwrap();
        }
        q.next_send(&mut |_| Ok(())).unwrap();
        assert!(q.next_send(&mut |_| Ok(())).unwrap().is_none());
        q.ack(true, &mut |_| Ok(())).unwrap();
        assert_eq!(q.continuation(&mut |_| Ok(())).unwrap().id, "a");
        assert_eq!(q.next_send(&mut |_| Ok(())).unwrap().unwrap().id, "b");
        q.ack(false, &mut |_| Ok(())).unwrap();
        q.finish(false, &mut |_| Ok(())).unwrap();
        assert_eq!(q.snapshot()[0]["state"], "incorporated");
        assert_eq!(q.snapshot()[1]["state"], "deferred");
        assert!(!q.can_start());
    }
}
