/// The table the `sqlite` and `d1` sinks keep spans in, a row each.
pub const TABLE: &str = "CREATE TABLE IF NOT EXISTS spans (
    span_id TEXT PRIMARY KEY,
    trace_id TEXT NOT NULL,
    parent_id TEXT,
    plugin TEXT NOT NULL,
    kind TEXT NOT NULL,
    name TEXT NOT NULL,
    harness TEXT,
    tool TEXT,
    start_ms INTEGER NOT NULL,
    duration_us INTEGER NOT NULL,
    outcome TEXT NOT NULL,
    failed INTEGER NOT NULL
)";

/// The friction rules those spans matched, a row for each match.
pub const FRICTION: &str = "CREATE TABLE IF NOT EXISTS friction (
    span_id TEXT NOT NULL,
    rule TEXT NOT NULL,
    PRIMARY KEY (span_id, rule)
)";

/// What a plugin said of its steps, a row for each that has content. It is no
/// column of `spans`: a database made before steps would lack it.
pub const CONTENT: &str = "CREATE TABLE IF NOT EXISTS content (
    span_id TEXT PRIMARY KEY,
    text TEXT NOT NULL
)";
