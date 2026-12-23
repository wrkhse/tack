use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tack_core::SecretName;

use crate::sink::{Sink, SinkError, expanded, file};

/// The most bytes read from `telemetry.toml`.
const MAX_BYTES: u64 = 64 * 1024;

/// The sinks a user names, as `telemetry.toml` keeps them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Choice {
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    file: BTreeSet<PathBuf>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    sqlite: BTreeSet<PathBuf>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    axiom: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    d1: BTreeSet<String>,
    /// By URL.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    otlp: BTreeMap<String, Collector>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Collector {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    secret: Option<SecretName>,
}

/// The sinks one `telemetry` command names, as the user typed them.
#[derive(Clone, Debug, Default)]
pub struct Named {
    pub file: Vec<String>,
    pub sqlite: Vec<String>,
    pub otlp: Vec<String>,
    /// The secret that holds the token of each collector in `otlp`.
    pub secret: Option<String>,
    /// Axiom datasets.
    pub axiom: Vec<String>,
    /// Cloudflare D1 databases, each `<account id>/<database id>`.
    pub d1: Vec<String>,
}

impl Choice {
    /// The sinks `named`.
    ///
    /// # Errors
    ///
    /// `sink_path` for a path that is neither absolute nor under `~/`,
    /// `sink_url` for what is no collector's URL, `sink_dataset` for what is no
    /// Axiom dataset, `sink_database` for what is no D1 database, `grant_secret` for what is no secret's name,
    /// `invalid_args` for a secret with no collector, and `sink_unavailable`
    /// for a kind this plugin was built without.
    pub fn of(named: Named) -> Result<Self, SinkError> {
        if named.secret.is_some() && named.otlp.is_empty() {
            return Err(SinkError::new("invalid_args", "--secret goes with --otlp"));
        }
        let secret = named
            .secret
            .map(SecretName::new)
            .transpose()
            .map_err(|_| SinkError::new("grant_secret", "not a secret's name"))?;
        let paths = |paths: &[String]| {
            paths
                .iter()
                .map(|path| expanded(Path::new(path)))
                .collect::<Result<_, _>>()
        };
        let choice = Self {
            file: paths(&named.file)?,
            sqlite: paths(&named.sqlite)?,
            axiom: named.axiom.into_iter().collect(),
            d1: named.d1.into_iter().collect(),
            otlp: named
                .otlp
                .into_iter()
                .map(|url| {
                    let secret = secret.clone();
                    (url, Collector { secret })
                })
                .collect(),
        };
        choice.available()?;
        #[cfg(feature = "d1")]
        for database in &choice.d1 {
            crate::d1::endpoint(database)?;
        }
        #[cfg(feature = "otlp")]
        {
            for (url, collector) in &choice.otlp {
                crate::otlp::endpoint(url, collector.secret.is_some())?;
            }
            for name in &choice.axiom {
                crate::otlp::dataset(name)?;
            }
        }
        Ok(choice)
    }

    /// Refuses a kind of sink whose Cargo feature is off.
    fn available(&self) -> Result<(), SinkError> {
        for (kind, built, unused) in [
            ("d1", cfg!(feature = "d1"), self.d1.is_empty()),
            ("sqlite", cfg!(feature = "sqlite"), self.sqlite.is_empty()),
            (
                "otlp",
                cfg!(feature = "otlp"),
                self.otlp.is_empty() && self.axiom.is_empty(),
            ),
        ] {
            if !built && !unused {
                return Err(SinkError::new(
                    "sink_unavailable",
                    format!("the plugin was built without tack's {kind} feature"),
                ));
            }
        }
        Ok(())
    }

    /// Whether it names no sink.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.file.is_empty()
            && self.sqlite.is_empty()
            && self.axiom.is_empty()
            && self.d1.is_empty()
            && self.otlp.is_empty()
    }

    fn sinks(&self) -> Vec<Arc<dyn Sink>> {
        let mut sinks: Vec<Box<dyn Sink>> = Vec::new();
        sinks.extend(self.file.iter().map(file));
        #[cfg(feature = "sqlite")]
        sinks.extend(self.sqlite.iter().map(crate::sqlite::sqlite));
        #[cfg(feature = "d1")]
        sinks.extend(self.d1.iter().map(crate::d1::d1));
        #[cfg(feature = "otlp")]
        {
            sinks.extend(self.axiom.iter().map(crate::otlp::axiom));
            sinks.extend(self.otlp.iter().map(|(url, collector)| {
                collector.secret.clone().map_or_else(
                    || crate::otlp::otlp(url),
                    |secret| crate::otlp::otlp_with(url, secret),
                )
            }));
        }
        sinks.into_iter().map(Arc::from).collect()
    }
}

/// Where a plugin's spans go beside its log: the sinks its definition names,
/// or in their place the user's, in `telemetry.toml`.
#[derive(Clone)]
pub struct Sinks {
    own: Vec<Arc<dyn Sink>>,
    folder: PathBuf,
}

/// Who chose the sinks in use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum By {
    Plugin,
    User,
}

impl Sinks {
    /// `own`, the plugin's sinks, until the user chooses others in `folder`,
    /// the plugin's config folder.
    #[must_use]
    pub fn new(own: Vec<Box<dyn Sink>>, folder: PathBuf) -> Self {
        Self {
            own: own.into_iter().map(Arc::from).collect(),
            folder,
        }
    }

    /// The sinks in use now, and who chose them.
    ///
    /// # Errors
    ///
    /// `telemetry_io` or `telemetry_parse` when `telemetry.toml` exists and
    /// cannot be used, and `sink_unavailable` when it names a kind this plugin
    /// was built without.
    pub fn chosen(&self) -> Result<(By, Vec<Arc<dyn Sink>>), SinkError> {
        Ok(self.load()?.map_or_else(
            || (By::Plugin, self.own.clone()),
            |choice| (By::User, choice.sinks()),
        ))
    }

    /// Adds `more` to the user's sinks. The first addition replaces the
    /// plugin's sinks; adding nothing leaves only the log.
    ///
    /// # Errors
    ///
    /// Those of `chosen`, and `telemetry_io` when the choice cannot be kept.
    pub fn add(&self, more: Choice) -> Result<(), SinkError> {
        let mut choice = self.load()?.unwrap_or_default();
        choice.file.extend(more.file);
        choice.sqlite.extend(more.sqlite);
        choice.axiom.extend(more.axiom);
        choice.d1.extend(more.d1);
        choice.otlp.extend(more.otlp);
        self.save(&choice)
    }

    /// Takes `gone` from the user's sinks.
    ///
    /// # Errors
    ///
    /// `sink_not_chosen` for one the user did not choose, and those of `add`.
    pub fn take(&self, gone: &Choice) -> Result<(), SinkError> {
        let mut choice = self.load()?.unwrap_or_default();
        for path in &gone.file {
            taken(choice.file.remove(path), "file", &path.display())?;
        }
        for path in &gone.sqlite {
            taken(choice.sqlite.remove(path), "sqlite", &path.display())?;
        }
        for name in &gone.axiom {
            taken(choice.axiom.remove(name), "axiom", name)?;
        }
        for database in &gone.d1 {
            taken(choice.d1.remove(database), "d1", database)?;
        }
        for url in gone.otlp.keys() {
            taken(choice.otlp.remove(url).is_some(), "otlp", url)?;
        }
        self.save(&choice)
    }

    /// Leaves only the log, whatever the plugin and the user chose before.
    ///
    /// # Errors
    ///
    /// `telemetry_io` when the choice cannot be kept.
    pub fn off(&self) -> Result<(), SinkError> {
        self.save(&Choice::default())
    }

    /// Forgets the user's choice, so the plugin's own applies.
    ///
    /// # Errors
    ///
    /// `telemetry_io` when the choice cannot be removed.
    pub fn reset(&self) -> Result<(), SinkError> {
        match fs::remove_file(self.path()) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(self.io(&error)),
            _ => Ok(()),
        }
    }

    fn path(&self) -> PathBuf {
        self.folder.join("telemetry.toml")
    }

    fn io(&self, error: &io::Error) -> SinkError {
        SinkError::new(
            "telemetry_io",
            format!("{}: {error}", self.path().display()),
        )
    }

    /// The user's choice, when there is one.
    fn load(&self) -> Result<Option<Choice>, SinkError> {
        let text = match read(&self.path()) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(self.io(&error)),
        };
        let choice: Choice = toml::from_str(&text).map_err(|error| {
            SinkError::new(
                "telemetry_parse",
                format!("{}: {}", self.path().display(), error.message()),
            )
        })?;
        choice.available()?;
        Ok(Some(choice))
    }

    // Written beside the file and renamed over it, so a reader never sees a
    // part.
    fn save(&self, choice: &Choice) -> Result<(), SinkError> {
        let text =
            toml::to_string(choice).map_err(|error| SinkError::new("telemetry_parse", error))?;
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.folder)
            .and_then(|()| replace(&self.path(), text.as_bytes()))
            .map_err(|error| self.io(&error))
    }
}

fn taken(chosen: bool, kind: &str, sink: &dyn fmt::Display) -> Result<(), SinkError> {
    if chosen {
        Ok(())
    } else {
        Err(SinkError::new("sink_not_chosen", format!("{kind} {sink}")))
    }
}

/// Replaces the file at `path` with `bytes` in one step.
pub fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let staged = path.with_extension("new");
    let _ = fs::remove_file(&staged);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&staged)?;
    file.write_all(bytes)?;
    fs::rename(&staged, path)
}

fn read(path: &Path) -> io::Result<String> {
    if !fs::metadata(path)?.is_file() {
        return Err(io::Error::other("not a file"));
    }
    let mut text = String::new();
    fs::File::open(path)?
        .take(MAX_BYTES)
        .read_to_string(&mut text)?;
    Ok(text)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{By, Choice, Named, Sinks};
    use crate::file;
    use crate::testing::Scratch;

    fn names(sinks: &Sinks) -> (By, Vec<String>) {
        let (by, sinks) = sinks.chosen().expect("a choice");
        (by, sinks.iter().map(|sink| sink.name()).collect())
    }

    fn choice(paths: &[&str]) -> Choice {
        let named = Named {
            file: paths.iter().map(|path| (*path).to_owned()).collect(),
            ..Named::default()
        };
        Choice::of(named).expect("absolute paths")
    }

    #[test]
    fn the_user_s_choice_replaces_the_plugin_s_until_it_is_reset() {
        let scratch = Scratch::new("choice");
        let sinks = Sinks::new(vec![file("/own")], scratch.0.clone());
        let own = (By::Plugin, vec!["file /own".to_owned()]);
        let user = |names: &[&str]| {
            let names = names.iter().map(|name| (*name).to_owned()).collect();
            (By::User, names)
        };

        assert_eq!(names(&sinks), own);
        sinks.add(choice(&["/a", "/b"])).expect("add");
        assert_eq!(names(&sinks), user(&["file /a", "file /b"]));
        sinks.take(&choice(&["/a"])).expect("take");
        assert_eq!(names(&sinks), user(&["file /b"]));
        assert_eq!(
            sinks.take(&choice(&["/own"])).map_err(|error| error.code()),
            Err("sink_not_chosen")
        );
        sinks.off().expect("off");
        assert_eq!(names(&sinks), user(&[]));
        sinks.reset().expect("reset");
        sinks.reset().expect("nothing to reset");
        assert_eq!(names(&sinks), own);
    }

    #[test]
    fn a_kind_of_sink_is_chosen_only_when_built_in() {
        let scratch = Scratch::new("kinds");
        let sinks = Sinks::new(Vec::new(), scratch.0.clone());
        let sqlite = Named {
            sqlite: vec!["/a.db".to_owned()],
            ..Named::default()
        };
        let otlp = Named {
            otlp: vec!["https://a.b".to_owned()],
            secret: Some("grafana".to_owned()),
            ..Named::default()
        };
        let axiom = Named {
            axiom: vec!["traces".to_owned()],
            ..Named::default()
        };

        let d1 = Named {
            d1: vec![format!("{}/{}", "a".repeat(32), "b".repeat(36))],
            ..Named::default()
        };

        for (built, named) in [
            (cfg!(feature = "d1"), d1),
            (cfg!(feature = "sqlite"), sqlite),
            (cfg!(feature = "otlp"), otlp),
            (cfg!(feature = "otlp"), axiom),
        ] {
            match Choice::of(named) {
                Ok(choice) => {
                    assert!(built);
                    sinks.add(choice.clone()).expect("add");
                    assert_eq!(names(&sinks).1.len(), 1);
                    sinks.take(&choice).expect("take");
                    assert_eq!(names(&sinks).1.len(), 0);
                }
                Err(error) => assert_eq!((built, error.code()), (false, "sink_unavailable")),
            }
        }
    }

    #[cfg(feature = "otlp")]
    #[test]
    fn a_collector_named_again_takes_the_new_secret() {
        let scratch = Scratch::new("secret");
        let sinks = Sinks::new(Vec::new(), scratch.0.clone());
        let add = |secret: Option<&str>| {
            let named = Named {
                otlp: vec!["https://a.b".to_owned()],
                secret: secret.map(str::to_owned),
                ..Named::default()
            };
            sinks.add(Choice::of(named)?)?;
            let (_, chosen) = sinks.chosen()?;
            assert_eq!(chosen.len(), 1);
            Ok(chosen.iter().find_map(|sink| sink.secret()))
        };

        assert_eq!(add(None), Ok(None));
        assert_eq!(
            add(Some("grafana")),
            Ok(Some(tack_core::secret!("grafana")))
        );
        // Someone may paste the token in place of the secret's name.
        let refused: crate::SinkError = add(Some("glc_Token==")).expect_err("no name");
        assert_eq!(refused.code(), "grant_secret");
        assert!(!refused.to_string().contains("glc_"));
    }

    #[test]
    fn a_choice_that_cannot_be_used_is_refused_by_name() {
        let scratch = Scratch::new("refused");
        let sinks = Sinks::new(Vec::new(), scratch.0.clone());
        let code = || sinks.chosen().map(|_| ()).map_err(|error| error.code());
        let path = scratch.0.join("telemetry.toml");

        fs::create_dir_all(&path).expect("a folder in its place");
        assert_eq!(code(), Err("telemetry_io"));
        fs::remove_dir(&path).expect("gone");
        fs::write(&path, "files = []").expect("a misspelt key");
        assert_eq!(code(), Err("telemetry_parse"));
        assert_eq!(
            Choice::of(Named {
                file: vec!["traces.jsonl".to_owned()],
                ..Named::default()
            })
            .map_err(|error| error.code()),
            Err("sink_path")
        );
        assert_eq!(
            Choice::of(Named {
                secret: Some("axiom".to_owned()),
                ..Named::default()
            })
            .map_err(|error| error.code()),
            Err("invalid_args")
        );
    }
}
