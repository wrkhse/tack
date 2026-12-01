//! The plugin SDK: the types and helpers a Luau plugin builds against.

use std::fmt;

pub const TACK_D_LUAU: &str = include_str!("../tack.d.luau");

/// The manifest need that opts a tool into the SDK module.
pub const SDK_NEED: &str = "sdk";

/// A `tack.needs` entry declared as a nested table; each export is a string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NestedNeed(pub String);

impl std::fmt::Display for NestedNeed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "tack.needs.{} is a nested table; each export is a string",
            self.0
        )
    }
}

impl std::error::Error for NestedNeed {}

/// Parse the need names exported by the `tack` global's `needs` table from the
/// contents of `tack.d.luau`. This file is the single authority.
///
/// # Errors
///
/// Returns [`NestedNeed`] naming the first entry whose value is a table.
pub fn exported_needs(content: &str) -> Result<Vec<String>, NestedNeed> {
    let mut names = Vec::new();
    let Some((_head, rest)) = content.split_once("declare tack") else {
        return Ok(names);
    };
    let Some((_h2, rest2)) = rest.split_once("needs:") else {
        return Ok(names);
    };
    let Some(brace_idx) = rest2.find('{') else {
        return Ok(names);
    };
    let Some(after) = rest2.get(brace_idx.saturating_add(1)..) else {
        return Ok(names);
    };
    let Some(end) = after.find('}') else {
        return Ok(names);
    };
    let Some(block) = after.get(..end) else {
        return Ok(names);
    };
    for segment in block.split(',') {
        let trimmed = segment.trim();
        if let Some((key_raw, value)) = trimmed.split_once(':') {
            let key = key_raw.trim();
            if !key.is_empty()
                && key.chars().all(|c| c.is_alphanumeric() || c == '_')
                && key
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_alphabetic() || c == '_')
            {
                if value.trim_start().starts_with('{') {
                    return Err(NestedNeed(key.to_string()));
                }
                names.push(key.to_string());
            }
        }
    }
    Ok(names)
}

/// The contract major this SDK emits declarations for.
pub const SDK_CONTRACT_MAJOR: u32 = 1;

/// The plugin declares a contract major this SDK does not support.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ContractError {
    WrongMajor { found: u32 },
}

impl fmt::Display for ContractError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WrongMajor { found } => write!(
                f,
                "contract_major_mismatch: found {found}, expected {SDK_CONTRACT_MAJOR}"
            ),
        }
    }
}

impl std::error::Error for ContractError {}

/// Accept `found` only when it matches this SDK's contract major.
///
/// # Errors
///
/// Returns `ContractError::WrongMajor` when `found` differs from this SDK's
/// contract major.
pub const fn check_contract_major(found: u32) -> Result<(), ContractError> {
    if found == SDK_CONTRACT_MAJOR {
        Ok(())
    } else {
        Err(ContractError::WrongMajor { found })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_current_contract_major_is_accepted() {
        assert_eq!(check_contract_major(1), Ok(()));
    }

    #[test]
    fn a_different_contract_major_is_refused_by_name() {
        let two = check_contract_major(2).expect_err("major 2 is refused");
        assert_eq!(two, ContractError::WrongMajor { found: 2 });
        assert_eq!(
            two.to_string(),
            "contract_major_mismatch: found 2, expected 1"
        );

        let zero = check_contract_major(0).expect_err("major 0 is refused");
        assert_eq!(zero, ContractError::WrongMajor { found: 0 });
        assert_eq!(
            zero.to_string(),
            "contract_major_mismatch: found 0, expected 1"
        );
    }

    #[test]
    fn exported_needs_parses_the_sdk_file() {
        assert_eq!(
            exported_needs(TACK_D_LUAU),
            Ok(vec![
                "sdk".to_owned(),
                "sandbox".to_owned(),
                "daemon".to_owned(),
                "opencode".to_owned()
            ])
        );
    }

    #[test]
    fn exported_needs_handles_crafted_content() {
        let content = "declare tack: {\n    needs: {\n        foo: string,\n        bar_baz: string,\n        : string,\n    },\n}";
        assert_eq!(
            exported_needs(content),
            Ok(vec!["foo".to_owned(), "bar_baz".to_owned()])
        );
    }

    #[test]
    fn exported_needs_returns_empty_without_declare_tack() {
        assert_eq!(
            exported_needs("needs: { sdk: string }"),
            Ok(Vec::<String>::new())
        );
    }

    #[test]
    fn exported_needs_rejects_digit_led_keys() {
        let content =
            "declare tack: {\n    needs: {\n        1foo: string,\n        ok: string,\n    },\n}";
        assert_eq!(exported_needs(content), Ok(vec!["ok".to_owned()]));
    }

    #[test]
    fn exported_needs_handles_multiple_keys_on_one_line() {
        let content = "declare tack: { needs: { a: string, b: string } }";
        assert_eq!(
            exported_needs(content),
            Ok(vec!["a".to_owned(), "b".to_owned()])
        );
    }

    #[test]
    fn exported_needs_refuses_a_nested_table_by_name() {
        let content =
            "declare tack: { needs: { sdk: string, http: { get: string }, daemon: string } }";
        assert_eq!(exported_needs(content), Err(NestedNeed("http".to_owned())));
    }

    #[test]
    fn nested_need_names_the_entry() {
        assert_eq!(
            NestedNeed("http".to_owned()).to_string(),
            "tack.needs.http is a nested table; each export is a string"
        );
    }
}
