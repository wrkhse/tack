use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use ureq::Agent;
use ureq::http::Uri;
use ureq::tls::{RootCerts, TlsConfig};

use crate::{Id, Outcome, Sink, SinkError, Span};

/// How long one request may take in all.
const LIMIT: Duration = Duration::from_secs(10);

/// Where a collector takes traces, below its base URL.
const TRACES: &str = "/v1/traces";

/// Sends spans to the OpenTelemetry collector at `url`, as OTLP JSON. The URL
/// is a collector's base, or already ends in `/v1/traces`. The user must grant
/// its host.
#[must_use]
pub fn otlp(url: impl Into<String>) -> Box<dyn Sink> {
    Box::new(Otlp { url: url.into() })
}

struct Otlp {
    url: String,
}

impl Sink for Otlp {
    fn name(&self) -> String {
        format!("otlp {}", self.url)
    }

    fn host(&self) -> Option<String> {
        self.url
            .parse::<Uri>()
            .ok()?
            .host()
            .map(str::to_ascii_lowercase)
    }

    fn send(&self, spans: &[Span]) -> Result<(), SinkError> {
        let url = endpoint(&self.url)?;
        let failed = |error: &dyn std::fmt::Display| SinkError::new("sink_unreachable", error);
        let body = serde_json::to_vec(&request(spans)).map_err(|error| failed(&error))?;

        // No redirect is followed: the user granted this host, not the next.
        let agent: Agent = Agent::config_builder()
            .timeout_global(Some(LIMIT))
            .max_redirects(0)
            .http_status_as_error(false)
            .tls_config(
                TlsConfig::builder()
                    .root_certs(RootCerts::PlatformVerifier)
                    .unversioned_rustls_crypto_provider(Arc::new(
                        rustls::crypto::aws_lc_rs::default_provider(),
                    ))
                    .build(),
            )
            .build()
            .into();
        let response = agent
            .post(&url)
            .content_type("application/json")
            .send(&body)
            .map_err(|error| failed(&error))?;

        // A collector can take a batch and drop some of its spans. OTLP
        // forbids sending those again, so that counts as taken.
        if response.status().is_success() {
            Ok(())
        } else {
            Err(SinkError::new("sink_refused", response.status()))
        }
    }
}

/// The URL a collector at `url` takes traces at.
///
/// # Errors
///
/// `sink_url` when it is not a plain http or https URL. The error does not
/// quote it: it may hold a password.
pub fn endpoint(url: &str) -> Result<String, SinkError> {
    let plain = url.parse::<Uri>().is_ok_and(|uri| {
        matches!(uri.scheme_str(), Some("http" | "https"))
            && uri.host().is_some_and(|host| !host.is_empty())
            && uri
                .authority()
                .is_some_and(|authority| !authority.as_str().contains('@'))
            && uri.query().is_none()
    });
    if !plain {
        return Err(SinkError::new(
            "sink_url",
            "not an http or https URL without a user, password or query",
        ));
    }
    let base = url.trim_end_matches('/');
    let base = base.strip_suffix(TRACES).unwrap_or(base);
    Ok(format!("{base}{TRACES}"))
}

/// `spans` as an OTLP trace request, one resource for each run of spans by
/// the same plugin.
fn request(spans: &[Span]) -> Value {
    let resources: Vec<Value> = spans
        .chunk_by(|a, b| a.plugin == b.plugin)
        .map(|spans| {
            let plugin = spans.first().map(|span| span.plugin.as_str());
            json!({
                "resource": {"attributes": attributes([("service.name", plugin)])},
                "scopeSpans": [{
                    "scope": {"name": "tack", "version": env!("CARGO_PKG_VERSION")},
                    "spans": spans.iter().map(encoded).collect::<Vec<_>>(),
                }],
            })
        })
        .collect();
    json!({"resourceSpans": resources})
}

fn encoded(span: &Span) -> Value {
    let start = u128::from(span.start_ms) * 1_000_000;
    let end = start.saturating_add(u128::from(span.duration_us) * 1_000);
    let outcome = span.outcome.as_str();
    let failed = matches!(span.outcome, Outcome::Failed(_)).then_some(outcome);
    // STATUS_CODE_ERROR. Any other outcome leaves the status unset.
    let status = failed.map_or_else(|| json!({}), |code| json!({"code": 2, "message": code}));
    json!({
        "traceId": span.trace_id,
        "spanId": span.span_id,
        // Empty for a root span.
        "parentSpanId": span.parent_id.as_ref().map_or("", Id::as_str),
        "name": span.name,
        // SPAN_KIND_INTERNAL.
        "kind": 1,
        "startTimeUnixNano": start.to_string(),
        "endTimeUnixNano": end.to_string(),
        "attributes": attributes([
            ("tack.kind", Some(span.kind.as_str())),
            ("tack.outcome", Some(outcome)),
            ("tack.harness", span.harness.as_deref()),
            ("tack.tool", span.tool.as_deref()),
            ("error.type", failed),
        ]),
        "status": status,
    })
}

fn attributes<const N: usize>(pairs: [(&str, Option<&str>); N]) -> Vec<Value> {
    pairs
        .into_iter()
        .filter_map(|(key, value)| {
            value.map(|value| json!({"key": key, "value": {"stringValue": value}}))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    use serde_json::json;

    use super::{endpoint, otlp, request};
    use crate::testing::span;
    use crate::{Kind, Outcome, SinkError, Trace};

    /// Sends one span to a server that answers `status`.
    fn answered(status: &'static str) -> (Vec<u8>, Result<(), SinkError>) {
        let server = TcpListener::bind("127.0.0.1:0").expect("bind");
        let url = format!("http://{}", server.local_addr().expect("address"));
        let serving = thread::spawn(move || {
            let (mut stream, _) = server.accept().expect("a request");
            let mut seen = Vec::new();
            let mut part = [0; 4096];
            while !seen.ends_with(b"]}]}]}") {
                let read = stream.read(&mut part).expect("read");
                if read == 0 {
                    break;
                }
                seen.extend(part.iter().take(read));
            }
            write!(stream, "HTTP/1.1 {status}\r\ncontent-length: 0\r\n\r\n").expect("answer");
            seen
        });

        let sent = otlp(url).send(&[span("a")]);
        (serving.join().expect("served"), sent)
    }

    #[test]
    fn only_a_success_counts_as_sent_and_no_redirect_is_followed() {
        let refused = |status| {
            let (seen, sent) = answered(status);
            assert!(seen.starts_with(b"POST /v1/traces HTTP/1.1\r\n"));
            sent.map_err(|error| error.to_string())
        };

        assert_eq!(refused("200 OK"), Ok(()));
        assert_eq!(
            refused("503 Service Unavailable"),
            Err("sink_refused 503 Service Unavailable".to_owned())
        );
        assert_eq!(
            refused("307 Temporary Redirect\r\nlocation: http://127.0.0.1:1/"),
            Err("sink_refused 307 Temporary Redirect".to_owned())
        );
    }

    #[test]
    fn a_url_is_a_collector_s_base_or_its_traces() {
        for (url, at) in [
            ("https://a.b", "https://a.b/v1/traces"),
            ("https://a.b/otlp/", "https://a.b/otlp/v1/traces"),
            ("http://a.b:4318/v1/traces", "http://a.b:4318/v1/traces"),
        ] {
            assert_eq!(endpoint(url).as_deref(), Ok(at));
        }
        for url in [
            "a.b",
            "/v1/traces",
            "ftp://a.b",
            "https://u:hunter2@a.b",
            "https://a.b?key=hunter2",
        ] {
            let refused = endpoint(url).expect_err(url);
            assert_eq!(refused.code(), "sink_url");
            assert!(!refused.to_string().contains("hunter2"));
        }
        assert_eq!(
            otlp("https://API.a.b:1/x").host().as_deref(),
            Some("api.a.b")
        );
    }

    #[test]
    fn a_span_is_encoded_as_otlp_json() {
        let trace = Trace::of_call("pi", "s", "1");
        let mut failed = span("write_file");
        failed.trace_id = trace.id.clone();
        failed.parent_id.clone_from(&trace.parent);
        failed.kind = Kind::Hook;
        failed.harness = Some("pi".to_owned());
        failed.start_ms = 1_700_000_000_000;
        failed.duration_us = 1_500;
        failed.outcome = Outcome::Failed("fs_denied".to_owned());
        let mut other = span("b");
        other.plugin = "q".to_owned();
        let text = |key: &str, value: &str| json!({"key": key, "value": {"stringValue": value}});

        let sent = request(&[failed.clone(), other]);

        let resource = |at: usize| sent["resourceSpans"][at]["resource"]["attributes"][0].clone();
        assert_eq!(resource(0), text("service.name", "p"));
        assert_eq!(resource(1), text("service.name", "q"));
        assert_eq!(
            sent["resourceSpans"][0]["scopeSpans"][0]["spans"],
            json!([{
                "traceId": trace.id,
                "spanId": failed.span_id,
                "parentSpanId": trace.parent,
                "name": "write_file",
                "kind": 1,
                "startTimeUnixNano": "1700000000000000000",
                "endTimeUnixNano": "1700000000001500000",
                "attributes": [
                    text("tack.kind", "hook"),
                    text("tack.outcome", "fs_denied"),
                    text("tack.harness", "pi"),
                    text("error.type", "fs_denied"),
                ],
                "status": {"code": 2, "message": "fs_denied"},
            }])
        );
        let passed = &sent["resourceSpans"][1]["scopeSpans"][0]["spans"][0];
        assert_eq!(passed["status"], json!({}));
        assert_eq!(passed["parentSpanId"], "");
    }
}
