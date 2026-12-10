//! Adds a PDF's text, read by `indra-ocr`, to what a harness's `read`
//! returns for it. The text is cached by the file's path, size and change
//! time; a failed OCR leaves a note and the original result.
//!
//! The user grants the folders PDFs are read from (`--read`), the cache
//! folder (`--write`) and `indra-ocr` (`--exec`).

use std::path::PathBuf;
use std::time::Instant;

use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use tack::sandbox::sandbox;
use tack::{Cx, Deny, Need, Path, Plugin, Stat, ToolAfter, ToolKind, Verdict, hook, plugin};

/// The OCR program, found on `PATH`.
pub const OCR_COMMAND: &str = "indra-ocr";

/// The pdf-ocr plugin's definition.
#[must_use]
pub fn definition() -> Plugin {
    plugin("pdf-ocr")
        .version(env!("CARGO_PKG_VERSION"))
        .describe("Adds a PDF's OCR text to what read returns")
        .hooks([hook!(ocr_pdf_reads).only([ToolKind::Read]).needs([
            Need::FsRead,
            Need::FsWrite,
            Need::Exec,
        ])])
        .register(sandbox())
}

/// What one OCR came to, kept in the result's metadata.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OcrDetails {
    /// The program that read the text.
    pub engine: &'static str,
    /// Whether the text came from the cache.
    pub cached: bool,
    /// How long it took, in milliseconds.
    pub ms: u128,
    /// Why the OCR failed, when it did.
    pub error: Option<String>,
}

impl OcrDetails {
    fn json(&self) -> Value {
        let mut details = Map::new();
        details.insert("engine".to_owned(), json!(self.engine));
        details.insert("cached".to_owned(), json!(self.cached));
        details.insert("ms".to_owned(), json!(self.ms));
        if let Some(error) = &self.error {
            details.insert("error".to_owned(), json!(error));
        }
        Value::Object(details)
    }
}

/// Whether `raw` names a `.pdf` file on disk, not a URL.
#[must_use]
pub fn is_pdf_path(raw: Option<&str>) -> bool {
    raw.is_some_and(|raw| {
        !raw.contains("://")
            && std::path::Path::new(raw)
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("pdf"))
    })
}

/// `raw` against `cwd` when relative.
#[must_use]
pub fn resolve_pdf_path(raw: &str, cwd: &std::path::Path) -> PathBuf {
    cwd.join(raw)
}

/// The cache key of the file at `path` with `stat`.
#[must_use]
pub fn cache_key(path: &str, stat: &Stat) -> String {
    let digest = Sha256::digest(format!("{path}\0{}\0{}", stat.size, stat.modified_ms));
    digest.iter().fold(String::new(), |mut hex, byte| {
        use std::fmt::Write as _;
        let _ = write!(hex, "{byte:02x}");
        hex
    })
}

/// `result` with `markdown` before its content and `details` in its
/// metadata; the rest stays.
#[must_use]
pub fn merge_ocr_result(result: &Value, markdown: &str, details: &OcrDetails) -> Value {
    let part = json!({ "type": "text", "text": markdown });
    let content = match result.get("content") {
        None | Some(Value::Null) => vec![part],
        Some(Value::Array(parts)) => std::iter::once(part).chain(parts.iter().cloned()).collect(),
        Some(other) => vec![
            part,
            json!({ "type": "text", "text": other.as_str().map_or_else(|| other.to_string(), str::to_owned) }),
        ],
    };
    let mut merged = object(result);
    let mut metadata = result.get("metadata").map_or_else(Map::new, object);
    metadata.insert("ocr".to_owned(), details.json());
    merged.insert("content".to_owned(), Value::Array(content));
    merged.insert("metadata".to_owned(), Value::Object(metadata));
    Value::Object(merged)
}

/// `result` with a note that OCR was skipped for `reason`.
#[must_use]
pub fn with_ocr_failure(result: &Value, reason: &str, details: &OcrDetails) -> Value {
    let details = OcrDetails {
        error: Some(reason.to_owned()),
        ..details.clone()
    };
    merge_ocr_result(result, &format!("[OCR skipped: {reason}]"), &details)
}

/// `result` with `ocr` in its output: an object output keeps its fields,
/// any other is kept as `value`.
#[must_use]
pub fn with_ocr_output(result: &Value, ocr: &str) -> Value {
    let mut output = match result.get("output") {
        Some(Value::Object(fields)) => fields.clone(),
        other => Map::from_iter([("value".to_owned(), other.cloned().unwrap_or(Value::Null))]),
    };
    output.insert("ocr".to_owned(), json!(ocr));
    let mut merged = object(result);
    merged.insert("output".to_owned(), Value::Object(output));
    Value::Object(merged)
}

fn object(value: &Value) -> Map<String, Value> {
    value.as_object().cloned().unwrap_or_default()
}

/// The cache folder: `$XDG_CACHE_HOME/pdf-ocr`, or `~/.cache/pdf-ocr`.
fn cache_dir() -> Option<PathBuf> {
    let absolute = |key| {
        std::env::var_os(key)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    absolute("XDG_CACHE_HOME")
        .or_else(|| absolute("HOME").map(|home| home.join(".cache")))
        .map(|cache| cache.join("pdf-ocr"))
}

/// After a successful `read` of a PDF, adds its OCR text, from the cache
/// when it is there.
///
/// # Errors
///
/// Never: a failed OCR is a note in the result.
pub async fn ocr_pdf_reads(call: ToolAfter, cx: Cx) -> Result<Verdict, Deny> {
    let raw = ["filePath", "path"]
        .iter()
        .find_map(|key| call.input.get(*key).and_then(Value::as_str));
    if !is_pdf_path(raw) || call.result.get("error").is_some() {
        return Ok(Verdict::allow());
    }
    let (Some(raw), Ok(cwd), Some(cache)) = (raw, std::env::current_dir(), cache_dir()) else {
        return Ok(Verdict::allow());
    };
    let full = resolve_pdf_path(raw, &cwd);
    let file = Path::from(full.clone());
    let Ok(stat) = cx.fs().stat(&file).await else {
        return Ok(Verdict::allow());
    };
    if !stat.is_file {
        return Ok(Verdict::allow());
    }
    let full = full.display().to_string();
    let cached_at = Path::from(cache.join(format!("{}.md", cache_key(&full, &stat))));
    let started = Instant::now();
    let details = |cached| OcrDetails {
        engine: OCR_COMMAND,
        cached,
        ms: started.elapsed().as_millis(),
        error: None,
    };

    let result = if let Ok(cached) = cx.fs().read_to_string(&cached_at).await {
        with_ocr_output(
            &merge_ocr_result(&call.result, &cached, &details(true)),
            &cached,
        )
    } else {
        match cx
            .exec()
            .run(OCR_COMMAND, &[&full, "--format", "md", "--cores", "4"])
            .await
        {
            Ok(markdown) => {
                // Best effort: caching never breaks a read.
                let _ = cx.fs().create_dir(&Path::from(cache.clone())).await;
                let _ = cx.fs().write(&cached_at, &markdown).await;
                with_ocr_output(
                    &merge_ocr_result(&call.result, &markdown, &details(false)),
                    &markdown,
                )
            }
            Err(deny) => {
                let reason = deny.to_string();
                let note = format!("[OCR skipped: {reason}]");
                with_ocr_output(
                    &with_ocr_failure(&call.result, &reason, &details(false)),
                    &note,
                )
            }
        }
    };

    Ok(Verdict::rewrite(ToolAfter { result, ..call }))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DETAILS: OcrDetails = OcrDetails {
        engine: "indra-ocr",
        cached: false,
        ms: 5,
        error: None,
    };

    #[test]
    fn detects_only_real_filesystem_pdf_paths() {
        assert!(is_pdf_path(Some("paper.pdf")));
        assert!(is_pdf_path(Some("/tmp/A.PDF")));
        assert!(!is_pdf_path(Some("notes.txt")));
        assert!(!is_pdf_path(Some("skill://host/paper.pdf")));
        assert!(!is_pdf_path(Some("https://x/paper.pdf")));
        assert!(!is_pdf_path(None));
    }

    #[test]
    fn resolves_relative_paths_against_cwd_and_leaves_absolute_paths_alone() {
        let cwd = std::path::Path::new("/workspace");

        assert_eq!(
            resolve_pdf_path("doc.pdf", cwd),
            PathBuf::from("/workspace/doc.pdf")
        );
        assert_eq!(
            resolve_pdf_path("/abs/doc.pdf", cwd),
            PathBuf::from("/abs/doc.pdf")
        );
    }

    #[test]
    fn cache_key_changes_with_path_size_and_mtime() {
        let stat = |size, modified_ms| Stat {
            size,
            modified_ms,
            is_file: true,
        };
        let key = cache_key("/tmp/doc.pdf", &stat(10, 1000));

        assert_eq!(cache_key("/tmp/doc.pdf", &stat(10, 1000)), key);
        assert_ne!(cache_key("/tmp/other.pdf", &stat(10, 1000)), key);
        assert_ne!(cache_key("/tmp/doc.pdf", &stat(11, 1000)), key);
        assert_ne!(cache_key("/tmp/doc.pdf", &stat(10, 1001)), key);
    }

    #[test]
    fn prepends_ocr_text_and_preserves_original_content_output_and_metadata() {
        let original = json!({
            "output": "OUT",
            "content": [
                { "type": "text", "text": "orig" },
                { "type": "file", "uri": "file://x", "mime": "application/pdf", "name": "doc.pdf" },
            ],
            "metadata": { "pageCount": 1 },
        });

        let merged = merge_ocr_result(&original, "# OCR", &DETAILS);

        assert_eq!(
            merged["content"][0],
            json!({ "type": "text", "text": "# OCR" })
        );
        assert_eq!(merged["content"][1], original["content"][0]);
        assert_eq!(merged["content"][2], original["content"][1]);
        assert_eq!(merged["output"], "OUT");
        assert_eq!(merged["metadata"]["pageCount"], 1);
        assert_eq!(
            merged["metadata"]["ocr"],
            json!({ "engine": "indra-ocr", "cached": false, "ms": 5 })
        );
        assert_eq!(
            merge_ocr_result(&json!({ "content": "hello" }), "# OCR", &DETAILS)["content"],
            json!([{ "type": "text", "text": "# OCR" }, { "type": "text", "text": "hello" }])
        );
        assert_eq!(
            merge_ocr_result(&json!({}), "# OCR", &DETAILS)["content"],
            json!([{ "type": "text", "text": "# OCR" }])
        );
    }

    #[test]
    fn a_failed_ocr_is_a_note_before_the_original_content() {
        let result = with_ocr_failure(
            &json!({ "content": [{ "type": "text", "text": "orig" }] }),
            "boom",
            &DETAILS,
        );

        assert_eq!(
            result["content"][0],
            json!({ "type": "text", "text": "[OCR skipped: boom]" })
        );
        assert_eq!(
            result["content"][1],
            json!({ "type": "text", "text": "orig" })
        );
        assert_eq!(result["metadata"]["ocr"]["error"], "boom");
    }

    #[test]
    fn with_ocr_output_keeps_media_fields_and_wraps_any_other_output() {
        let media = json!({ "output": { "type": "media", "uri": "file://x" } });

        assert_eq!(
            with_ocr_output(&media, "T")["output"],
            json!({ "type": "media", "uri": "file://x", "ocr": "T" })
        );
        assert_eq!(
            media["output"],
            json!({ "type": "media", "uri": "file://x" })
        );
        assert_eq!(
            with_ocr_output(&json!({ "output": "OUT" }), "T")["output"],
            json!({ "value": "OUT", "ocr": "T" })
        );
    }

    #[tokio::test]
    async fn leaves_non_pdf_and_failed_reads_unchanged() {
        let call = |file: &str, result: Value| ToolAfter {
            tool: "read".to_owned(),
            kinds: vec![ToolKind::Read],
            input: json!({ "filePath": file }),
            result,
        };

        assert_eq!(
            ocr_pdf_reads(call("notes.txt", json!({ "output": "x" })), Cx::new()).await,
            Ok(Verdict::allow())
        );
        assert_eq!(
            ocr_pdf_reads(call("doc.pdf", json!({ "error": "denied" })), Cx::new()).await,
            Ok(Verdict::allow())
        );
    }
}
