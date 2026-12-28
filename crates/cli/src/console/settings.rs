//! What a person chose about the console: kept in their configuration folder.

use serde::{Deserialize, Serialize};
use std::{
    ffi::OsString,
    fs,
    io::Write as _,
    path::{Path, PathBuf},
};

/// Largest settings file that is read.
const MAX_BYTES: u64 = 64 * 1024;

/// The language the console speaks. Commands are the same in both.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Lang {
    #[default]
    En,
    Pt,
}

impl Lang {
    /// The text for this language.
    pub fn pick<'a>(self, en: &'a str, pt: &'a str) -> &'a str {
        match self {
            Self::En => en,
            Self::Pt => pt,
        }
    }

    /// The one the system is set to, when it is one of these.
    fn of_system(value: &str) -> Self {
        if value.starts_with("pt") {
            Self::Pt
        } else {
            Self::En
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ColourChoice {
    /// What the terminal says it can show.
    #[default]
    Auto,
    /// The sixteen colours of the terminal.
    Basic,
    None,
}

/// Where the tabs are and how the chosen one is marked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Bar {
    /// One line at the top.
    #[default]
    Line,
    /// Two lines at the top, the chosen one underlined.
    Underline,
    /// One line at the bottom.
    Bottom,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub language: Lang,
    pub colours: ColourChoice,
    /// The drawn name on the first screen.
    pub logo: bool,
    /// Only plain characters, for terminals and fonts that lack the others.
    pub ascii: bool,
    /// The wheel scrolls. Selecting text then needs Shift.
    pub mouse: bool,
    pub tabs: Bar,
    /// The name is drawn across on opening, and a mark moves while work runs.
    pub animations: bool,
    /// The keys that work here, in the last line.
    pub hints: bool,
    /// The program of the AI: `codex`, another account of it such as
    /// `codex2`, or `claude`.
    pub ai_program: String,
}

impl Default for Settings {
    fn default() -> Self {
        let set = |name| std::env::var(name).ok().filter(|v| !v.is_empty());
        let system = set("LC_ALL")
            .or_else(|| set("LC_MESSAGES"))
            .or_else(|| set("LANG"))
            .unwrap_or_default();
        Self {
            language: Lang::of_system(&system),
            colours: ColourChoice::Auto,
            logo: true,
            ascii: false,
            mouse: true,
            tabs: Bar::Line,
            animations: true,
            hints: true,
            ai_program: "codex".to_owned(),
        }
    }
}

/// The programs of the AI that can be chosen: `codex` and, when `path` holds
/// them, the programs of the other AIs and other accounts of one, such as
/// `codex2`.
pub fn ai_programs(path: Option<OsString>) -> Vec<String> {
    let mut found = vec!["codex".to_owned()];
    let folders = path.iter().flat_map(std::env::split_paths);
    for folder in folders.filter(|folder| folder.is_absolute()) {
        let Ok(entries) = fs::read_dir(folder) else {
            continue;
        };
        for name in entries.filter_map(|entry| entry.ok()?.file_name().into_string().ok()) {
            // Each AI by the name of its program, or that followed by a number.
            let ours = rustcry_agent::ADAPTERS.iter().any(|adapter| {
                name.strip_prefix(adapter.program)
                    .is_some_and(|number| number.chars().all(|c| c.is_ascii_digit()))
            });
            if ours && !found.contains(&name) {
                found.push(name);
            }
        }
    }
    found.sort();
    found
}

/// Where the settings are kept, from `XDG_CONFIG_HOME` or the home folder.
pub fn place(config: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    let absolute = |value: Option<OsString>| value.map(PathBuf::from).filter(|p| p.is_absolute());
    absolute(config)
        .or_else(|| absolute(home).map(|home| home.join(".config")))
        .map(|dir| dir.join("rustcry").join("config.toml"))
}

impl Settings {
    /// What the file says, and why it could not be used when it could not. A
    /// missing file is no problem.
    pub fn load(file: Option<&Path>) -> (Self, Option<String>) {
        let Some(file) = file else {
            return (Self::default(), None);
        };
        let text = match fs::metadata(file) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (Self::default(), None),
            Err(e) => Err(e.to_string()),
            Ok(meta) if !meta.is_file() || meta.len() > MAX_BYTES => {
                Err("it is not a small file".to_owned())
            }
            Ok(_) => fs::read_to_string(file).map_err(|e| e.to_string()),
        };
        match text.and_then(|text| toml::from_str(&text).map_err(|e| e.message().to_owned())) {
            Ok(settings) => (settings, None),
            Err(why) => (
                Self::default(),
                Some(format!(
                    "The settings in {} cannot be used ({why}).",
                    file.display()
                )),
            ),
        }
    }

    /// Writes them, whole or not at all.
    pub fn save(&self, file: &Path) -> std::io::Result<()> {
        let text = toml::to_string(self).map_err(std::io::Error::other)?;
        if let Some(dir) = file.parent() {
            fs::create_dir_all(dir)?;
        }
        let new = file.with_extension("toml.new");
        let mut out = fs::File::create(&new)?;
        out.write_all(text.as_bytes())?;
        out.sync_all()?;
        fs::rename(new, file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_saved_is_read_back() {
        let folder = tempfile::tempdir().unwrap();
        let file = place(Some(folder.path().into()), None).unwrap();
        assert_eq!(Settings::load(Some(&file)).1, None);
        let chosen = Settings {
            language: Lang::Pt,
            tabs: Bar::Bottom,
            mouse: false,
            ..Settings::default()
        };
        chosen.save(&file).unwrap();
        assert_eq!(Settings::load(Some(&file)), (chosen, None));
        fs::write(&file, "language = 7").unwrap();
        let (settings, why) = Settings::load(Some(&file));
        assert_eq!(settings, Settings::default());
        assert!(why.unwrap().contains("cannot be used"));
    }

    #[test]
    fn other_accounts_of_the_ai_are_found_by_name() {
        let folder = tempfile::tempdir().unwrap();
        for name in ["codex2", "codex", "codex-helper", "codexa", "other"] {
            fs::write(folder.path().join(name), "").unwrap();
        }
        let path = std::env::join_paths([folder.path(), Path::new("relative")]).unwrap();
        assert_eq!(ai_programs(Some(path)), ["codex", "codex2"]);
        assert_eq!(ai_programs(None), ["codex"]);
    }

    #[test]
    fn the_file_is_under_the_configuration_folder() {
        let at = |c: Option<&str>, h: Option<&str>| {
            place(c.map(Into::into), h.map(Into::into)).map(|p| p.display().to_string())
        };
        assert_eq!(
            at(Some("/c"), Some("/h")).unwrap(),
            "/c/rustcry/config.toml"
        );
        assert_eq!(
            at(None, Some("/h")).unwrap(),
            "/h/.config/rustcry/config.toml"
        );
        // A relative folder would put the file in the analysed project.
        assert_eq!(at(Some("here"), None), None);
        assert_eq!(Lang::of_system("pt_PT.UTF-8"), Lang::Pt);
        assert_eq!(Lang::of_system("C"), Lang::En);
    }
}
