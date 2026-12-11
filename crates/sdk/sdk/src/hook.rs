use std::future::{self, Future};

use serde_json::Value;
use tack_core::{Deny, Hook, HookName, Verdict};

use crate::Cx;
use crate::tool::{CallError, Pending};

type Handler = Box<dyn Fn(Value, Cx) -> Pending<Result<Verdict, CallError>> + Send + Sync>;

/// One hook handler of a plugin: the hook it answers, named by its payload
/// type, and the function that answers it.
pub struct HookHandler {
    hook: HookName,
    name: &'static str,
    observe: bool,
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
        Fut: Future<Output = Result<Verdict, Deny>> + Send + 'static,
    {
        let handler: Handler =
            Box::new(
                move |payload, cx| match serde_json::from_value::<H>(payload) {
                    Ok(payload) => {
                        let call = handler(payload, cx);
                        Box::pin(async move { call.await.map_err(CallError::Deny) })
                    }
                    Err(error) => Box::pin(future::ready(Err(CallError::Args(error.to_string())))),
                },
            );

        Self {
            hook: H::NAME,
            name,
            observe: false,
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
