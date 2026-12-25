//! What the `daemon` extension's command runs tasks through.

use std::sync::Arc;

use tack_core::{Grants, Isolation, Need};
use tack_plugin::{Failure, Host, Task};
use tack_plugin_grants::GrantsFile;

use crate::worker;

/// Each task's name and needs, by its place.
type Needed = Arc<[(&'static str, Vec<Need>)]>;

/// A host that runs `tasks`, each in a worker confined to the part of the
/// grants its needs name. The grants are read again at each start, so what
/// the user changed applies to the next one.
pub fn host(
    plugin: &'static str,
    tasks: &[Task],
    file: GrantsFile,
    isolation: Arc<dyn Isolation>,
) -> Host {
    let needed: Needed = tasks
        .iter()
        .map(|task| (task.name(), task.required().to_vec()))
        .collect();
    let names: Vec<_> = tasks.iter().map(Task::name).collect();
    let checked = (file.clone(), Arc::clone(&needed));

    Host::new(
        names,
        move || {
            let (file, needed) = &checked;
            (0..needed.len()).try_for_each(|place| granted(plugin, needed, place, file).map(drop))
        },
        move |place, stop| {
            let granted = granted(plugin, &needed, place, &file);
            let isolation = Arc::clone(&isolation);
            Box::pin(async move { worker::work(&*isolation, &granted?, place, &stop).await })
        },
    )
}

/// The grants the task at `place` runs with.
fn granted(
    plugin: &str,
    needed: &Needed,
    place: usize,
    file: &GrantsFile,
) -> Result<Grants, Failure> {
    let (name, needs) = needed
        .get(place)
        .ok_or_else(|| Failure::new("unknown_task", place))?;
    let grants = file
        .load()
        .map_err(|error| Failure::named(error.code().to_owned(), error.to_string()))?;
    let missing: Vec<_> = needs
        .iter()
        .filter(|need| !grants.allows(&[**need]))
        .map(|need| format!("{need:?}"))
        .collect();
    if missing.is_empty() {
        return Ok(grants.narrowed(needs));
    }

    Err(Failure::new(
        "not_granted",
        format!(
            "task {name} needs {}: see `{plugin} grant --help`",
            missing.join(", ")
        ),
    ))
}
