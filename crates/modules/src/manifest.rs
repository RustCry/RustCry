//! The module file.

use rustcry_core::{finding::Severity, text::hex};
use rustcry_rooms::is_pinned;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs, path::Path};

const BUILTIN: &[&str] = include!(concat!(env!("OUT_DIR"), "/builtin_modules.rs"));

/// Raised whenever the engine reads reports differently, so that earlier
/// results are no longer taken as current.
const READER_VERSION: u32 = 2;

/// Why a module file was rejected.
#[derive(Debug, thiserror::Error)]
#[error("invalid module {origin}: {message}")]
pub struct ModuleError {
    /// Where it came from.
    pub origin: String,
    /// What is wrong.
    pub message: String,
}

/// Names of coverage lines the engine writes itself.
const RESERVED: [&str; 5] = ["inventory", "autorun", "languages", "modules", "ai"];

/// The module files of a folder: those that can be used, and why the others
/// cannot. One bad file never keeps the rest from being used.
#[derive(Debug, Default)]
pub struct Folder {
    /// Modules that can be used.
    pub modules: Vec<Module>,
    /// What cannot.
    pub rejected: Vec<Rejected>,
}

/// Module files that are not used.
#[derive(Debug)]
pub struct Rejected {
    /// The name more than one file claims. None of them is used, nor anything
    /// else of that name: the engine does not choose between them.
    pub name: Option<String>,
    /// What is wrong.
    pub error: ModuleError,
}

/// The image and arguments of a tool.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Tool {
    /// Image pinned by digest.
    pub image: String,
    /// Arguments, passed without a shell. The project is at `/work`, the
    /// module's files at `/module` and downloaded data at `/data`.
    pub args: Vec<String>,
    /// Environment variables.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// Exit codes that mean the tool did its work. When `found_codes` is not
    /// empty they also mean that it found nothing.
    #[serde(default = "zero")]
    pub ok_codes: Vec<i32>,
    /// Exit codes that mean the tool did its work and found something. They are
    /// checked against the report.
    #[serde(default)]
    pub found_codes: Vec<i32>,
    /// What it writes to standard error, at the verbosity asked for, is always
    /// an error. For tools that end as usual after failing to look at part of
    /// the project.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub errors_on_stderr: bool,
    /// Words it writes to standard error when it passes a file over and ends
    /// as usual. A file named after `path=` is taken as not examined.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skips_said: Vec<String>,
    /// Size of `/tmp`.
    #[serde(default = "small_tmp")]
    pub tmp_mib: u32,
    /// Whether the tool runs programs from `/tmp`.
    #[serde(default)]
    pub tmp_exec: bool,
}

fn zero() -> Vec<i32> {
    vec![0]
}

fn small_tmp() -> u32 {
    64
}

/// Data a tool needs, downloaded once, with the network and without a project.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Install {
    /// Image that downloads, pinned by digest.
    pub image: String,
    /// Arguments. The data goes to `/data`.
    pub args: Vec<String>,
    /// Environment variables.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// Exit codes that mean success.
    #[serde(default = "zero")]
    pub ok_codes: Vec<i32>,
    /// Memory limit.
    pub memory_mib: u32,
    /// Time limit.
    pub timeout_seconds: u64,
}

/// How the project is prevented from steering the tool.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Input {
    /// Names of files the tool would obey.
    #[serde(default)]
    pub obeys: Vec<String>,
    /// Names of files the tool skips on its own, which a project could use to
    /// hide something.
    #[serde(default)]
    pub skips: Vec<String>,
    /// Comments the tool would obey.
    #[serde(default)]
    pub markers: Vec<String>,
    /// Largest file the tool looks at. Larger ones count as left out.
    #[serde(default)]
    pub max_file_mib: Option<u32>,
}

/// What the tool may use.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ModuleLimits {
    /// Memory limit.
    pub memory_mib: u32,
    /// Time limit.
    pub timeout_seconds: u64,
    /// Most processes and threads at once. A tool that starts a thread for
    /// each file needs more than usual.
    #[serde(default = "usual_processes", skip_serializing_if = "is_usual")]
    pub processes: u32,
}

/// Most processes a module may ask for.
pub(crate) const MOST_PROCESSES: u32 = 4096;
/// Most memory, temporary space and time a module may ask for. None of the
/// built-in ones needs half of any.
const MOST_MEMORY_MIB: u32 = 4096;
const MOST_TMP_MIB: u32 = 2048;
const MOST_SECONDS: u64 = 2 * 60 * 60;

fn usual_processes() -> u32 {
    256
}

// The shape `serde` asks for.
#[allow(clippy::trivially_copy_pass_by_ref)]
fn is_usual(processes: &u32) -> bool {
    *processes == usual_processes()
}

/// Who made the tool and what it may touch, so that a person can judge it.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Passport {
    /// Licence of the tool.
    pub license: String,
    /// Where it comes from.
    pub publisher: String,
    /// Exact version that the image holds.
    pub tool_version: String,
    /// What it reads while it runs.
    pub reads: String,
    /// Where the download step connects to. A run never has a network.
    #[serde(default)]
    pub downloads_from: Vec<String>,
    /// When this entry was last checked.
    pub checked: String,
}

/// Plain words about what a module reports, kept in parts.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Explain {
    /// What it is.
    pub what: String,
    /// Why it matters.
    pub why: String,
    /// How to fix it.
    pub fix: String,
    /// How to confirm that it is fixed.
    pub confirm: String,
}

/// Where a module came from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// It is part of the engine.
    #[default]
    BuiltIn,
    /// It is in the person's modules folder.
    Yours,
    /// It is the person's and stands in for one of the engine's.
    ReplacesBuiltIn,
}

/// What a module gives: flaws to look at, or facts about how a project is made.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Produces {
    /// Results of `check`.
    #[default]
    Findings,
    /// Facts read by `index`.
    Facts,
}

impl Produces {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// The module whose downloaded program another one uses.
#[derive(Clone, Debug)]
pub struct Owner {
    /// Its name.
    pub name: String,
    /// Its version.
    pub version: u32,
    /// The image its program runs in.
    pub image: String,
}

/// One external tool.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Module {
    /// Short identifier.
    pub name: String,
    /// Raised whenever the file changes what is downloaded or reported.
    pub version: u32,
    /// What it gives.
    #[serde(default, skip_serializing_if = "Produces::is_default")]
    pub produces: Produces,
    /// Another module whose download this one uses, instead of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uses_tool: Option<String>,
    /// That module, once found. The engine says it, never the file.
    #[serde(skip)]
    pub owner: Option<Owner>,
    /// Endings of the files a module that reads facts has rules for.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reads: Vec<String>,
    /// Where it came from. The engine says it, never the file.
    #[serde(skip)]
    pub source: Source,
    /// Machine architectures its program is for, such as `x86_64`. Empty means
    /// any that its images are built for.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub architectures: Vec<String>,
    /// What it lets the engine know, such as `secrets`.
    pub capability: String,
    /// The capability, for people.
    pub label: String,
    /// What a finished run covers, shown next to the result.
    pub scope: String,
    /// The tool can never cover the whole capability.
    #[serde(default)]
    pub partial: bool,
    /// Severity of its findings, when the tool's own level is not to be used.
    #[serde(default)]
    pub severity: Option<Severity>,
    /// Whether the tool's messages can be kept and shown.
    #[serde(default)]
    pub keep_messages: bool,
    /// Use the message as the title, when the tool's rule names say little.
    #[serde(default)]
    pub title_from_message: bool,
    /// The tool leaves `results` out when it found nothing. That is only
    /// accepted together with its own statement that it succeeded.
    #[serde(default)]
    pub omits_empty_results: bool,
    /// Results that name the same thing in the same file, between single
    /// quotes in their message, have one cause.
    #[serde(default)]
    pub cause_is_quoted_name: bool,
    /// Who made the tool and what it may touch.
    #[serde(default)]
    pub passport: Option<Passport>,
    /// Plain words about its results.
    #[serde(default)]
    pub explain: Option<Explain>,
    /// Image and arguments.
    pub tool: Tool,
    /// Data to download before the first run.
    #[serde(default)]
    pub install: Option<Install>,
    /// Protection against the project.
    #[serde(default)]
    pub input: Input,
    /// Resource limits.
    pub limits: ModuleLimits,
    /// Files made available at `/module`, by name.
    #[serde(default)]
    pub files: BTreeMap<String, String>,
    /// SHA-256 of the file it was read from, for a module of the person's: the
    /// approval is bound to it. Not part of the file.
    #[serde(skip)]
    pub digest: String,
}

impl Module {
    /// The volume that holds this module's data, if it needs any. Each data
    /// folder has its own: the lock that keeps data still while a tool reads it
    /// lives in that folder.
    pub fn volume(&self, data: &Path) -> Option<String> {
        let (name, version) = (self.data_name(), self.data_version());
        let data = fs::canonicalize(data).unwrap_or_else(|_| data.to_path_buf());
        let owner = hex(&Sha256::digest(data.as_os_str().as_encoded_bytes()));
        self.install.as_ref().map(|_| {
            format!(
                "rustcry-{}-{}-{}",
                name,
                version,
                owner.chars().take(8).collect::<String>()
            )
        })
    }

    /// The name its downloaded data is kept under.
    pub(crate) fn data_name(&self) -> &str {
        self.owner.as_ref().map_or(&self.name, |o| &o.name)
    }

    pub(crate) fn data_version(&self) -> u32 {
        self.owner.as_ref().map_or(self.version, |o| o.version)
    }

    /// The image the downloaded program is for.
    pub(crate) fn data_image(&self) -> &str {
        self.owner.as_ref().map_or(&self.tool.image, |o| &o.image)
    }

    /// Whether its program is for this machine.
    pub fn runs_here(&self) -> bool {
        self.architectures.is_empty()
            || self
                .architectures
                .iter()
                .any(|a| a == std::env::consts::ARCH)
    }

    /// Changes whenever anything that can change a result changes: what the
    /// module runs and reads, its rules, the downloaded data or how reports
    /// are read. What it says to people does not count.
    /// `data_stamp` identifies the downloaded data.
    pub fn fingerprint(&self, data_stamp: &str) -> String {
        let mut hasher = Sha256::new();
        // Serialising a module cannot fail: its maps have text keys.
        let mut what = serde_json::to_value(self).unwrap_or_default();
        if let Some(fields) = what.as_object_mut() {
            // Words for people and how results are grouped when they are read
            // change nothing a tool reports.
            for words in [
                "label",
                "scope",
                "passport",
                "explain",
                "cause_is_quoted_name",
            ] {
                fields.remove(words);
            }
        }
        hasher.update(serde_json::to_vec(&what).unwrap_or_default());
        hasher.update(READER_VERSION.to_le_bytes());
        hasher.update(data_stamp);
        hex(&hasher.finalize())
    }

    /// Reads and checks one module file.
    pub fn parse(origin: &str, source: &str) -> Result<Self, ModuleError> {
        let fail = |message: String| ModuleError {
            origin: origin.to_owned(),
            message,
        };
        let module: Self = toml::from_str(source).map_err(|e| {
            fail(rustcry_core::text::toml_place(
                source,
                e.span(),
                e.message(),
            ))
        })?;
        let plain = |name: &str| {
            !name.is_empty()
                && !name.starts_with('.')
                && name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
        };
        if !plain(&module.name) || module.name == "ai" {
            return Err(fail(
                "the name may only hold letters, digits, '-', '_' and '.'".into(),
            ));
        }
        if !plain(&module.capability) || RESERVED.contains(&module.capability.as_str()) {
            return Err(fail(
                "the capability is a short name, other than those of the engine".into(),
            ));
        }
        if !is_pinned(&module.tool.image)
            || module
                .install
                .as_ref()
                .is_some_and(|i| !is_pinned(&i.image))
        {
            return Err(fail("the image must be pinned by digest".into()));
        }
        // Zero means no limit to the programs that run the rooms.
        let fits = |memory: u32, seconds: u64| {
            (1..=MOST_MEMORY_MIB).contains(&memory) && (1..=MOST_SECONDS).contains(&seconds)
        };
        if !fits(module.limits.memory_mib, module.limits.timeout_seconds)
            || module.tool.tmp_mib > MOST_TMP_MIB
            || module
                .install
                .as_ref()
                .is_some_and(|i| !fits(i.memory_mib, i.timeout_seconds))
        {
            return Err(fail(format!(
                "a module may ask for at most {MOST_MEMORY_MIB} MiB of memory, {MOST_TMP_MIB} MiB \
                 of temporary space and {MOST_SECONDS} seconds"
            )));
        }
        if module.title_from_message && !module.keep_messages {
            return Err(fail(
                "the title can only come from messages that are kept".into(),
            ));
        }
        if module
            .tool
            .found_codes
            .iter()
            .any(|c| module.tool.ok_codes.contains(c))
        {
            return Err(fail(
                "a code cannot mean both found and nothing found".into(),
            ));
        }
        if module.uses_tool.is_some() && module.install.is_some() {
            return Err(fail(
                "a module that uses another's tool downloads nothing of its own".into(),
            ));
        }
        // The name is not repeated: it is text from the file, whatever it holds.
        if !module.files.keys().all(|name| plain(name)) {
            return Err(fail("a name in [files] is not a plain file name".into()));
        }
        Ok(module)
    }
}

/// Gives each module that uses another's tool that module's download. One that
/// names a module that is not there, or that has nothing to download, is not
/// used.
pub fn link_tools(modules: &mut Vec<Module>) -> Vec<Rejected> {
    let providers: BTreeMap<String, (u32, String, Install)> = modules
        .iter()
        .filter_map(|m| {
            let install = m.install.clone().filter(|_| m.uses_tool.is_none())?;
            Some((m.name.clone(), (m.version, m.tool.image.clone(), install)))
        })
        .collect();
    let mut rejected = Vec::new();
    modules.retain_mut(|module| {
        let Some(name) = module.uses_tool.clone() else {
            return true;
        };
        let Some((version, image, install)) = providers.get(&name) else {
            rejected.push(Rejected {
                name: Some(module.name.clone()),
                error: ModuleError {
                    origin: module.name.clone(),
                    message: "it uses the tool of a module that downloads none".into(),
                },
            });
            return false;
        };
        module.install = Some(install.clone());
        module.owner = Some(Owner {
            name,
            version: *version,
            image: image.clone(),
        });
        true
    });
    rejected
}

/// The modules shipped with the engine.
pub fn builtin() -> Result<Vec<Module>, ModuleError> {
    let mut modules = BUILTIN
        .iter()
        .map(|source| Module::parse("built-in", source))
        .collect::<Result<Vec<_>, _>>()?;
    match link_tools(&mut modules).pop() {
        Some(rejected) => Err(rejected.error),
        None => Ok(modules),
    }
}

/// The text of a module file. No true one comes near the limit.
fn read_bounded(file: &Path) -> std::io::Result<String> {
    use std::io::Read as _;
    const MOST: u64 = 1 << 20;
    let mut text = String::new();
    fs::File::open(file)?
        .take(MOST + 1)
        .read_to_string(&mut text)?;
    if text.len() as u64 > MOST {
        return Err(std::io::Error::other("too large for a module file"));
    }
    Ok(text)
}

/// Every `<dir>/*/module.toml`. A missing folder holds none.
pub fn load_dir(dir: &Path) -> Result<Folder, ModuleError> {
    let fail = |origin: &Path, message: String| ModuleError {
        origin: origin.display().to_string(),
        message,
    };
    let files = rustcry_intake::rules::files_in_folders(dir, "module.toml")
        .map_err(|e| fail(dir, e.to_string()))?;
    let mut folder = Folder::default();
    let mut by_name: BTreeMap<String, Vec<(String, Module)>> = BTreeMap::new();
    for file in &files {
        let origin = file.display().to_string();
        let parsed = read_bounded(file)
            .map_err(|e| fail(file, e.to_string()))
            .and_then(|source| {
                let mut module = Module::parse(&origin, &source)?;
                module.digest = hex(&Sha256::digest(source.as_bytes()));
                Ok(module)
            });
        match parsed {
            Ok(module) => by_name
                .entry(module.name.clone())
                .or_default()
                .push((origin, module)),
            Err(error) => folder.rejected.push(Rejected { name: None, error }),
        }
    }
    for (name, mut claiming) in by_name {
        if claiming.len() > 1 {
            let origins: Vec<&str> = claiming.iter().map(|(o, _)| o.as_str()).collect();
            let error = ModuleError {
                origin: origins.join(" and "),
                message: format!("each is called {name}, so none of them is used"),
            };
            folder.rejected.push(Rejected {
                name: Some(name),
                error,
            });
        } else {
            folder
                .modules
                .extend(claiming.pop().map(|(_, module)| module));
        }
    }
    Ok(folder)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_outsized_module_file_is_refused_unread() {
        let dir = tempfile::tempdir().unwrap();
        let module = dir.path().join("large");
        fs::create_dir(&module).unwrap();
        fs::write(module.join("module.toml"), "#".repeat(2 << 20)).unwrap();
        let folder = load_dir(dir.path()).unwrap();
        assert!(folder.modules.is_empty(), "{:?}", folder.modules);
        let said = format!("{:?}", folder.rejected);
        assert!(said.contains("too large"), "{said}");
    }

    #[test]
    fn words_for_people_do_not_make_results_old() {
        let gitleaks = builtin()
            .unwrap()
            .into_iter()
            .find(|m| m.name == "gitleaks")
            .unwrap();
        let before = gitleaks.fingerprint("1");
        let mut said = gitleaks.clone();
        said.label = "Other words".into();
        said.scope = "other words".into();
        said.passport = None;
        said.explain = None;
        assert_eq!(said.fingerprint("1"), before);
        let mut rules = gitleaks.clone();
        rules.files.insert("rules.toml".into(), "other".into());
        let mut arguments = gitleaks.clone();
        arguments.tool.args.push("--more".into());
        for changed in [
            rules.fingerprint("1"),
            arguments.fingerprint("1"),
            gitleaks.fingerprint("2"),
        ] {
            assert_ne!(changed, before);
        }
    }

    #[test]
    fn a_module_that_uses_anothers_tool_shares_its_download_or_is_not_used() {
        let mut modules = builtin().unwrap();
        let data = Path::new("/made-up");
        let of = |modules: &[Module], name: &str| {
            modules.iter().find(|m| m.name == name).cloned().unwrap()
        };
        let (reader, owner) = (of(&modules, "structure"), of(&modules, "opengrep"));
        assert_eq!(reader.produces, Produces::Facts);
        assert_eq!(reader.volume(data), owner.volume(data));
        assert!(reader.volume(data).is_some());

        modules.retain(|m| m.name != "opengrep");
        let rejected = link_tools(&mut modules);
        assert_eq!(rejected.len(), 1);
        assert_eq!(rejected[0].name.as_deref(), Some("structure"));
        assert!(modules.iter().all(|m| m.name != "structure"));
    }
}
