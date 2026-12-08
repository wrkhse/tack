//! `#[handler]` marks a tool's handler function. Its doc comment becomes the
//! tool's description, which `tool!` reads:
//!
//! ```ignore
//! /// Create a file, or overwrite one
//! #[handler]
//! pub async fn write_file(args: WriteFile, cx: Cx) -> Result<Content, Deny> { … }
//!
//! tool!(write_file).needs([FsWrite])
//! ```

use proc_macro::TokenStream;
use proc_macro2::Span;
use quote::quote;
use syn::{Expr, ItemFn, Lit, Meta, parse_macro_input};

/// Adds `DESCRIPTION`, from the doc comment, beside the handler.
///
/// The function stays as written; a module of the same name holds the doc
/// comment's lines, trimmed and joined by spaces. A module lives in the type namespace, so one `use` imports both, and
/// `tool!(write_file)` finds `write_file::DESCRIPTION`.
///
/// A handler without a doc comment does not compile: every tool tells its
/// agents what it does.
#[proc_macro_attribute]
pub fn handler(args: TokenStream, item: TokenStream) -> TokenStream {
    let function = parse_macro_input!(item as ItemFn);

    if !args.is_empty() {
        return error(Span::call_site(), "#[handler] takes no arguments");
    }

    let description = doc(&function);
    if description.is_empty() {
        return error(
            function.sig.ident.span(),
            "a #[handler] needs a doc comment: it is the tool's description",
        );
    }

    let name = &function.sig.ident;
    let vis = &function.vis;
    quote! {
        #function

        #[doc(hidden)]
        #vis mod #name {
            pub const DESCRIPTION: &str = #description;
        }
    }
    .into()
}

/// The doc comment's lines, trimmed, joined by one space.
fn doc(function: &ItemFn) -> String {
    let lines: Vec<String> = function
        .attrs
        .iter()
        .filter(|attr| attr.path().is_ident("doc"))
        .filter_map(|attr| match &attr.meta {
            Meta::NameValue(meta) => match &meta.value {
                Expr::Lit(expr) => match &expr.lit {
                    Lit::Str(text) => Some(text.value().trim().to_owned()),
                    _ => None,
                },
                _ => None,
            },
            _ => None,
        })
        .filter(|line| !line.is_empty())
        .collect();

    lines.join(" ")
}

fn error(span: Span, message: &str) -> TokenStream {
    syn::Error::new(span, message).to_compile_error().into()
}

#[cfg(test)]
mod tests {
    use super::doc;

    #[test]
    fn the_doc_lines_are_trimmed_and_joined_and_blank_ones_dropped() {
        let function: syn::ItemFn = syn::parse_quote! {
            /// Create a file,
            ///
            ///    or overwrite one
            #[inline]
            async fn write_file() {}
        };

        assert_eq!(doc(&function), "Create a file, or overwrite one");
    }

    #[test]
    fn no_doc_comment_is_empty() {
        let function: syn::ItemFn = syn::parse_quote! { fn bare() {} };

        assert_eq!(doc(&function), "");
    }
}
