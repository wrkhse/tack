use serde::Deserialize;
use tack::{Content, Cx, Deny, Schema};

/// The arguments of `write_file`.
#[derive(Deserialize, Schema)]
pub struct WriteFile {
    /// Where to write, inside a granted folder.
    path: tack::Path,
    /// The file's new content.
    content: String,
}

/// Create a file, or overwrite one
#[tack::handler]
pub async fn write_file(args: WriteFile, cx: Cx) -> Result<Content, Deny> {
    cx.fs().write(&args.path, &args.content).await?;

    Ok(Content::text(format!("wrote {}", args.path)))
}

/// The arguments of `create_directory`.
#[derive(Deserialize, Schema)]
pub struct CreateDirectory {
    /// The folder to create, inside a granted folder.
    path: tack::Path,
}

/// Create a folder and any missing parents
#[tack::handler]
pub async fn create_directory(args: CreateDirectory, cx: Cx) -> Result<Content, Deny> {
    cx.fs().create_dir(&args.path).await?;

    Ok(Content::text(format!(
        "Successfully created directory {}",
        args.path
    )))
}
