//! Which tools there are, and downloading them.

use crate::{Channel, Engine, EngineError};
use rustcry_modules::{Explain, Folder, Module, ModuleError, Passport, Rejected, Source};
use rustcry_rooms::Podman;
use serde::Serialize;
use std::collections::BTreeMap;

/// One module, as a client sees it.
#[derive(Debug, Serialize)]
pub struct ModuleInfo {
    /// Short identifier.
    pub name: String,
    /// Version of the module file.
    pub version: u32,
    /// Whether it is the engine's or the person's.
    pub source: Source,
    /// What it lets the engine know.
    pub capability: String,
    /// The capability, for people.
    pub label: String,
    /// What a finished run covers.
    pub scope: String,
    /// Image of the tool.
    pub image: String,
    /// Who made the tool and what it may touch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub passport: Option<Passport>,
    /// Whether it can run without using the network.
    pub installed: bool,
    /// Whether that could not be told, because Podman did not answer.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub unknown: bool,
    /// When its downloaded data was fetched, in seconds since 1970.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data_date: Option<i64>,
}

/// Where the approved modules of the person are kept: a name and a digest on
/// each line. A module's name has no space in it.
const APPROVED: &str = "approved-modules";

/// What a person is asked to approve before a module of theirs is used.
#[derive(Debug, Serialize)]
pub struct ModuleRequest {
    /// Short identifier.
    pub name: String,
    /// Whether it would be used in place of a built-in one.
    pub replaces_built_in: bool,
    /// Image it runs in, and what it runs.
    pub image: String,
    /// What is run over a copy of the project, without network.
    pub args: Vec<String>,
    /// What is run once to download, with network and without the project.
    pub install: Option<(String, Vec<String>)>,
    /// Memory it may use, in MiB.
    pub memory_mib: u32,
    /// The file as it was shown: the approval holds only for it.
    pub digest: String,
}

impl Engine {
    fn approved(&self) -> BTreeMap<String, String> {
        std::fs::read_to_string(self.data.join(APPROVED))
            .unwrap_or_default()
            .lines()
            .filter_map(|line| line.split_once(' '))
            .map(|(name, digest)| (name.to_owned(), digest.to_owned()))
            .collect()
    }

    /// The module of the person's called `name`, as they are to judge it.
    pub fn module_request(&self, name: &str) -> Result<ModuleRequest, EngineError> {
        let own = rustcry_modules::load_dir(&self.data.join("modules"))?;
        let module = own
            .modules
            .into_iter()
            .find(|m| m.name == name)
            .ok_or_else(|| EngineError::UnknownModule(name.to_owned()))?;
        Ok(ModuleRequest {
            replaces_built_in: rustcry_modules::builtin()?
                .iter()
                .any(|m| m.name == module.name),
            image: module.tool.image,
            args: module.tool.args,
            install: module.install.map(|i| (i.image, i.args)),
            memory_mib: module.limits.memory_mib,
            digest: module.digest,
            name: module.name,
        })
    }

    /// Lets the module of the person's be used, as long as its file stays the
    /// one that was shown. Only a person at a terminal can do this.
    pub fn approve_module(
        &self,
        name: &str,
        digest: &str,
        channel: Channel,
    ) -> Result<(), EngineError> {
        if channel != Channel::Terminal {
            return Err(EngineError::ByThePerson);
        }
        if self.module_request(name)?.digest != digest {
            return Err(EngineError::ModuleChanged(name.to_owned()));
        }
        let mut approved = self.approved();
        approved.insert(name.to_owned(), digest.to_owned());
        let text: String = approved
            .iter()
            .map(|(name, digest)| format!("{name} {digest}\n"))
            .collect();
        let new = self.data.join(format!("{APPROVED}.new"));
        std::fs::write(&new, text)
            .and_then(|()| std::fs::rename(&new, self.data.join(APPROVED)))
            .map_err(|e| EngineError::DataDir(rustcry_store::StoreError::Io(e)))
    }

    /// The built-in modules and the user's. An approved module of the user
    /// replaces a built-in one of the same name; one that is not approved is
    /// not used, and the built-in one stays. None is ever taken from a project.
    /// What cannot be used comes with the reason.
    pub(crate) fn load_modules(&self) -> Result<Folder, EngineError> {
        let own = rustcry_modules::load_dir(&self.data.join("modules"))?;
        let mut modules = rustcry_modules::builtin()?;
        for name in own.rejected.iter().filter_map(|r| r.name.as_ref()) {
            modules.retain(|m| m.name != *name);
        }
        let approved = self.approved();
        let (mine, waiting): (Vec<_>, Vec<_>) = own
            .modules
            .into_iter()
            .partition(|m| approved.get(&m.name) == Some(&m.digest));
        for mut module in mine {
            let built_in = modules.len();
            modules.retain(|m| m.name != module.name);
            module.source = if modules.len() < built_in {
                Source::ReplacesBuiltIn
            } else {
                Source::Yours
            };
            modules.push(module);
        }
        // Again, over all of them: the person may have replaced the module
        // whose tool another uses.
        let mut rejected = own.rejected;
        rejected.extend(waiting.into_iter().map(|module| Rejected {
            error: ModuleError {
                message: format!(
                    "not approved, so it is not used; see it with: rustcry modules trust {}",
                    module.name
                ),
                origin: module.name.clone(),
            },
            name: Some(module.name),
        }));
        rejected.extend(rustcry_modules::link_tools(&mut modules));
        modules.sort_by(|a, b| a.name.cmp(&b.name));
        if self.tool_memory > 0 {
            for module in &mut modules {
                module.limits.memory_mib = self.tool_memory;
            }
        }
        Ok(Folder { modules, rejected })
    }

    /// What a module says in plain words about what it reports, when it does.
    pub fn explanation(&self, module: &str) -> Result<Option<Explain>, EngineError> {
        Ok(self
            .load_modules()?
            .modules
            .into_iter()
            .find(|m| m.name == module)
            .and_then(|m| m.explain))
    }

    /// The one module asked for by name.
    pub(crate) fn named(folder: Folder, name: &str) -> Result<Module, EngineError> {
        if let Some(module) = folder.modules.into_iter().find(|m| m.name == name) {
            return Ok(module);
        }
        let rejected = folder
            .rejected
            .into_iter()
            .find(|r| r.name.as_deref() == Some(name));
        Err(match rejected {
            Some(rejected) => EngineError::Modules(rejected.error),
            None => EngineError::UnknownModule(name.to_owned()),
        })
    }

    /// Why some module files of the person are not used.
    pub fn rejected_modules(&self) -> Result<Vec<String>, EngineError> {
        Ok(self
            .load_modules()?
            .rejected
            .iter()
            .map(|r| r.error.to_string())
            .collect())
    }

    fn describe(&self, module: Module, podman: Option<&Podman>) -> ModuleInfo {
        let installed = podman.map(|p| rustcry_modules::is_installed(p, &module, &self.data));
        ModuleInfo {
            installed: matches!(installed, Some(Ok(true))),
            unknown: matches!(installed, Some(Err(_))),
            data_date: rustcry_modules::data_date(&self.data, &module),
            name: module.name,
            version: module.version,
            source: module.source,
            capability: module.capability,
            label: module.label,
            scope: module.scope,
            image: module.tool.image,
            passport: module.passport,
        }
    }

    /// Whether the closed rooms of the tools can be made on this computer.
    #[must_use]
    pub fn rooms_ready(&self) -> bool {
        Podman::find().is_some_and(|podman| podman.require_rootless().is_ok())
    }

    /// Every module, and whether it is ready.
    pub fn modules(&self) -> Result<Vec<ModuleInfo>, EngineError> {
        let podman = Podman::find();
        let modules = self.load_modules()?.modules;
        Ok(modules
            .into_iter()
            .map(|m| self.describe(m, podman.as_ref()))
            .collect())
    }

    /// Downloads a module's image and data, with the network and without any
    /// project. `starting` is told once it is known that the module exists.
    pub fn install(&self, name: &str, starting: impl FnOnce()) -> Result<ModuleInfo, EngineError> {
        let module = Self::named(self.load_modules()?, name)?;
        let podman = Podman::find().ok_or(EngineError::NoContainerEngine)?;
        podman
            .require_rootless()
            .map_err(EngineError::ContainerEngine)?;
        if module.install.is_some() {
            starting();
        }
        rustcry_modules::install(&podman, &module, &self.data).map_err(EngineError::Download)?;
        Ok(self.describe(module, Some(&podman)))
    }
}
