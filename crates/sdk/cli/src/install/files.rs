//! Writing and removing the one file a harness reads.

use std::fs;
use std::io;
use std::path::Path;

use super::{Row, failed};

/// Writes `text` to `path`, creating its folders.
pub fn write(path: &Path, text: &str) -> Result<Vec<Row>, incur::Error> {
    let write = || -> io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, text)
    };
    write().map_err(|error| failed(&format!("{}: {error}", path.display())))?;

    Ok(vec![Row::new("wrote", path)])
}

/// Removes `path`, then each empty folder from its parent up to `root`.
/// Anything else in those folders is kept, and so are they.
pub fn remove(path: &Path, root: &Path) -> Result<Vec<Row>, incur::Error> {
    let mut rows = Vec::new();
    match fs::remove_file(path) {
        Ok(()) => rows.push(Row::new("removed", path)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(failed(&format!("{}: {error}", path.display()))),
    }
    let folders = path
        .ancestors()
        .skip(1)
        .take_while(|folder| folder.starts_with(root));
    for folder in folders {
        if fs::remove_dir(folder).is_err() {
            break;
        }
        rows.push(Row::new("removed", folder));
    }

    Ok(rows)
}
