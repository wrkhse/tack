use std::fmt;
use std::future::{self, Future};
use std::marker::PhantomData;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use incur::schema::Type;
use incur::{Command, Context, Schema};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer};
use serde_json::{Map, Value};
use tack_core::{Content, Deny, Need};

use crate::Cx;
use crate::limit::{self, DEFAULT_LIMIT};

/// A boxed future that can move between threads.
pub type Pending<T> = Pin<Box<dyn Future<Output = T> + Send>>;

/// The `_meta` of the MCP request a call came in, which none has from the
/// command line.
pub type Meta = Option<Arc<Map<String, Value>>>;

/// Sends one call, the tool's name, its arguments as JSON and its request's
/// `_meta`, to where the tool's code runs, and returns its result.
pub type Forward =
    Arc<dyn Fn(&'static str, Value, Meta) -> Pending<Result<Content, incur::Error>> + Send + Sync>;

/// Told of each call whose arguments did not fit the tool's schema, by the
/// tool's name and its request's `_meta`. Such a call is never forwarded.
pub type Refused = Arc<dyn Fn(&'static str, Meta) + Send + Sync>;

type Handler = Box<dyn Fn(Value, Cx) -> Pending<Result<Content, CallError>> + Send + Sync>;

type Front = Box<dyn FnOnce(Forward) -> Command + Send + Sync>;

/// One tool of a plugin: its name, what it needs, and its handler.
pub struct Tool {
    name: &'static str,
    needs: Vec<Need>,
    limit: Duration,
    description: Option<&'static str>,
    schema: fn() -> Type,
    handler: Handler,
    front: Front,
}

impl Tool {
    /// A tool named `name` that runs `handler` with arguments of type `A`.
    /// Prefer the `tool!` macro, which names the tool after its function.
    #[must_use]
    pub fn new<A, F, Fut>(name: &'static str, handler: F) -> Self
    where
        A: Schema + DeserializeOwned + 'static,
        F: Fn(A, Cx) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Content, Deny>> + Send + 'static,
    {
        let handler: Handler = Box::new(move |args, cx| match serde_json::from_value::<A>(args) {
            Ok(args) => {
                let call = handler(args, cx);
                Box::pin(async move { call.await.map_err(CallError::Deny) })
            }
            Err(error) => Box::pin(future::ready(Err(CallError::Args(error.to_string())))),
        });
        let front: Front = Box::new(move |forward| {
            Command::new().run(move |c: Context<(), Raw<A>>| {
                if let Some(Reached(reached)) = c.var() {
                    reached.store(true, Ordering::Relaxed);
                }
                let call = forward(name, c.options.value, c.meta);
                async move { call.await.map(|content| content.as_text().to_owned()) }
            })
        });

        Self {
            name,
            needs: Vec::new(),
            limit: DEFAULT_LIMIT,
            description: None,
            schema: A::schema,
            handler,
            front,
        }
    }

    /// Declares what the tool needs.
    #[must_use]
    pub fn needs(mut self, needs: impl IntoIterator<Item = Need>) -> Self {
        self.needs = needs.into_iter().collect();
        self
    }

    /// Lets one call run up to `SECS` seconds before its worker is killed,
    /// in place of `DEFAULT_LIMIT`. Past `MAX_LIMIT_SECS` it does not
    /// build:
    ///
    /// ```compile_fail
    /// # use tack_plugin::{Cx, handler, tool};
    /// # use tack_core::{Content, Deny};
    /// # #[derive(serde::Deserialize, incur::Schema)]
    /// # struct Noop {}
    /// # /// Slow
    /// # #[handler]
    /// # async fn slow(_: Noop, _: Cx) -> Result<Content, Deny> { Ok(Content::text("")) }
    /// let _ = tool!(slow).limit_secs::<601>();
    /// ```
    #[must_use]
    pub const fn limit_secs<const SECS: u64>(mut self) -> Self {
        self.limit = limit::checked::<SECS>();
        self
    }

    /// How long one call may run.
    #[must_use]
    pub const fn limit(&self) -> Duration {
        self.limit
    }

    /// Describes the tool for its help and its agents.
    #[must_use]
    pub const fn describe(mut self, description: &'static str) -> Self {
        self.description = Some(description);
        self
    }

    /// The tool's name, as its function is named.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        self.name
    }

    /// The tool's description.
    #[must_use]
    pub const fn description(&self) -> Option<&'static str> {
        self.description
    }

    /// The JSON Schema of the tool's arguments, as MCP `tools/list` gives it.
    #[must_use]
    pub fn input_schema(&self) -> Value {
        incur::schema::json_schema(&(self.schema)())
    }

    /// What the tool needs.
    #[must_use]
    pub fn required(&self) -> &[Need] {
        &self.needs
    }

    /// The tool's command-line name: its name in kebab case.
    #[must_use]
    pub fn command_name(&self) -> String {
        self.name.replace('_', "-")
    }

    /// Runs the handler with `args` as JSON. Only a worker calls this: the
    /// front sends calls through its command's `Forward`.
    ///
    /// # Errors
    ///
    /// `CallError::Args` when `args` do not fit the tool, and the handler's
    /// deny.
    pub fn call(&self, args: Value, cx: Cx) -> Pending<Result<Content, CallError>> {
        (self.handler)(args, cx)
    }

    /// The tool as an incur command whose calls go to `forward`. The command
    /// checks arguments against the tool's schema, and tells `refused` of a
    /// call they do not fit; the handler never runs here.
    /// Over MCP it is named as the tool is, in snake case, and a tool that
    /// needs no write is marked `readOnlyHint`.
    #[must_use]
    pub fn into_command(self, forward: Forward, refused: Refused) -> Command {
        let read_only = !self.needs.contains(&Need::FsWrite);
        let annotations = incur::mcp::Annotations {
            read_only_hint: read_only.then_some(true),
            ..incur::mcp::Annotations::default()
        };
        let tool = incur::mcp::Tool::new()
            .name(self.name)
            .annotations(annotations);
        let name = self.name;
        let command = (self.front)(forward)
            .mcp(tool)
            .middleware(move |mut c, next| {
                let reached = Arc::new(AtomicBool::new(false));
                c.set(Reached(Arc::clone(&reached)));
                let (meta, refused) = (c.meta.clone(), Arc::clone(&refused));
                async move {
                    next.run(c).await?;
                    if !reached.load(Ordering::Relaxed) {
                        refused(name, meta);
                    }
                    Ok(())
                }
            });
        match self.description {
            Some(description) => command.description(description),
            None => command,
        }
    }
}

/// Set once a call's arguments fit and its command runs.
struct Reached(Arc<AtomicBool>);

/// Why a worker's call did not return content.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CallError {
    /// The arguments do not fit the tool.
    Args(String),
    /// The handler refused.
    Deny(Deny),
}

impl CallError {
    /// The machine-readable name of the error.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Args(_) => "invalid_args",
            Self::Deny(deny) => deny.code(),
        }
    }
}

impl fmt::Display for CallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Args(reason) => write!(f, "invalid_args {reason}"),
            Self::Deny(deny) => deny.fmt(f),
        }
    }
}

impl std::error::Error for CallError {}

/// A tool's arguments kept as JSON, with the schema of `A`: the front checks
/// them and forwards them untouched.
struct Raw<A> {
    value: Value,
    args: PhantomData<fn() -> A>,
}

impl<A: Schema> Schema for Raw<A> {
    fn schema() -> Type {
        A::schema()
    }
}

impl<'de, A> Deserialize<'de> for Raw<A> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Self {
            value: Value::deserialize(deserializer)?,
            args: PhantomData,
        })
    }
}

/// A tool named after its handler function and described by its doc
/// comment: `tool!(write_file)` on a `#[handler]` function.
#[macro_export]
macro_rules! tool {
    ($handler:ident) => {
        $crate::Tool::new(::core::stringify!($handler), $handler).describe($handler::DESCRIPTION)
    };
}
