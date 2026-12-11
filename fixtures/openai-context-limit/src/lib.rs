//! Restores catalog context limits for `OpenAI` models when signed in with
//! `ChatGPT`. The built-in `ChatGPT` sign-in clamps every `OpenAI` model to
//! context 400k and input 272k; this puts back the provider catalog's limits,
//! such as 1.05M and 922k.
//!
//! Experimental: the `ChatGPT` backend may still refuse prompts above 272k.
//! Uninstall the plugin to return to the clamped limits.

use tack::sandbox::sandbox;
use tack::{Change, Cx, Deny, Models, Plugin, hook, plugin};

/// The provider whose models are restored.
pub const PROVIDER_ID: &str = "openai";
/// The input limit the `ChatGPT` sign-in clamps to.
pub const CLAMPED_INPUT: u64 = 272_000;

/// The openai-context-limit plugin's definition.
#[must_use]
pub fn definition() -> Plugin {
    plugin("openai-context-limit")
        .version(env!("CARGO_PKG_VERSION"))
        .describe("Restores OpenAI models' catalog context limits")
        .hooks([hook!(restore_context_limits)])
        .register(sandbox())
}

/// Gives each clamped `OpenAI` model its catalog's context and input, where
/// the catalog's context is larger.
///
/// # Errors
///
/// Never.
pub async fn restore_context_limits(mut catalog: Models, _cx: Cx) -> Result<Change<Models>, Deny> {
    let mut changed = false;
    for model in &mut catalog.models {
        if model.provider != PROVIDER_ID || model.limit.input != Some(CLAMPED_INPUT) {
            continue;
        }
        let Some(source) = model.source else { continue };
        if source.context <= model.limit.context {
            continue;
        }
        model.limit.context = source.context;
        model.limit.input = source.input;
        changed = true;
    }
    Ok(if changed {
        Change::To(catalog)
    } else {
        Change::Keep
    })
}

#[cfg(test)]
mod tests {
    use tack::{Limit, ModelEntry};

    use super::*;

    fn model(provider: &str, input: Option<u64>, source: Option<Limit>) -> ModelEntry {
        ModelEntry {
            provider: provider.to_owned(),
            id: "gpt".to_owned(),
            limit: Limit {
                context: 400_000,
                input,
                output: 128_000,
            },
            source,
        }
    }

    const CATALOG: Limit = Limit {
        context: 1_050_000,
        input: Some(922_000),
        output: 128_000,
    };

    #[tokio::test]
    async fn a_clamped_openai_model_gets_its_catalog_limits() {
        let catalog = Models {
            models: vec![model(PROVIDER_ID, Some(CLAMPED_INPUT), Some(CATALOG))],
        };

        let Ok(Change::To(restored)) = restore_context_limits(catalog, Cx::new()).await else {
            panic!("no rewrite");
        };

        assert_eq!(restored.models[0].limit, CATALOG);
    }

    #[tokio::test]
    async fn other_providers_unclamped_models_and_smaller_catalogs_are_kept() {
        let smaller = Limit {
            context: 400_000,
            ..CATALOG
        };
        let catalog = Models {
            models: vec![
                model("anthropic", Some(CLAMPED_INPUT), Some(CATALOG)),
                model(PROVIDER_ID, Some(300_000), Some(CATALOG)),
                model(PROVIDER_ID, Some(CLAMPED_INPUT), None),
                model(PROVIDER_ID, Some(CLAMPED_INPUT), Some(smaller)),
            ],
        };

        assert_eq!(
            restore_context_limits(catalog, Cx::new()).await.ok(),
            Some(Change::Keep)
        );
    }
}
