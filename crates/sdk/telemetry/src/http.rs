use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;
use tack_core::SecretName;
use ureq::http::{HeaderValue, Response};
use ureq::tls::{RootCerts, TlsConfig};
use ureq::{Agent, Body};

use crate::{SinkError, keychain};

/// How long one request may take in all.
const LIMIT: Duration = Duration::from_secs(10);

/// Posts `body` to `url` as JSON, with the token from `secret`. No redirect is
/// followed: the user granted this host, not the next.
///
/// # Errors
///
/// Those of `keychain::value`, `secret_invalid` for a token no header can hold,
/// and `sink_unreachable` when no answer came.
pub fn post(
    url: &str,
    secret: Option<&SecretName>,
    body: &Value,
) -> Result<Response<Body>, SinkError> {
    let token = secret.map(authorization).transpose()?;
    let failed = |error: &dyn fmt::Display| SinkError::new("sink_unreachable", error);
    let body = serde_json::to_vec(body).map_err(|error| failed(&error))?;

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
    let mut post = agent.post(url).content_type("application/json");
    if let Some(token) = token {
        post = post.header("authorization", token);
    }
    post.send(&body).map_err(|error| failed(&error))
}

/// The `Authorization` header that carries the secret `name`.
fn authorization(name: &SecretName) -> Result<HeaderValue, SinkError> {
    let value = keychain::value(name)?;
    header(&value).ok_or_else(|| {
        SinkError::new(
            "secret_invalid",
            format!("{}: it holds what no header can", name.as_str()),
        )
    })
}

fn header(value: &str) -> Option<HeaderValue> {
    let scheme = if value.contains(' ') { "" } else { "Bearer " };
    let mut header = HeaderValue::from_str(&format!("{scheme}{value}")).ok()?;
    header.set_sensitive(true);
    Some(header)
}

#[cfg(test)]
mod tests {
    use super::header;

    #[test]
    fn a_secret_is_a_bearer_token_unless_it_names_its_scheme() {
        let sent = |value| header(value).map(|header| header.as_bytes().to_vec());

        assert_eq!(sent("xaat-1"), Some(b"Bearer xaat-1".to_vec()));
        assert_eq!(sent("Basic dTpw"), Some(b"Basic dTpw".to_vec()));
        assert_eq!(sent("a\nb"), None);
        // Debug output is where a header would leak.
        assert!(!format!("{:?}", header("xaat-1")).contains("xaat"));
    }
}
