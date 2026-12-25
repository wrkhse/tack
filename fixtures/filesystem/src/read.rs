use serde::Deserialize;
use tack::{Content, Cx, Deny, Kind, ReadFiles, Schema};

/// The arguments of `read_text_file`.
#[derive(Deserialize, Schema)]
pub struct ReadTextFile {
    /// The file to read, inside a granted folder.
    path: tack::Path,
    /// Keep only the first this many lines.
    #[incur(min = 0)]
    head: Option<u64>,
    /// Keep only the last this many lines.
    #[incur(min = 0)]
    tail: Option<u64>,
}

/// Read a file as UTF-8 text; head or tail keep its first or last lines
#[tack::handler]
pub async fn read_text_file(args: ReadTextFile, _: Cx, files: ReadFiles) -> Result<Content, Deny> {
    let lines = match (args.head, args.tail) {
        (Some(_), Some(_)) => {
            return Err(Deny::Invalid {
                reason: "head and tail cannot both be given".to_owned(),
            });
        }
        (Some(head), None) => Lines::Head(count(head)),
        (None, Some(tail)) => Lines::Tail(count(tail)),
        (None, None) => Lines::All,
    };
    let text = files.read_to_string(&args.path).await?;

    Ok(Content::text(lines.keep(&text)))
}

/// Which lines of a file to return.
enum Lines {
    All,
    Head(usize),
    Tail(usize),
}

impl Lines {
    fn keep(&self, text: &str) -> String {
        match *self {
            Self::All => text.to_owned(),
            Self::Head(n) => text.lines().take(n).collect::<Vec<_>>().join("\n"),
            Self::Tail(n) => {
                let lines: Vec<_> = text.lines().collect();
                let skip = lines.len().saturating_sub(n);
                lines.into_iter().skip(skip).collect::<Vec<_>>().join("\n")
            }
        }
    }
}

fn count(lines: u64) -> usize {
    usize::try_from(lines).unwrap_or(usize::MAX)
}

/// The arguments of `list_directory`.
#[derive(Deserialize, Schema)]
pub struct ListDirectory {
    /// The folder to list, inside a granted folder.
    path: tack::Path,
}

/// List a folder: one [DIR] or [FILE] line per entry
#[tack::handler]
pub async fn list_directory(args: ListDirectory, _: Cx, files: ReadFiles) -> Result<Content, Deny> {
    let entries = files.list(&args.path).await?;
    let lines: Vec<_> = entries
        .iter()
        .map(|entry| match entry.kind {
            Kind::Dir => format!("[DIR] {}", entry.name),
            Kind::File | Kind::Other => format!("[FILE] {}", entry.name),
        })
        .collect();

    Ok(Content::text(lines.join("\n")))
}

#[cfg(test)]
mod tests {
    use super::Lines;

    #[test]
    fn head_and_tail_keep_the_first_and_last_lines() {
        let text = "a\nb\nc\n";

        assert_eq!(Lines::All.keep(text), text);
        assert_eq!(Lines::Head(2).keep(text), "a\nb");
        assert_eq!(Lines::Tail(2).keep(text), "b\nc");
        assert_eq!(Lines::Head(9).keep(text), "a\nb\nc");
        assert_eq!(Lines::Tail(9).keep(text), "a\nb\nc");
        assert_eq!(Lines::Tail(0).keep(text), "");
    }
}
