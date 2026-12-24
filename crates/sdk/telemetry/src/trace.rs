use std::fmt;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// A trace's or a span's id, as lowercase hex: 16 bytes for a trace and 8
/// for a span, the sizes W3C trace context and OpenTelemetry use.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Id(String);

impl Id {
    pub(crate) fn of(bytes: &[u8]) -> Self {
        let digit = |nibble: u8| char::from_digit(u32::from(nibble), 16);
        Self(
            bytes
                .iter()
                .flat_map(|byte| [digit(byte >> 4), digit(byte & 0xf)])
                .flatten()
                .collect(),
        )
    }

    /// A random id of `N` bytes, or `None` when the system gives no
    /// randomness.
    pub(crate) fn random<const N: usize>() -> Option<Self> {
        let mut bytes = [0; N];
        getrandom::fill(&mut bytes).ok()?;
        Some(Self::of(&bytes))
    }

    /// The id as hex.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Id {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The trace a span belongs to, and the span above it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trace {
    pub(crate) id: Id,
    pub(crate) parent: Option<Id>,
}

impl Trace {
    /// The trace of one tool call in a harness. Every plugin that sees the
    /// call gets the same trace and the same parent, with no word between
    /// them: both come from the ids the harness gave the call.
    #[must_use]
    pub fn of_call(harness: &str, session: &str, call: &str) -> Self {
        let mut hash = Sha256::new();
        for part in [harness, session, call] {
            // The length first, so no two calls join to the same bytes.
            hash.update(part.len().to_le_bytes());
            hash.update(part);
        }
        let digest: [u8; 32] = hash.finalize().into();
        let (trace, rest) = digest.split_at(16);
        let (parent, _) = rest.split_at(8);

        Self {
            id: Id::of(trace),
            parent: Some(Id::of(parent)),
        }
    }

    /// A new trace, for a run no harness call began. `None` when the system
    /// gives no randomness.
    #[must_use]
    pub fn new_root() -> Option<Self> {
        Some(Self {
            id: Id::random::<16>()?,
            parent: None,
        })
    }

    /// The trace's id.
    #[must_use]
    pub const fn id(&self) -> &Id {
        &self.id
    }
}

#[cfg(test)]
mod tests {
    use super::Trace;

    #[test]
    fn one_call_has_one_trace_and_any_other_call_another() {
        let call = Trace::of_call("claude", "s1", "toolu_1");

        assert_eq!(call, Trace::of_call("claude", "s1", "toolu_1"));
        for other in [
            Trace::of_call("codex", "s1", "toolu_1"),
            Trace::of_call("claude", "s2", "toolu_1"),
            Trace::of_call("claude", "s1", "toolu_2"),
            Trace::of_call("claude", "s1t", "oolu_1"),
        ] {
            assert_ne!(call.id(), other.id());
        }
    }

    #[test]
    fn ids_are_the_sizes_trace_context_uses() {
        let call = Trace::of_call("pi", "", "1");
        let root = Trace::new_root().expect("randomness");

        assert_eq!(call.id().as_str().len(), 32);
        assert_eq!(call.parent.map(|id| id.as_str().len()), Some(16));
        assert_eq!(root.id().as_str().len(), 32);
        assert_eq!(root.parent, None);
        assert_ne!(Trace::new_root().map(|t| t.id), Some(root.id));
    }
}
