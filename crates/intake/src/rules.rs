//! Rule packs: what the engine knows about technologies, as data.

use globset::{Glob, GlobBuilder, GlobMatcher, GlobSet, GlobSetBuilder};
use rustcry_core::{report::Trigger, resolve::ResolveRule, text::hex};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

/// The packs shipped with the engine.
const BUILTIN: &[&str] = include!(concat!(env!("OUT_DIR"), "/builtin_packs.rs"));

/// Why a pack was rejected.
#[derive(Debug, thiserror::Error)]
pub enum RuleError {
    /// The file is not a valid pack.
    #[error("invalid pack {name}: {message}")]
    Invalid {
        /// Pack or file name.
        name: String,
        /// What is wrong.
        message: String,
    },
    /// The pack file could not be read.
    #[error("cannot read {name}: {source}")]
    Read {
        /// File name.
        name: String,
        /// The system error.
        source: std::io::Error,
    },
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PackFile {
    name: String,
    version: u32,
    #[serde(default)]
    language: Vec<Language>,
    #[serde(default)]
    zone: Vec<ZoneFile>,
    #[serde(default)]
    autorun: Vec<AutoRunFile>,
    #[serde(default)]
    part: Vec<PartFile>,
    #[serde(default)]
    manifest: Vec<ManifestFile>,
    #[serde(default)]
    resolve: Vec<ResolveRule>,
}

/// Files that declare parts, starting points or things used, and where.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ManifestFile {
    files: Vec<String>,
    format: Format,
    /// Fields, sections or line beginnings, as the format reads them.
    #[serde(default)]
    service: Vec<String>,
    #[serde(default)]
    entry: Vec<String>,
    #[serde(default)]
    dependency: Vec<String>,
    /// Where the names the code is known by are, with their folders.
    #[serde(default)]
    name: Vec<String>,
    /// Lines that open and close a list of things used, one to a line.
    #[serde(default)]
    block: Option<(String, String)>,
}

#[derive(Debug)]
pub(crate) struct ManifestRule {
    pub files: GlobSet,
    pub format: Format,
    pub service: Vec<String>,
    pub entry: Vec<String>,
    pub dependency: Vec<String>,
    pub name: Vec<String>,
    pub block: Option<(String, String)>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PartFile {
    kind: String,
    label: String,
    files: Vec<String>,
}

#[derive(Debug)]
pub(crate) struct PartRule {
    pub kind: String,
    pub label: String,
    pub files: GlobSet,
}

/// How a language is recognised. A guess from names, never a proof.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Language {
    /// Name shown to people.
    pub name: String,
    /// File extensions, without the dot.
    #[serde(default)]
    pub extensions: Vec<String>,
    /// Exact file names.
    #[serde(default)]
    pub filenames: Vec<String>,
    /// Program names that appear in a `#!` line.
    #[serde(default)]
    pub interpreters: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ZoneFile {
    name: String,
    globs: Vec<String>,
    #[serde(default)]
    content: ZoneContent,
}

/// What to do with files of a zone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ZoneContent {
    /// Read and fingerprint them.
    #[default]
    Read,
    /// Only list them.
    List,
}

/// Format of a file checked by an auto-run rule.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    /// The presence of the file is enough.
    Exists,
    /// JSON, with comments and trailing commas allowed.
    Json,
    /// TOML.
    Toml,
    /// The configuration format of git.
    GitConfig,
    /// Indented text where the names sit under a top-level `section:`.
    Sections,
    /// Text read line by line, by how each line begins.
    Lines,
}

/// Keeps a selected node only if one of its values matches.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Condition {
    /// Dotted key inside the selected node.
    pub key: String,
    /// Text the value must equal.
    pub equals: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AutoRunFile {
    id: String,
    title: String,
    trigger: Trigger,
    files: Vec<String>,
    format: Format,
    #[serde(default)]
    select: Vec<String>,
    #[serde(default)]
    when: Option<Condition>,
    #[serde(default)]
    command: Vec<String>,
    #[serde(default)]
    exclude_suffix: Option<String>,
    #[serde(default)]
    requires_sibling: Option<String>,
    #[serde(default)]
    everywhere: bool,
}

/// A compiled auto-run rule.
#[derive(Debug)]
pub(crate) struct AutoRunRule {
    pub id: String,
    pub title: String,
    pub trigger: Trigger,
    pub files: GlobSet,
    pub format: Format,
    pub select: Vec<String>,
    pub when: Option<Condition>,
    pub command: Vec<String>,
    pub exclude_suffix: Option<String>,
    pub requires_sibling: Option<String>,
    pub everywhere: bool,
}

#[derive(Debug)]
pub(crate) struct Zone {
    pub name: String,
    pub content: ZoneContent,
    matcher: Vec<GlobMatcher>,
}

impl Zone {
    pub fn matches(&self, path: &Path) -> bool {
        self.matcher.iter().any(|m| m.is_match(path))
    }
}

/// All packs, compiled and ready to use.
#[derive(Debug, Default)]
pub struct RuleSet {
    /// Name and version of each pack, in load order.
    pub packs: Vec<(String, u32)>,
    pub(crate) languages: Vec<Language>,
    pub(crate) zones: Vec<Zone>,
    pub(crate) autorun: Vec<AutoRunRule>,
    pub(crate) parts: Vec<PartRule>,
    pub(crate) manifests: Vec<ManifestRule>,
    pub(crate) resolve: Vec<ResolveRule>,
    /// Running fingerprint of every pack added.
    digest: Sha256,
    /// Folder names that auto-run rules look into.
    pub(crate) sensitive_dirs: BTreeSet<String>,
    /// Deeper folders that they look into, such as `.git/hooks`.
    pub(crate) sensitive_places: Vec<GlobMatcher>,
}

impl RuleSet {
    /// The packs shipped with the engine.
    pub fn builtin() -> Result<Self, RuleError> {
        let mut rules = Self::default();
        for source in BUILTIN {
            rules.add("built-in", source)?;
        }
        Ok(rules)
    }

    /// Adds every `<dir>/*/pack.toml`. A missing folder adds nothing.
    pub fn add_dir(&mut self, dir: &Path) -> Result<(), RuleError> {
        let files = files_in_folders(dir, "pack.toml").map_err(|source| RuleError::Read {
            name: dir.display().to_string(),
            source,
        })?;
        for file in files {
            let name = file.display().to_string();
            let source = fs::read_to_string(&file).map_err(|source| RuleError::Read {
                name: name.clone(),
                source,
            })?;
            self.add(&name, &source)?;
        }
        Ok(())
    }

    /// Fingerprint of the rules in use, which changes with any edit of a pack.
    pub fn fingerprint(&self) -> String {
        hex(&self.digest.clone().finalize())
    }

    /// Adds one pack from its text.
    pub fn add(&mut self, origin: &str, source: &str) -> Result<(), RuleError> {
        let invalid = |message: String| RuleError::Invalid {
            name: origin.to_owned(),
            message,
        };
        let pack: PackFile = toml::from_str(source).map_err(|e| {
            invalid(rustcry_core::text::toml_place(
                source,
                e.span(),
                e.message(),
            ))
        })?;
        for zone in pack.zone {
            let matcher = zone
                .globs
                .iter()
                .map(|g| glob(g).map(|g| g.compile_matcher()))
                .collect::<Result<_, _>>()
                .map_err(|e| invalid(e.to_string()))?;
            self.zones.push(Zone {
                name: zone.name,
                content: zone.content,
                matcher,
            });
        }
        for rule in pack.autorun {
            let mut set = GlobSetBuilder::new();
            for pattern in &rule.files {
                set.add(glob(pattern).map_err(|e| invalid(e.to_string()))?);
                let relative = pattern.strip_prefix("**/").unwrap_or(pattern);
                // Only the first folder: deeper names are too common to flag alone.
                if let Some((first, _)) = relative.split_once('/')
                    && !first.contains(['*', '?', '[', '{'])
                {
                    self.sensitive_dirs.insert(first.to_owned());
                }
                let mut folders: Vec<&str> = relative.split('/').collect();
                folders.pop();
                for deep in 2..=folders.len() {
                    let Some(part) = folders.get(..deep) else {
                        continue;
                    };
                    if part.last() != Some(&"**") {
                        let place = glob(&format!("**/{}", part.join("/")))
                            .map_err(|e| invalid(e.to_string()))?;
                        self.sensitive_places.push(place.compile_matcher());
                    }
                }
            }
            self.autorun.push(AutoRunRule {
                id: rule.id,
                title: rule.title,
                trigger: rule.trigger,
                files: set.build().map_err(|e| invalid(e.to_string()))?,
                format: rule.format,
                select: rule.select,
                when: rule.when,
                command: rule.command,
                exclude_suffix: rule.exclude_suffix,
                requires_sibling: rule.requires_sibling,
                everywhere: rule.everywhere,
            });
        }
        for part in pack.part {
            let mut set = GlobSetBuilder::new();
            for pattern in &part.files {
                set.add(glob(pattern).map_err(|e| invalid(e.to_string()))?);
            }
            let files = set.build().map_err(|e| invalid(e.to_string()))?;
            self.parts.push(PartRule {
                kind: part.kind,
                label: part.label,
                files,
            });
        }
        for manifest in pack.manifest {
            let mut set = GlobSetBuilder::new();
            for pattern in &manifest.files {
                set.add(glob(pattern).map_err(|e| invalid(e.to_string()))?);
            }
            self.manifests.push(ManifestRule {
                files: set.build().map_err(|e| invalid(e.to_string()))?,
                format: manifest.format,
                service: manifest.service,
                entry: manifest.entry,
                dependency: manifest.dependency,
                name: manifest.name,
                block: manifest.block,
            });
        }
        self.resolve.extend(pack.resolve);
        self.languages.extend(pack.language);
        self.packs.push((pack.name, pack.version));
        self.digest.update(source.as_bytes());
        self.digest.update([0]);
        Ok(())
    }
}

fn glob(pattern: &str) -> Result<Glob, globset::Error> {
    GlobBuilder::new(pattern).literal_separator(true).build()
}
/// Every `<dir>/*/<name>`, sorted. A missing `dir` holds none; anything that
/// cannot be looked at is an error, never silently left out.
pub fn files_in_folders(dir: &Path, name: &str) -> std::io::Result<Vec<PathBuf>> {
    use std::io::ErrorKind;
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut files = Vec::new();
    for entry in entries {
        let file = entry?.path().join(name);
        match fs::metadata(&file) {
            Ok(meta) if meta.is_file() => files.push(file),
            Ok(_) => {}
            // A folder without it, or something that is not a folder.
            Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {}
            Err(e) => return Err(e),
        }
    }
    files.sort();
    Ok(files)
}
