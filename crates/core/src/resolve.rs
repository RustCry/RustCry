//! Which file of the project another one means when it names what it uses.
//!
//! How each kind of file names things is data of the rule packs. The answer is
//! always a deduction from the names: nothing is run to check it.

use crate::path::RelPath;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// How files of some endings name what they use.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ResolveRule {
    /// Endings of the files the rule is for.
    pub extensions: Vec<String>,
    /// What separates the parts of a name, when it is not `/`.
    #[serde(default)]
    pub separator: Option<String>,
    /// Leading words that stand for the project itself.
    #[serde(default)]
    pub strip: Vec<String>,
    /// Where to look: `.` is the folder of the file, others are folders from
    /// the top, `""` being the top itself.
    pub roots: Vec<String>,
    /// Added to the name, in turn.
    pub endings: Vec<String>,
    /// Also take a file whose path ends like the name, wherever it is.
    #[serde(default)]
    pub suffix: bool,
    /// The last parts of a name may be things inside a file.
    #[serde(default)]
    pub drop_tail: bool,
    /// The name can stand for a folder and every such file directly in it.
    #[serde(default)]
    pub folder: bool,
    /// Settings files, by name, that say which folder a leading name stands
    /// for.
    #[serde(default)]
    pub names_in: Vec<String>,
}

/// What a name points at.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case", tag = "to")]
pub enum Target {
    /// One file of the project.
    File {
        /// That file.
        // Written as `target`: what holds it is flattened beside the `path`
        // of the file that names it.
        #[serde(rename = "target")]
        path: RelPath,
    },
    /// Every file of a folder of the project.
    Folder {
        /// Those files.
        paths: Vec<RelPath>,
    },
    /// More than one file fits, and none is chosen.
    Unclear {
        /// Those that fit.
        paths: Vec<RelPath>,
    },
    /// No file of the project fits: from outside, or not understood.
    Outside,
}

impl Target {
    /// The files it surely reaches.
    pub fn files(&self) -> &[RelPath] {
        match self {
            Self::File { path } => std::slice::from_ref(path),
            Self::Folder { paths } => paths,
            Self::Unclear { .. } | Self::Outside => &[],
        }
    }
}

/// The files of a project, ready to be looked up.
#[derive(Debug)]
pub struct Resolver<'a> {
    rules: &'a [ResolveRule],
    files: BTreeSet<Vec<u8>>,
    /// Files by their last name.
    named: BTreeMap<Vec<u8>, Vec<Vec<u8>>>,
    /// Leading names and the folders they stand for, by settings file.
    stands: Vec<Stands>,
}

#[derive(Debug)]
struct Stands {
    file: Vec<u8>,
    name: String,
    folder: Vec<u8>,
}

fn folder_of(path: &[u8]) -> &[u8] {
    match path.iter().rposition(|b| *b == b'/') {
        Some(at) => path.get(..at).unwrap_or_default(),
        None => b"",
    }
}

fn last(path: &[u8]) -> &[u8] {
    match path.iter().rposition(|b| *b == b'/') {
        Some(at) => path.get(at + 1..).unwrap_or_default(),
        None => path,
    }
}

/// `base` and `name` as one path, with `.` and `..` followed. Nothing when it
/// leaves the project.
fn join(base: &[u8], name: &str) -> Option<Vec<u8>> {
    let mut parts: Vec<&[u8]> = base
        .split(|b| *b == b'/')
        .filter(|p| !p.is_empty())
        .collect();
    for part in name.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part.as_bytes()),
        }
    }
    Some(parts.join(&b'/'))
}

impl<'a> Resolver<'a> {
    /// Takes the files of the project.
    pub fn new<'f>(rules: &'a [ResolveRule], files: impl Iterator<Item = &'f RelPath>) -> Self {
        let files: BTreeSet<Vec<u8>> = files.map(|f| f.as_bytes().to_vec()).collect();
        let mut named: BTreeMap<Vec<u8>, Vec<Vec<u8>>> = BTreeMap::new();
        for file in &files {
            named
                .entry(last(file).to_vec())
                .or_default()
                .push(file.clone());
        }
        Self {
            rules,
            files,
            named,
            stands: Vec::new(),
        }
    }

    /// Adds what a settings file says a leading name stands for: the folder
    /// `to`, counted from the folder of the file.
    pub fn stands_for(&mut self, file: &RelPath, name: &str, to: &str) {
        if let Some(folder) = join(folder_of(file.as_bytes()), to) {
            self.stands.push(Stands {
                file: last(file.as_bytes()).to_vec(),
                name: name.to_owned(),
                folder,
            });
        }
    }

    /// `written` with its leading name replaced by the folder it stands for.
    /// The longest name that fits wins.
    fn replaced(&self, rule: &ResolveRule, written: &str) -> Option<String> {
        let mut best: Option<(usize, String)> = None;
        for stands in &self.stands {
            if !rule.names_in.iter().any(|n| n.as_bytes() == stands.file) {
                continue;
            }
            let mut name = stands.name.clone();
            if let Some(separator) = rule.separator.as_deref().filter(|s| !s.is_empty()) {
                name = name.replace(separator, "/");
            }
            let name = name.trim_end_matches('/');
            let Some(rest) = written.strip_prefix(name) else {
                continue;
            };
            let fits = !name.is_empty() && (rest.is_empty() || rest.starts_with('/'));
            if fits && best.as_ref().is_none_or(|b| b.0 < name.len()) {
                let folder = std::str::from_utf8(&stands.folder).ok()?;
                let whole = format!("{folder}{rest}");
                best = Some((name.len(), whole.trim_start_matches('/').to_owned()));
            }
        }
        best.map(|b| b.1)
    }

    fn rule(&self, from: &RelPath) -> Option<&'a ResolveRule> {
        let name = last(from.as_bytes());
        let at = name.iter().rposition(|b| *b == b'.')?;
        let ending = name.get(at + 1..)?;
        self.rules.iter().find(|r| {
            r.extensions
                .iter()
                .any(|e| ending.eq_ignore_ascii_case(e.as_bytes()))
        })
    }

    /// What `name`, written in `from`, points at. Nothing when there is no rule
    /// for files like `from`: that is not the same as pointing outside.
    pub fn resolve(&self, from: &RelPath, name: &str) -> Option<Target> {
        let rule = self.rule(from)?;
        let here = folder_of(from.as_bytes());
        let mut name = name.trim();
        for word in &rule.strip {
            name = name.strip_prefix(word.as_str()).unwrap_or(name);
        }
        let mut relative = name.starts_with("./") || name.starts_with("../");
        let mut written = name.to_owned();
        // A name written as a path is left as it is.
        if let Some(separator) = rule.separator.as_deref().filter(|s| !s.is_empty())
            && !relative
        {
            // Leading separators go up from the folder of the file.
            let mut up = 0;
            while let Some(rest) = name.strip_prefix(separator) {
                name = rest;
                up += 1;
            }
            written = name.replace(separator, "/");
            if up > 0 {
                relative = true;
                written = "../".repeat(up - 1) + &written;
            }
        }
        let mut roots: Vec<&[u8]> = if relative {
            vec![here]
        } else {
            rule.roots
                .iter()
                .map(|r| if r == "." { here } else { r.as_bytes() })
                .collect()
        };
        if !relative && let Some(replaced) = self.replaced(rule, &written) {
            written = replaced;
            relative = true;
            roots = vec![b""];
        }
        loop {
            if let Some(found) = self.look(rule, &roots, relative, &written) {
                return Some(found);
            }
            // The last part may be something inside the file.
            match written.rsplit_once('/') {
                Some((shorter, _)) if rule.drop_tail => written = shorter.to_owned(),
                _ => return Some(Target::Outside),
            }
        }
    }

    fn look(
        &self,
        rule: &ResolveRule,
        roots: &[&[u8]],
        relative: bool,
        name: &str,
    ) -> Option<Target> {
        // Where a name stands for a folder, a file of the same name beside it
        // is not what is meant.
        if rule.folder {
            let found = self.in_folder(rule, name);
            if !found.is_empty() {
                return Some(Target::Folder { paths: found });
            }
        }
        // The first root and ending that name a file win, as such tools do.
        for root in roots {
            let base = join(root, name)?;
            for ending in &rule.endings {
                let mut candidate = base.clone();
                candidate.extend_from_slice(ending.as_bytes());
                if let Some(file) = self
                    .files
                    .get(candidate.strip_prefix(b"/").unwrap_or(&candidate))
                {
                    return Some(Target::File {
                        path: RelPath::from_bytes(file.clone()),
                    });
                }
            }
        }
        if rule.suffix && !relative {
            let mut found = BTreeSet::new();
            for ending in &rule.endings {
                let wanted = format!("{name}{ending}").into_bytes();
                for file in self.named.get(last(&wanted)).into_iter().flatten() {
                    let ends = file.len() > wanted.len()
                        && file.ends_with(&wanted)
                        && file.get(file.len() - wanted.len() - 1) == Some(&b'/');
                    if ends || *file == wanted {
                        found.insert(RelPath::from_bytes(file.clone()));
                    }
                }
            }
            let mut found: Vec<RelPath> = found.into_iter().collect();
            return match found.len() {
                0 => None,
                1 => found.pop().map(|path| Target::File { path }),
                _ => Some(Target::Unclear { paths: found }),
            };
        }
        None
    }

    /// The files of the kind directly in that folder.
    fn in_folder(&self, rule: &ResolveRule, name: &str) -> Vec<RelPath> {
        self.files
            .iter()
            .filter(|f| folder_of(f) == name.as_bytes())
            .filter(|f| {
                rule.extensions.iter().any(|e| {
                    f.ends_with(e.as_bytes())
                        && f.get(f.len().wrapping_sub(e.len() + 1)) == Some(&b'.')
                })
            })
            .map(|f| RelPath::from_bytes(f.clone()))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(extensions: &[&str], roots: &[&str], endings: &[&str]) -> ResolveRule {
        let own = |list: &[&str]| list.iter().map(|s| (*s).to_owned()).collect();
        ResolveRule {
            extensions: own(extensions),
            roots: own(roots),
            endings: own(endings),
            ..ResolveRule::default()
        }
    }

    #[test]
    fn a_package_is_its_folder_even_with_a_file_of_that_name_beside_it() {
        let mut folded = rule(&["go"], &[""], &[".go"]);
        folded.folder = true;
        let files: Vec<RelPath> = ["util.go", "util/a.go", "util/b.go"]
            .into_iter()
            .map(RelPath::from_bytes)
            .collect();
        let rules = [folded];
        let resolver = Resolver::new(&rules, files.iter());
        let target = resolver.resolve(&RelPath::from_bytes("main.go"), "util");
        assert_eq!(
            target,
            Some(Target::Folder {
                paths: files.iter().skip(1).cloned().collect()
            })
        );
    }

    #[test]
    fn a_name_points_at_one_file_several_or_outside() {
        let mut dotted = rule(&["py"], &[".", ""], &[".py", "/__init__.py"]);
        dotted.separator = Some(".".into());
        dotted.drop_tail = true;
        let mut suffixed = rule(&["java"], &[""], &[".java"]);
        suffixed.separator = Some(".".into());
        suffixed.suffix = true;
        let mut folded = rule(&["go"], &[""], &[".go"]);
        folded.folder = true;
        folded.names_in = vec!["go.mod".to_owned()];
        let rules = [
            rule(&["js"], &["."], &["", ".js", "/index.js"]),
            dotted,
            suffixed,
            folded,
        ];
        let files: Vec<RelPath> = [
            "web/a.js",
            "web/lib/index.js",
            "shop/core.py",
            "shop/__init__.py",
            "x/src/p/C.java",
            "y/src/p/C.java",
            "billing/one.go",
            "billing/two.go",
        ]
        .into_iter()
        .map(RelPath::from_bytes)
        .collect();
        let mut resolver = Resolver::new(&rules, files.iter());
        resolver.stands_for(&RelPath::from_bytes("go.mod"), "example.com/app", ".");
        let to = |from: &str, name: &str| resolver.resolve(&RelPath::from_bytes(from), name);
        let file = |path: &str| {
            Some(Target::File {
                path: RelPath::from_bytes(path),
            })
        };
        assert_eq!(to("web/a.js", "./lib"), file("web/lib/index.js"));
        assert_eq!(to("web/lib/index.js", "../a"), file("web/a.js"));
        assert_eq!(to("web/a.js", "express"), Some(Target::Outside));
        assert_eq!(to("web/a.js", "../../secret"), Some(Target::Outside));
        assert_eq!(to("main.py", "shop.core"), file("shop/core.py"));
        assert_eq!(to("shop/core.py", ".core"), file("shop/core.py"));
        assert_eq!(to("main.py", "shop"), file("shop/__init__.py"));
        // A module and, after `/`, something taken from it.
        assert_eq!(to("main.py", "shop/core"), file("shop/core.py"));
        assert_eq!(to("main.py", "shop/pay"), file("shop/__init__.py"));
        assert_eq!(to("shop/core.py", ".core/pay"), file("shop/core.py"));
        assert_eq!(to("shop/core.py", "."), file("shop/__init__.py"));
        assert_eq!(to("shop/core.py", "./core"), file("shop/core.py"));
        assert_eq!(to("shop/sub/deep.py", "../core"), file("shop/core.py"));
        assert!(matches!(to("M.java", "p.C"), Some(Target::Unclear { paths }) if paths.len() == 2));
        assert!(matches!(
            to("main.go", "example.com/app/billing"),
            Some(Target::Folder { paths }) if paths.len() == 2
        ));
        // A folder of the same name is not taken for something from outside.
        assert_eq!(
            to("main.go", "example.org/other/billing"),
            Some(Target::Outside)
        );
        // No rule for the kind of file: nothing is claimed.
        assert_eq!(to("a.zzz", "x"), None);
    }
}
