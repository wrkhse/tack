use std::future::{self, Future};
use std::time::Duration;

use serde_json::Value;
use tack_core::{Deny, Hook, HookName, Need, ToolKind, Verdict};

use crate::Cx;
use crate::limit::DEFAULT_LIMIT;
use crate::tool::{CallError, Pending};

type Handler = Box<dyn Fn(Value, Cx) -> Pending<Result<Verdict, CallError>> + Send + Sync>;

/// One hook handler of a plugin: the hook it answers, named by its payload
/// type, and the function that answers it.
pub struct HookHandler {
    hook: HookName,
    name: &'static str,
    observe: bool,
    only: Option<Vec<ToolKind>>,
    needs: Vec<Need>,
    limit: Duration,
    handler: Handler,
}

impl HookHandler {
    /// A handler named `name` answering the hook `H` names. Prefer the
    /// `hook!` macro, which names the handler after its function.
    #[must_use]
    pub fn new<H, F, Fut>(name: &'static str, handler: F) -> Self
    where
        H: Hook,
        F: Fn(H, Cx) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<H::Answer, Deny>> + Send + 'static,
    {
        let handler: Handler =
            Box::new(
                move |payload, cx| match serde_json::from_value::<H>(payload) {
                    Ok(payload) => {
                        let call = handler(payload, cx);
                        Box::pin(async move { call.await.map(Into::into).map_err(CallError::Deny) })
                    }
                    Err(error) => Box::pin(future::ready(Err(CallError::Args(error.to_string())))),
                },
            );

        Self {
            hook: H::NAME,
            name,
            observe: false,
            only: None,
            needs: Vec::new(),
            limit: DEFAULT_LIMIT,
            handler,
        }
    }

    /// Runs the handler without the harness waiting for it; its verdict is
    /// ignored. Suits a handler that only records.
    #[must_use]
    pub const fn observe(mut self) -> Self {
        self.observe = true;
        self
    }

    /// For a tool hook, only calls of these kinds reach the handler; the
    /// native plugin skips every other tool.
    #[must_use]
    pub fn only(mut self, kinds: impl IntoIterator<Item = ToolKind>) -> Self {
        self.only = Some(kinds.into_iter().collect());
        self
    }

    /// Declares what the handler needs, granted as a tool's needs are: until
    /// the user grants them, the hook does not run.
    #[must_use]
    pub fn needs(mut self, needs: impl IntoIterator<Item = Need>) -> Self {
        self.needs = needs.into_iter().collect();
        self
    }

    /// Lets one run take up to `SECS` seconds before its worker is killed,
    /// in place of `DEFAULT_LIMIT`; the harness waits that long and a
    /// little more. Past `MAX_LIMIT_SECS` it does not build:
    ///
    /// ```compile_fail
    /// # use tack_plugin::{Cx, Idle, Verdict, hook};
    /// # use tack_core::Deny;
    /// # async fn done(_: Idle, _: Cx) -> Result<Verdict, Deny> { Ok(Verdict::allow()) }
    /// let _ = hook!(done).limit_secs::<601>();
    /// ```
    #[must_use]
    pub const fn limit_secs<const SECS: u64>(mut self) -> Self {
        self.limit = crate::limit::checked::<SECS>();
        self
    }

    /// How long one run may take.
    #[must_use]
    pub const fn limit(&self) -> Duration {
        self.limit
    }

    /// What the handler needs.
    #[must_use]
    pub fn required(&self) -> &[Need] {
        &self.needs
    }

    /// The kinds `.only` names, or `None` for every tool.
    #[must_use]
    pub fn kinds(&self) -> Option<&[ToolKind]> {
        self.only.as_deref()
    }

    /// Whether a tool hook's `payload` reaches this handler: a call of a
    /// kind `.only` names. Every payload reaches a handler without `.only`.
    #[must_use]
    pub fn reaches(&self, payload: &Value) -> bool {
        let Some(only) = &self.only else {
            return true;
        };
        let tool = payload
            .get("tool")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let kinds: Vec<ToolKind> = payload
            .get("kinds")
            .and_then(|kinds| serde_json::from_value(kinds.clone()).ok())
            .unwrap_or_default();
        only.iter().any(|kind| kind.matches(tool, &kinds))
    }

    /// Whether the harness goes on without waiting for the handler.
    #[must_use]
    pub const fn observed(&self) -> bool {
        self.observe
    }

    /// The hook this handler answers.
    #[must_use]
    pub const fn hook(&self) -> HookName {
        self.hook
    }

    /// The handler's name, as its function is named.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        self.name
    }

    /// Runs the handler with `payload` as JSON. Only a worker calls this.
    ///
    /// # Errors
    ///
    /// `CallError::Args` when `payload` does not fit the hook, and the
    /// handler's deny.
    pub fn call(&self, payload: Value, cx: Cx) -> Pending<Result<Verdict, CallError>> {
        (self.handler)(payload, cx)
    }
}

/// A hook handler named after its function, answering the hook its first
/// parameter's type names: `hook!(check_push)` for
/// `async fn check_push(call: ToolBefore, cx: Cx) -> Result<Verdict, Deny>`.
///
/// A first parameter that is no hook's payload does not build; the error
/// names the type as not a hook payload:
///
/// ```compile_fail,E0277
/// use tack_plugin::{hook, Cx, Verdict};
/// use tack_core::Deny;
///
/// async fn wrong(_: String, _: Cx) -> Result<Verdict, Deny> {
///     Ok(Verdict::allow())
/// }
///
/// let _ = hook!(wrong);
/// ```
#[macro_export]
macro_rules! hook {
    ($handler:ident) => {
        $crate::HookHandler::new(::core::stringify!($handler), $handler)
    };
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use tack_core::{Deny, ToolBefore, ToolKind, Verdict};

    use super::HookHandler;
    use crate::Cx;

    async fn gate(_: ToolBefore, _: Cx) -> Result<Verdict, Deny> {
        Ok(Verdict::allow())
    }

    #[test]
    fn only_a_named_kind_reaches_a_handler_with_only() {
        let reads = HookHandler::new("gate", gate).only([ToolKind::Read]);
        let every = HookHandler::new("gate", gate);
        let shell = json!({ "tool": "bash", "kinds": [] });

        assert!(!reads.reaches(&shell));
        assert!(every.reaches(&shell));
    }
}
