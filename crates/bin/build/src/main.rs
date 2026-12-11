//! The tack command-line entry point.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use tack_cli::{BuildError, build_mcp};

const USAGE: &str = "usage: tack [--version | build <plugin-dir> --out <dist-dir> [--target mcp]]";

enum CliError {
    Usage(String),
    Build(BuildError),
}

fn version() -> String {
    format!("tack {}", env!("CARGO_PKG_VERSION"))
}

/// The output folder of `build`'s options. `--target` names the one
/// target there is, `mcp`.
fn parse_build_args(rest: &[String]) -> Result<&str, CliError> {
    let mut out = None;
    let mut args = rest.iter();

    while let Some(flag) = args.next() {
        let value = args
            .next()
            .ok_or_else(|| CliError::Usage(format!("{flag} needs a value")))?
            .as_str();
        match (flag.as_str(), value) {
            ("--out", _) => out = Some(value),
            ("--target", "mcp") => {}
            ("--target", _) => return Err(CliError::Usage(format!("unknown target {value}"))),
            _ => return Err(CliError::Usage(format!("unknown build option {flag}"))),
        }
    }

    out.ok_or_else(|| CliError::Usage("build needs --out <dist-dir>".into()))
}

fn run_build(
    plugin_dir: &Path,
    out: &Path,
    env: &impl Fn(&str) -> Option<OsString>,
) -> Result<Vec<PathBuf>, BuildError> {
    let tack = std::env::current_exe().map_err(BuildError::Io)?;
    let exec = tack_sandbox::beside(&tack).map_err(BuildError::TackExecMissing)?;
    let cargo = env("CARGO").unwrap_or_else(|| "cargo".into());

    build_mcp(plugin_dir, out, &exec, &cargo)
}

/// Run one command, reading the environment through `env` and handing each
/// line of output to `emit`, so tests need neither a child process nor
/// changes to the process environment.
fn dispatch(
    args: &[String],
    env: &impl Fn(&str) -> Option<OsString>,
    emit: &mut impl FnMut(&str),
) -> Result<(), CliError> {
    match args {
        [] => emit(&version()),
        [flag] if flag == "--version" => emit(&version()),
        [command, plugin_dir, rest @ ..] if command == "build" => {
            let out = parse_build_args(rest)?;
            let written =
                run_build(Path::new(plugin_dir), Path::new(out), env).map_err(CliError::Build)?;

            for path in written {
                emit(&path.display().to_string());
            }
        }
        _ => return Err(CliError::Usage("unknown arguments".into())),
    }
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let env = |name: &str| std::env::var_os(name);

    if let Err(error) = dispatch(&args, &env, &mut |line| println!("{line}")) {
        match error {
            CliError::Usage(message) => {
                eprintln!("tack: {message}");
                eprintln!("{USAGE}");
                std::process::exit(2);
            }
            CliError::Build(error) => {
                eprintln!("tack: {error}");
                std::process::exit(1);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owned(args: &[&str]) -> Vec<String> {
        args.iter().map(|&arg| arg.to_owned()).collect()
    }

    fn usage(args: &[&str]) -> String {
        match dispatch(&owned(args), &|_| None, &mut |_| {}) {
            Err(CliError::Usage(message)) => message,
            _ => panic!("{args:?} must be a usage error"),
        }
    }

    #[test]
    fn dispatch_emits_the_version() {
        for args in [&[][..], &["--version"]] {
            let mut lines = Vec::new();
            let result = dispatch(&owned(args), &|_| None, &mut |line| {
                lines.push(line.to_owned());
            });

            assert!(result.is_ok());
            assert_eq!(lines, [version()]);
        }
    }

    #[test]
    fn build_reads_the_out_dir_and_only_the_mcp_target() {
        let args = owned(&["--target", "mcp", "--out", "dist"]);

        assert!(matches!(parse_build_args(&args), Ok("dist")));
        assert_eq!(
            usage(&["build", "p", "--out", "d", "--target", "opencode"]),
            "unknown target opencode"
        );
        assert_eq!(
            usage(&["build", "p", "--call-timeout-ms", "5"]),
            "unknown build option --call-timeout-ms"
        );
        assert_eq!(usage(&["build", "p", "--out"]), "--out needs a value");
        assert_eq!(usage(&["build", "p"]), "build needs --out <dist-dir>");
        assert_eq!(usage(&["bogus"]), "unknown arguments");
        assert_eq!(usage(&["bogus", "p", "--out", "d"]), "unknown arguments");
    }
}
