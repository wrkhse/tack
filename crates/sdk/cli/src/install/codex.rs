//! Codex reads plugins from marketplaces: the plugin's own local marketplace,
//! in its config folder, added and installed with Codex's `plugin` commands so
//! Codex keeps its own config and cache.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use serde_json::json;
use tokio::process::Command;

use super::trust::{self, Trust};
use super::{Plan, Row, failed, files, pretty};

/// The plugin's bundled hooks, beside its manifest.
const HOOKS: &str = "hooks/hooks.json";

/// How long one `codex` command may run.
const TIMEOUT: Duration = Duration::from_secs(60);

pub async fn install(plan: &Plan<'_>) -> Result<Vec<Row>, incur::Error> {
    let mut rows = write_plugin(plan)?;

    // Codex caches a plugin by version: drop an earlier install first.
    let _ = codex(plan, &["plugin", "remove", &id(plan)]).await;
    let _ = codex(
        plan,
        &["plugin", "marketplace", "remove", &marketplace(plan)],
    )
    .await;
    let root = plan.folder().display().to_string();
    rows.push(
        codex(plan, &["plugin", "marketplace", "add", &root])
            .await
            .map_err(|e| failed(&e))?,
    );
    rows.push(
        codex(plan, &["plugin", "add", &id(plan)])
            .await
            .map_err(|e| failed(&e))?,
    );
    rows.extend(trust_hooks(plan, true)?);

    Ok(rows)
}

pub async fn uninstall(plan: &Plan<'_>) -> Result<Vec<Row>, incur::Error> {
    let mut rows = Vec::new();

    // A plugin Codex no longer has is not an error: the files still go.
    let (id, marketplace) = (id(plan), marketplace(plan));
    let commands: [&[&str]; 2] = [
        &["plugin", "remove", &id],
        &["plugin", "marketplace", "remove", &marketplace],
    ];
    for args in commands {
        rows.push(codex(plan, args).await.unwrap_or_else(|reason| Row {
            action: "skipped",
            path: reason,
        }));
    }
    rows.extend(trust_hooks(plan, false)?);
    rows.extend(remove_plugin(plan)?);

    Ok(rows)
}

/// The local marketplace and the plugin's files: its manifest, its MCP
/// server and its bundled hooks.
fn write_plugin(plan: &Plan<'_>) -> Result<Vec<Row>, incur::Error> {
    let root = plan.folder();
    let name = plan.manifest.name;
    let plugin = root.join("plugins").join(name);
    let mut rows = Vec::new();

    rows.extend(files::write(
        &root.join(".agents/plugins/marketplace.json"),
        &pretty(&json!({
            "name": marketplace(plan),
            "interface": { "displayName": format!("tack: {name}") },
            "plugins": [{
                "name": name,
                "source": { "source": "local", "path": format!("./plugins/{name}") },
                "policy": { "installation": "AVAILABLE", "authentication": "ON_INSTALL" },
                "category": "Developer Tools",
            }],
        }))?,
    )?);
    rows.extend(files::write(
        &plugin.join(".codex-plugin/plugin.json"),
        &pretty(&json!({
            "name": name,
            "version": plan.version(),
            "description": plan.description(),
            "mcpServers": "./.mcp.json",
            "interface": { "displayName": name, "shortDescription": plan.description() },
        }))?,
    )?);
    // Codex starts MCP servers with a reduced environment: pass on what
    // locates the grants, the span log and the plugin's own files, so the
    // server shares them with the user's shell and the hooks.
    let mut servers = plan.servers()?;
    if let Some(server) = servers.get_mut(name) {
        server["env_vars"] = json!([
            "HOME",
            "XDG_CACHE_HOME",
            "XDG_CONFIG_HOME",
            "XDG_DATA_HOME",
            "XDG_STATE_HOME"
        ]);
        // Codex gives up on a tool call after 60 s unless told otherwise.
        server["tool_timeout_sec"] = json!(plan.tool_wait_sec());
    }
    rows.extend(files::write(
        &plugin.join(".mcp.json"),
        &pretty(&json!({ "mcpServers": servers }))?,
    )?);
    // Codex reads a plugin's bundled hooks from hooks/hooks.json.
    if let Some(hooks) = plan.command_hooks()? {
        rows.extend(files::write(
            &plugin.join(HOOKS),
            &pretty(&json!({ "hooks": hooks }))?,
        )?);
    }

    Ok(rows)
}

/// Removes what `write_plugin` wrote, and the folders it leaves empty.
fn remove_plugin(plan: &Plan<'_>) -> Result<Vec<Row>, incur::Error> {
    let root = plan.folder();
    let plugin = root.join("plugins").join(plan.manifest.name);
    let paths = [
        plugin.join(HOOKS),
        plugin.join(".mcp.json"),
        plugin.join(".codex-plugin/plugin.json"),
        root.join(".agents/plugins/marketplace.json"),
    ];
    let mut rows = Vec::new();
    for path in paths {
        rows.extend(files::remove(&path, &root)?);
    }
    Ok(rows)
}

/// Writes, or with `trusted` false removes, Codex's trust in each bundled
/// hook, in `$CODEX_HOME/config.toml`. Every other line stays as it was.
fn trust_hooks(plan: &Plan<'_>, trusted: bool) -> Result<Vec<Row>, incur::Error> {
    let trusts: Vec<Trust> = plan
        .command_events()?
        .into_iter()
        .map(|hook| Trust::new(&id(plan), &hook, hook.timeout))
        .collect();
    let config = plan.manifest.homes.codex.join("config.toml");
    let text = match std::fs::read_to_string(&config) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(failed(&format!("{}: {error}", config.display()))),
    };
    let next = if trusted {
        trust::add(&text, &trusts)
    } else {
        trust::remove(&text, &trusts)
    };
    if next == text {
        return Ok(Vec::new());
    }

    files::write(&config, &next)
}

fn marketplace(plan: &Plan<'_>) -> String {
    format!("tack-{}", plan.manifest.name)
}

fn id(plan: &Plan<'_>) -> String {
    format!("{}@{}", plan.manifest.name, marketplace(plan))
}

/// Runs `codex args` with the caller's environment, so `CODEX_HOME` chooses
/// the Codex home.
async fn codex(plan: &Plan<'_>, args: &[&str]) -> Result<Row, String> {
    let line = format!("codex {}", args.join(" "));
    let run = Command::new(plan.codex)
        .args(args)
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output();
    let out = tokio::time::timeout(TIMEOUT, run)
        .await
        .map_err(|_| format!("{line}: no answer within {}s", TIMEOUT.as_secs()))?
        .map_err(|error| format!("{line}: {error}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!("{line}: {} {}", out.status, stderr.trim()));
    }

    Ok(Row::new("ran", Path::new(&line)))
}
