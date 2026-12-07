//! Applies a worker's sandbox, then replaces itself with the worker.
//!
//! `tack-exec <policy-json> <program> [args...]`: the policy is a
//! [`tack_sandbox::Policy`] as JSON, and `program` must be its executable.

use std::convert::Infallible;
use std::ffi::OsString;
use std::fmt::{Display, Formatter};
use std::io;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, ExitCode};

use nono::{NonoError, Sandbox};
use tack_sandbox::{Policy, PolicyError};

#[derive(Debug, PartialEq, Eq)]
struct Invocation {
    policy: OsString,
    program: PathBuf,
    args: Vec<OsString>,
}

#[derive(Debug)]
enum ExecError {
    MissingPolicy,
    MissingProgram,
    PolicyNotUtf8,
    Decode(serde_json::Error),
    ProgramNotGranted,
    Policy(PolicyError),
    Apply(NonoError),
    #[cfg(target_os = "linux")]
    ProxyNeedsLandlockNetwork,
    Exec(io::Error),
}

impl Display for ExecError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingPolicy => f.write_str("missing sandbox policy"),
            Self::MissingProgram => f.write_str("missing target program"),
            Self::PolicyNotUtf8 => f.write_str("sandbox policy is not UTF-8"),
            Self::Decode(error) => write!(f, "decoding sandbox policy: {error}"),
            Self::ProgramNotGranted => f.write_str("target program is not the policy's executable"),
            Self::Policy(error) => write!(f, "building sandbox policy: {error}"),
            Self::Apply(error) => write!(f, "applying worker sandbox: {error}"),
            #[cfg(target_os = "linux")]
            Self::ProxyNeedsLandlockNetwork => f.write_str(
                "a proxy-only network needs Landlock network rules (ABI v4) on this kernel",
            ),
            Self::Exec(error) => write!(f, "executing worker: {error}"),
        }
    }
}

type ExecResult<T> = Result<T, ExecError>;

fn parse_args(mut args: impl Iterator<Item = OsString>) -> ExecResult<Invocation> {
    let policy = args.next().ok_or(ExecError::MissingPolicy)?;
    let program = args.next().ok_or(ExecError::MissingProgram)?;

    Ok(Invocation {
        policy,
        program: program.into(),
        args: args.collect(),
    })
}

fn decode_policy(json: OsString) -> ExecResult<Policy> {
    let json = json.into_string().map_err(|_| ExecError::PolicyNotUtf8)?;

    serde_json::from_str(&json).map_err(ExecError::Decode)
}

fn run(invocation: Invocation) -> ExecResult<Infallible> {
    let policy = decode_policy(invocation.policy)?;

    if invocation.program != policy.executable {
        return Err(ExecError::ProgramNotGranted);
    }

    let caps = policy.to_capability_set().map_err(ExecError::Policy)?;
    let mut target = Command::new(invocation.program);
    target.args(invocation.args);

    apply(&caps)?;

    Err(ExecError::Exec(target.exec()))
}

fn apply(caps: &nono::CapabilitySet) -> ExecResult<()> {
    let applied = Sandbox::apply_auto(caps).map_err(ExecError::Apply);
    #[cfg(target_os = "linux")]
    let applied = applied.and_then(|fallback| refuse_proxy_fallback(&fallback));

    applied
}

/// A kernel without Landlock network rules gets a seccomp fallback. Blocking
/// all network is installed inline; proxy-only needs a supervisor polling a
/// notify fd, which an exec'd worker has none of, so it is refused.
#[cfg(target_os = "linux")]
const fn refuse_proxy_fallback(fallback: &nono::sandbox::SeccompNetFallback) -> ExecResult<()> {
    use nono::sandbox::SeccompNetFallback;

    match fallback {
        SeccompNetFallback::None | SeccompNetFallback::BlockAll => Ok(()),
        SeccompNetFallback::ProxyOnly { .. } => Err(ExecError::ProxyNeedsLandlockNetwork),
    }
}

fn main() -> ExitCode {
    match parse_args(std::env::args_os().skip(1)).and_then(run) {
        Ok(never) => match never {},
        Err(error) => {
            eprintln!("tack-exec: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::ffi::OsStringExt;

    use super::*;

    #[test]
    fn parses_policy_and_preserves_raw_target_arguments() {
        let arg = OsString::from_vec(vec![0xff]);
        let args = ["{}".into(), "/bin/worker".into(), arg.clone()];

        assert_eq!(
            parse_args(args.into_iter()).ok(),
            Some(Invocation {
                policy: "{}".into(),
                program: "/bin/worker".into(),
                args: vec![arg],
            })
        );
    }

    #[test]
    fn names_each_missing_argument() {
        let missing_policy = parse_args(std::iter::empty()).err();
        let missing_program = parse_args(["{}".into()].into_iter()).err();

        assert_eq!(
            missing_policy.as_ref().map(ToString::to_string).as_deref(),
            Some("missing sandbox policy")
        );
        assert_eq!(
            missing_program.as_ref().map(ToString::to_string).as_deref(),
            Some("missing target program")
        );
    }

    #[test]
    fn rejects_a_bad_policy_and_an_ungranted_program_before_the_sandbox() {
        let policy = r#"{"grants":{},"network":"blocked","executable":"/bin/sh"}"#;
        let ungranted = Invocation {
            policy: policy.into(),
            program: "/bin/ls".into(),
            args: Vec::new(),
        };

        assert!(matches!(
            decode_policy(OsString::from_vec(vec![0xff])),
            Err(ExecError::PolicyNotUtf8)
        ));
        assert!(matches!(
            decode_policy("[".into()),
            Err(ExecError::Decode(_))
        ));
        assert!(matches!(run(ungranted), Err(ExecError::ProgramNotGranted)));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_proxy_only_seccomp_fallback_is_refused_by_name() {
        use nono::sandbox::SeccompNetFallback;

        let proxy = SeccompNetFallback::ProxyOnly {
            proxy_port: 8080,
            bind_ports: Vec::new(),
        };

        assert!(refuse_proxy_fallback(&SeccompNetFallback::None).is_ok());
        assert!(refuse_proxy_fallback(&SeccompNetFallback::BlockAll).is_ok());
        assert_eq!(
            refuse_proxy_fallback(&proxy)
                .err()
                .map(|error| error.to_string())
                .as_deref(),
            Some("a proxy-only network needs Landlock network rules (ABI v4) on this kernel")
        );
    }
}
