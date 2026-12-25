//! Adds a PDF's text, read by `indra-ocr`, to what a harness's `read`
//! returns for it. The text is cached by the file's path, size and change
//! time; a failed OCR leaves a note and the original result.
//!
//! The user grants the folders PDFs are read from (`--read`), the cache
//! folder (`--write`) and `indra-ocr` (`--exec`).

use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use tack::sandbox::sandbox;
use tack::{
    Cx, Deny, Exec, Path, Plugin, ReadFiles, Stat, ToolAfter, ToolKind, Verdict, WriteFiles, hook,
    plugin,
};

/// The OCR program, found on `PATH`.
pub const OCR_COMMAND: &str = "indra-ocr";

/// The pdf-ocr plugin's definition.
#[must_use]
pub fn definition() -> Plugin {
    plugin("pdf-ocr")
        .version(env!("CARGO_PKG_VERSION"))
        .describe("Adds a PDF's OCR text to what read returns")
        .hooks([hook!(ocr_pdf_reads)
            .only([ToolKind::Read])
            .limit_secs::<300>()])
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

/// How long one OCR may take: its hook's declared limit, past the worker's
/// default 60 s, as the original's five minutes.
pub const OCR_LIMIT: Duration = Duration::from_secs(300);

/// One OCR to run: the PDF, and how long its hook may take, which bounds
/// the run as the original's abort signal did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OcrArgs {
    /// The PDF's absolute path.
    pub file: String,
    /// The hook's limit.
    pub limit: Duration,
}

/// Where a wrapped read keeps its cache and resolves relative paths.
#[derive(Clone, Debug)]
pub struct Options {
    /// The cache folder.
    pub cache_dir: PathBuf,
    /// The folder a relative path is read against.
    pub cwd: PathBuf,
}

/// After a successful `read` of a PDF, adds its OCR text, from the cache
/// when it is there.
///
/// # Errors
///
/// Never: a failed OCR is a note in the result.
pub async fn ocr_pdf_reads(
    call: ToolAfter,
    cx: Cx,
    pdfs: ReadFiles,
    cache: WriteFiles,
    exec: Exec,
) -> Result<Verdict, Deny> {
    let (Some(cwd), Some(cache_dir)) = (cx.call().project.clone(), cache_dir()) else {
        return Ok(Verdict::allow());
    };
    let run_ocr = move |args: OcrArgs| {
        let cx = cx.clone();
        async move {
            let ocr = cx.span("ocr");
            let text = exec
                .run(OCR_COMMAND, &[&args.file, "--format", "md", "--cores", "4"])
                .await;
            ocr.end(text).map_err(|deny| deny.to_string())
        }
    };
    Ok(wrap_read(call, pdfs, cache, &Options { cache_dir, cwd }, run_ocr).await)
}

/// The verdict for one `read`: a PDF's result with its OCR text from the
/// cache or from `run_ocr`, or a note when the OCR fails; any other read,
/// and a failed one, is left alone and `run_ocr` never runs.
pub async fn wrap_read<F, Fut>(
    call: ToolAfter,
    pdfs: ReadFiles,
    cache: WriteFiles,
    options: &Options,
    run_ocr: F,
) -> Verdict
where
    F: Fn(OcrArgs) -> Fut,
    Fut: Future<Output = Result<String, String>>,
{
    let raw = ["filePath", "path"]
        .iter()
        .find_map(|key| call.input.get(*key).and_then(Value::as_str));
    let Some(raw) = raw.filter(|raw| is_pdf_path(Some(raw)) && call.result.get("error").is_none())
    else {
        return Verdict::allow();
    };
    let full = resolve_pdf_path(raw, &options.cwd);
    let stat = pdfs.stat(&Path::from(full.clone())).await;
    let Some(stat) = stat.ok().filter(|stat| stat.is_file) else {
        return Verdict::allow();
    };
    let file = full.display().to_string();
    let cached_at = Path::from(
        options
            .cache_dir
            .join(format!("{}.md", cache_key(&file, &stat))),
    );
    let started = Instant::now();
    let details = |cached| OcrDetails {
        engine: OCR_COMMAND,
        cached,
        ms: started.elapsed().as_millis(),
        error: None,
    };

    let result = if let Ok(cached) = cache.read_to_string(&cached_at).await {
        with_ocr_output(
            &merge_ocr_result(&call.result, &cached, &details(true)),
            &cached,
        )
    } else {
        match run_ocr(OcrArgs {
            file,
            limit: OCR_LIMIT,
        })
        .await
        {
            Ok(markdown) => {
                // Best effort: caching never breaks a read.
                let _ = cache
                    .create_dir(&Path::from(options.cache_dir.clone()))
                    .await;
                let _ = cache.write(&cached_at, &markdown).await;
                with_ocr_output(
                    &merge_ocr_result(&call.result, &markdown, &details(false)),
                    &markdown,
                )
            }
            Err(reason) => with_ocr_output(
                &with_ocr_failure(&call.result, &reason, &details(false)),
                &format!("[OCR skipped: {reason}]"),
            ),
        }
    };

    Verdict::rewrite(ToolAfter { result, ..call })
}

#[cfg(test)]
mod tests {
    use tack::Capability;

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

    /// A scratch folder holding `doc.pdf` and a `cache` folder, as the
    /// original's `beforeEach`.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("pdf-ocr-test-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).expect("scratch");
            std::fs::write(dir.join("doc.pdf"), "%PDF-1.4\nfake").expect("pdf");
            Self(dir.canonicalize().expect("canonical"))
        }

        fn pdf(&self) -> String {
            self.0.join("doc.pdf").display().to_string()
        }

        fn options(&self) -> Options {
            Options {
                cache_dir: self.0.join("cache"),
                cwd: self.0.clone(),
            }
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn read(file: &str, result: Value) -> ToolAfter {
        ToolAfter {
            tool: "read".to_owned(),
            kinds: vec![ToolKind::Read],
            input: json!({ "filePath": file }),
            result,
        }
    }

    /// The result a rewrite carries.
    fn result(verdict: Verdict) -> Value {
        match verdict {
            Verdict::Rewrite { payload, .. } => payload["result"].clone(),
            other => panic!("a rewrite: {other:?}"),
        }
    }

    #[tokio::test]
    async fn leaves_non_pdf_reads_completely_unchanged() {
        let scratch = Scratch::new("non-pdf");
        let calls = std::cell::Cell::new(0);
        let run_ocr = |_| {
            calls.set(calls.get() + 1);
            async { Err("should not be called".to_owned()) }
        };
        let original = json!({ "content": [{ "type": "text", "text": "file text" }] });

        let verdict = wrap_read(
            read("notes.txt", original),
            ReadFiles::given(),
            WriteFiles::given(),
            &scratch.options(),
            run_ocr,
        )
        .await;

        assert_eq!(verdict, Verdict::allow());
        assert_eq!(calls.get(), 0);
    }

    #[tokio::test]
    async fn ocrs_a_pdf_prepends_text_then_serves_the_cache() {
        let scratch = Scratch::new("ocr");
        let original = json!({
            "output": { "type": "media", "uri": "file://x", "mime": "application/pdf", "name": "doc.pdf" },
            "content": [{ "type": "file", "uri": "file://x", "mime": "application/pdf" }],
            "metadata": { "pageCount": 2 },
        });
        let calls = std::cell::RefCell::new(Vec::new());
        let run_ocr = |args| {
            calls.borrow_mut().push(args);
            async { Ok("# OCR text".to_owned()) }
        };

        let first = result(
            wrap_read(
                read(&scratch.pdf(), original.clone()),
                ReadFiles::given(),
                WriteFiles::given(),
                &scratch.options(),
                &run_ocr,
            )
            .await,
        );
        assert_eq!(
            *calls.borrow(),
            [OcrArgs {
                file: scratch.pdf(),
                limit: OCR_LIMIT
            }]
        );
        assert_eq!(
            first["content"][0],
            json!({ "type": "text", "text": "# OCR text" })
        );
        assert_eq!(first["content"][1], original["content"][0]);
        assert_eq!(first["metadata"]["ocr"]["cached"], false);
        assert_eq!(first["metadata"]["pageCount"], 2);
        assert_eq!(first["output"]["ocr"], "# OCR text");
        assert_eq!(first["output"]["type"], "media");
        assert_eq!(first["output"]["uri"], "file://x");
        assert_eq!(first["output"]["mime"], "application/pdf");
        assert_eq!(first["output"]["name"], "doc.pdf");

        let second = result(
            wrap_read(
                read(&scratch.pdf(), original),
                ReadFiles::given(),
                WriteFiles::given(),
                &scratch.options(),
                &run_ocr,
            )
            .await,
        );
        assert_eq!(calls.borrow().len(), 1);
        assert_eq!(second["metadata"]["ocr"]["cached"], true);
        assert_eq!(
            second["content"][0],
            json!({ "type": "text", "text": "# OCR text" })
        );
        assert_eq!(second["output"]["ocr"], "# OCR text");
    }

    #[tokio::test]
    async fn falls_back_to_original_result_plus_a_note_when_ocr_fails() {
        let scratch = Scratch::new("fails");
        let original = json!({ "content": [{ "type": "text", "text": "orig" }] });
        let run_ocr = |_| async { Err("CLI missing".to_owned()) };

        let result = result(
            wrap_read(
                read(&scratch.pdf(), original.clone()),
                ReadFiles::given(),
                WriteFiles::given(),
                &scratch.options(),
                run_ocr,
            )
            .await,
        );

        let note = result["content"][0]["text"].as_str().unwrap_or_default();
        assert!(note.contains("OCR skipped"), "{note}");
        assert!(note.contains("CLI missing"), "{note}");
        assert_eq!(result["content"][1], original["content"][0]);
        assert_eq!(result["metadata"]["ocr"]["error"], "CLI missing");
        assert_eq!(result["output"]["ocr"], "[OCR skipped: CLI missing]");

        let direct = with_ocr_failure(&original, "boom", &OcrDetails { ms: 1, ..DETAILS });
        assert_eq!(
            direct["content"][0],
            json!({ "type": "text", "text": "[OCR skipped: boom]" })
        );
    }

    /// Rust has no abort signal to pass on: the hook's declared limit
    /// bounds the OCR, and the runner is given it.
    #[tokio::test]
    async fn abort_handling_forwards_the_signal_and_stays_non_fatal() {
        let scratch = Scratch::new("abort");
        let original = json!({ "content": [{ "type": "text", "text": "orig" }] });
        let captured = std::cell::Cell::new(None);
        let run_ocr = |args: OcrArgs| {
            captured.set(Some(args.limit));
            async { Err("aborted".to_owned()) }
        };

        let result = result(
            wrap_read(
                read(&scratch.pdf(), original.clone()),
                ReadFiles::given(),
                WriteFiles::given(),
                &scratch.options(),
                run_ocr,
            )
            .await,
        );

        assert_eq!(captured.get(), Some(OCR_LIMIT));
        let note = result["content"][0]["text"].as_str().unwrap_or_default();
        assert!(note.contains("aborted"), "{note}");
        assert_eq!(result["content"][1], original["content"][0]);
    }

    /// A read that failed reaches `ToolAfter` with its error; the harness
    /// keeps that error, as the original's rethrow did.
    #[tokio::test]
    async fn propagates_errors_from_the_original_read_and_never_runs_ocr() {
        let scratch = Scratch::new("denied");
        let calls = std::cell::Cell::new(0);
        let run_ocr = |_| {
            calls.set(calls.get() + 1);
            async { Ok(String::new()) }
        };

        let verdict = wrap_read(
            read(&scratch.pdf(), json!({ "error": "denied" })),
            ReadFiles::given(),
            WriteFiles::given(),
            &scratch.options(),
            run_ocr,
        )
        .await;

        assert_eq!(verdict, Verdict::allow());
        assert_eq!(calls.get(), 0);
    }

    #[tokio::test]
    async fn keeps_non_pdf_output_untouched() {
        let scratch = Scratch::new("untouched");
        let original = json!({
            "output": { "type": "media", "uri": "file://x", "mime": "application/pdf", "name": "doc.pdf" },
            "content": [{ "type": "text", "text": "file text" }],
        });
        let run_ocr = |_| async { Err("should not be called".to_owned()) };

        let verdict = wrap_read(
            read("notes.txt", original),
            ReadFiles::given(),
            WriteFiles::given(),
            &scratch.options(),
            run_ocr,
        )
        .await;

        assert_eq!(verdict, Verdict::allow());
    }
}
