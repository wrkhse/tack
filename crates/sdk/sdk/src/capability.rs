use std::future::Future;

use tack_core::{Deny, Need};

use crate::Cx;

/// Access a handler or task asks for by taking it as an argument, which also
/// declares its need: `async fn write_file(args: WriteFile, cx: Cx, files: WriteFiles)`.
///
/// It says what the code uses; the sandbox is what confines it.
pub trait Capability: Send + 'static {
    /// What the user grants.
    const NEED: Need;

    /// The capability itself. A run is given it; a test calls this.
    fn given() -> Self;
}

/// A tool's or hook's function: async, taking its input, a `Cx` and up to
/// three capabilities.
///
/// ```compile_fail,E0277
/// # use tack_plugin::{Cx, Idle, Nudge, hook};
/// # use tack_core::Deny;
/// async fn done(_: Idle, _: Cx, files: String) -> Result<Nudge, Deny> { Ok(Nudge::allow()) }
///
/// let _ = hook!(done);
/// ```
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a handler",
    label = "a handler is an async function of its input, a `Cx`, then up to three of `ReadFiles`, `WriteFiles` and `Exec`"
)]
pub trait Handler<In, Out, Caps>: Send + Sync + 'static {
    /// The needs of the capabilities it takes.
    const NEEDS: &'static [Need];

    /// What it returns when called.
    type Run: Future<Output = Result<Out, Deny>> + Send + 'static;

    /// Runs it with those capabilities.
    fn run(&self, input: In, cx: Cx) -> Self::Run;
}

/// A task's function: async, taking a `Cx` and up to three capabilities.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a task",
    label = "a task is an async function of a `Cx`, then up to three of `ReadFiles`, `WriteFiles` and `Exec`"
)]
pub trait TaskHandler<Caps>: Send + Sync + 'static {
    /// The needs of the capabilities it takes.
    const NEEDS: &'static [Need];

    /// What it returns when called.
    type Run: Future<Output = Result<(), Deny>> + Send + 'static;

    /// Runs it with those capabilities.
    fn run(&self, cx: Cx) -> Self::Run;
}

macro_rules! handlers {
    ($($cap:ident)*) => {
        impl<In, Out, F, Fut, $($cap: Capability),*> Handler<In, Out, ($($cap,)*)> for F
        where
            F: Fn(In, Cx, $($cap),*) -> Fut + Send + Sync + 'static,
            Fut: Future<Output = Result<Out, Deny>> + Send + 'static,
        {
            const NEEDS: &'static [Need] = &[$($cap::NEED),*];

            type Run = Fut;

            fn run(&self, input: In, cx: Cx) -> Fut {
                self(input, cx, $($cap::given()),*)
            }
        }

        impl<F, Fut, $($cap: Capability),*> TaskHandler<($($cap,)*)> for F
        where
            F: Fn(Cx, $($cap),*) -> Fut + Send + Sync + 'static,
            Fut: Future<Output = Result<(), Deny>> + Send + 'static,
        {
            const NEEDS: &'static [Need] = &[$($cap::NEED),*];

            type Run = Fut;

            fn run(&self, cx: Cx) -> Fut {
                self(cx, $($cap::given()),*)
            }
        }
    };
}
handlers!();
handlers!(A);
handlers!(A B);
handlers!(A B C);
