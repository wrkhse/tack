//! A scratch folder and a manifest whose harness folders live in it, for the
//! unit tests of `skills` and `install`.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::json;

use crate::manifest::{Homes, Manifest, ToolInfo};

/// A scratch folder, removed on drop.
pub struct Scratch(pub PathBuf);

impl Scratch {
    pub fn new(name: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir =
            std::env::temp_dir().join(format!("tack-cli-{name}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).expect("scratch");
        Self(dir)
    }

    /// A manifest whose harness folders all live in this scratch folder.
    pub fn manifest(
        &self,
        version: Option<&'static str>,
        description: Option<&'static str>,
    ) -> Manifest {
        let tool = |name: &'static str, granted| ToolInfo {
            name,
            command: name.replace('_', "-"),
            description: "Does it",
            input_schema: json!({"type": "object", "properties": {"path": {"type": "string"}}}),
            granted,
            limit: tack_plugin::DEFAULT_LIMIT,
        };
        Manifest {
            name: "fs",
            version,
            description,
            tools: vec![tool("read_file", true), tool("write_file", false)],
            hooks: Vec::new(),
            homes: Homes {
                home: self.0.join("home"),
                config: self.0.join("config"),
                claude: self.0.join("claude"),
                pi: self.0.join("pi"),
                codex: self.0.join("codex-home"),
                plugin: self.0.join("config/fs"),
            },
        }
    }

    /// An executable `codex` stand-in named `name` that runs `body`.
    pub fn codex(&self, name: &str, body: &str) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("codex");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod");
        path
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub fn run<T>(future: impl Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime")
        .block_on(future)
}
