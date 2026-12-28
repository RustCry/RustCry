//! Reading how a project is made, on invented sources whose content is known:
//! what is caught, what is missed and what is reported without being there.

#![allow(clippy::unwrap_used)] // test helpers

use rustcry_engine::{Engine, Fact};
use rustcry_store::Memory;
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};
use tempfile::TempDir;

/// Each file and everything it states: `kind name line`.
const FILES: &[(&str, &str, &[&str])] = &[
    (
        "a.py",
        "import os\nfrom billing.core import charge\n\ndef plain(a, b):\n    return a + b\n\nasync def later():\n    return 1\n\n@route(\"/x\")\ndef routed():\n    return \"def fake(): }\"\n\nclass Store:\n    def save(self, item,\n             force=False):\n        def inner():\n            return item\n        return inner()\n",
        &[
            "import os 1",
            "import billing.core 2",
            "import billing.core/charge 2",
            "function plain 4",
            "function later 7",
            "function routed 10",
            "class Store 14",
            "function save 15",
            "function inner 17",
        ],
    ),
    (
        "b.js",
        "import { charge } from \"./billing\";\nconst fs = require(\"fs\");\n\nfunction plain(a, b) {\n  return a + b;\n}\n\nexport async function later() {\n  return \"function fake() {\";\n}\n\nconst arrow = (x) => {\n  return x;\n};\n\nconst short = (x) => x + 1;\n\nclass Store {\n  save(item) {\n    return item;\n  }\n}\n",
        &[
            "import ./billing 1",
            "import fs 2",
            "function plain 4",
            "function later 8",
            "function arrow 12",
            "function short 16",
            "class Store 18",
            "function save 19",
        ],
    ),
    (
        "c.ts",
        "import type { Item } from \"./item\";\n\nexport function typed<T>(a: T): T {\n  return a;\n}\n\ninterface Shape {\n  size: number;\n}\n\nexport class Store {\n  private save(item: Item): void {\n    console.log(item);\n  }\n}\n",
        &[
            "import ./item 1",
            "function typed 3",
            "type Shape 7",
            "class Store 11",
            "function save 12",
        ],
    ),
    (
        "d.go",
        "package main\n\nimport (\n\t\"fmt\"\n\t\"example.com/billing\"\n)\n\nfunc plain(a, b int) int {\n\treturn a + b\n}\n\ntype Store struct {\n\tname string\n}\n\nfunc (s *Store) Save(item string) error {\n\tfmt.Println(\"func fake() {\")\n\treturn nil\n}\n",
        &[
            "import fmt 4",
            "import example.com/billing 5",
            "function plain 8",
            "type Store 12",
            "function Save 16",
        ],
    ),
    (
        "e.rs",
        "use std::fs;\nuse crate::billing::charge;\nmod billing;\n\npub fn plain(a: u8, b: u8) -> u8 {\n    a + b\n}\n\nstruct Store {\n    size: u8,\n}\n\ntrait Shape {\n    fn area(&self) -> u8;\n}\n\nimpl Store {\n    pub fn save(&self) {}\n}\n",
        &[
            "import std::fs 1",
            "import crate::billing::charge 2",
            "import billing 3",
            "function plain 5",
            "type Store 9",
            "type Shape 13",
            "function save 18",
        ],
    ),
    (
        "F.java",
        "import java.util.List;\n\npublic class F {\n    public static int plain(int a, int b) {\n        return a + b;\n    }\n\n    @Override\n    public String toString() {\n        return \"void fake() {\";\n    }\n}\n",
        &[
            "import java.util.List 1",
            "class F 3",
            "function plain 4",
            "function toString 8",
        ],
    ),
    (
        "g.php",
        "<?php\nuse App\\Billing\\Charge;\nrequire_once \"helpers.php\";\n\nfunction plain($a, $b) {\n    return $a + $b;\n}\n\nclass Store {\n    public function save($item) {\n        return \"function fake() {\";\n    }\n}\n",
        &[
            "import App\\Billing\\Charge 2",
            "import helpers.php 3",
            "function plain 5",
            "class Store 9",
            "function save 10",
        ],
    ),
    (
        "h.rb",
        "require \"json\"\nrequire_relative \"billing\"\n\ndef plain(a, b)\n  a + b\nend\n\nclass Store\n  def save(item)\n    item\n  end\nend\n",
        &[
            "import json 1",
            "import billing 2",
            "function plain 4",
            "class Store 8",
            "function save 9",
        ],
    ),
    (
        "i.c",
        "#include <stdio.h>\n#include \"plain.h\"\nint plain(int a, int b) {\n    return a + b;\n}\n",
        &["import plain.h 2", "function plain 3"],
    ),
];

fn data_dir() -> PathBuf {
    Path::new(env!("CARGO_TARGET_TMPDIR")).join("modules-data")
}

fn engine() -> Engine {
    let engine = Engine::new(data_dir(), Vec::new());
    if !engine
        .modules()
        .unwrap()
        .iter()
        .any(|m| m.name == "structure" && m.installed)
    {
        engine
            .install("structure", || eprintln!("downloading"))
            .unwrap();
    }
    engine
}

fn facts(root: &Path) -> Vec<Fact> {
    Memory::open(&data_dir(), &fs::canonicalize(root).unwrap())
        .unwrap()
        .facts("structure")
        .unwrap()
}

fn said(facts: &[Fact], file: &str) -> BTreeSet<String> {
    facts
        .iter()
        .filter(|f| f.path.as_bytes() == file.as_bytes())
        .map(|f| format!("{} {} {}", f.kind.as_str(), f.name, f.line))
        .collect()
}

#[test]
#[ignore = "needs Podman; the first run downloads the tool"]
fn what_a_project_defines_and_uses_is_read_and_read_again_only_when_it_changes() {
    let engine = engine();
    let project = TempDir::new().unwrap();
    let root = project.path();
    for (name, content, _) in FILES {
        fs::write(root.join(name), content).unwrap();
    }
    fs::write(root.join("notes.txt"), "def not_code(): pass\n").unwrap();

    let first = engine.index(root).unwrap();
    let reader = first.readers.first().unwrap();
    assert!(reader.failed.is_none(), "{reader:?}");
    assert_eq!(reader.read, FILES.len() as u64, "{reader:?}");
    assert!(first.changes.is_empty());
    assert_eq!(first.without_rules, 1);

    let known = facts(root);
    let mut wrong = Vec::new();
    for (name, _, expected) in FILES {
        let expected: BTreeSet<String> = expected.iter().map(|s| (*s).to_owned()).collect();
        let found = said(&known, name);
        wrong.extend(
            expected
                .difference(&found)
                .map(|m| format!("{name}: missed {m}")),
        );
        wrong.extend(
            found
                .difference(&expected)
                .map(|m| format!("{name}: extra {m}")),
        );
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));

    // Nothing changed: no file is read again.
    let again = engine.index(root).unwrap();
    let reader = again.readers.first().unwrap();
    assert_eq!(
        (reader.read, reader.kept),
        (0, FILES.len() as u64),
        "{reader:?}"
    );

    // One function changes, one is added, a file goes and one cannot be parsed.
    fs::write(
        root.join("i.c"),
        "int plain(int a, int b) {\n    return a - b;\n}\n\nint more(void) {\n    return 1;\n}\n",
    )
    .unwrap();
    fs::remove_file(root.join("h.rb")).unwrap();
    fs::write(
        root.join("broken.py"),
        "def fine():\n    return 1\n\ndef cut(a,\n",
    )
    .unwrap();
    let after = engine.index(root).unwrap();
    let reader = after.readers.first().unwrap();
    assert_eq!(reader.read, 2, "{reader:?}");
    assert_eq!(reader.partly, 1, "{reader:?}");
    let changes: BTreeSet<String> = after
        .changes
        .iter()
        .map(|c| format!("{} {} {}", c.what, c.kind.as_str(), c.name))
        .collect();
    for expected in [
        "changed function plain",
        "added function more",
        "removed function save",
        "removed class Store",
    ] {
        assert!(changes.contains(expected), "{expected}: {changes:?}");
    }
    let known = facts(root);
    assert!(said(&known, "h.rb").is_empty());
    assert!(said(&known, "broken.py").contains("function fine 1"));

    // Read only in part, and not changed: the two are not the same thing. A
    // file turned into a link is not read any more: what is known of it is old.
    let fine = || engine.impact(root, "fine").unwrap().known;
    let now = fine();
    assert_eq!((now.partly, now.changed_since), (1, 0), "{now:?}");
    fs::remove_file(root.join("broken.py")).unwrap();
    std::os::unix::fs::symlink("i.c", root.join("broken.py")).unwrap();
    let now = fine();
    assert_eq!(now.changed_since, 1, "{now:?}");

    // Grown too large to read: not looked at, which is not the same as gone.
    let large = fs::File::options()
        .write(true)
        .open(root.join("i.c"))
        .unwrap();
    large.set_len(40 << 20).unwrap();
    let after = engine.index(root).unwrap();
    assert!(
        !after.changes.iter().any(|c| c.path.as_bytes() == b"i.c"),
        "{:?}",
        after.changes
    );
    assert!(said(&facts(root), "i.c").contains("function more 5"));
}

/// A file, what it holds, and the other files of the project that use it.
const LINKS: &[(&str, &str, &[&str])] = &[
    // Taking a module of a package also runs what the package starts with.
    ("py/pkg/__init__.py", "", &["py/main.py", "py/pkg/a.py"]),
    (
        "py/pkg/core.py",
        "def pay():\n    return 1\n",
        &["py/pkg/a.py", "py/pkg/sub/b.py", "py/main.py"],
    ),
    ("py/pkg/util.py", "x = 1\n", &["py/pkg/a.py"]),
    ("py/pkg/top.py", "x = 1\n", &["py/pkg/sub/b.py"]),
    (
        "py/pkg/a.py",
        "from .core import pay\nfrom . import util\nimport os\n",
        &[],
    ),
    (
        "py/pkg/sub/b.py",
        "from .. import top\nfrom ..core import pay\n",
        &[],
    ),
    ("py/main.py", "from pkg import core\n", &[]),
    (
        "js/lib/fmt.js",
        "module.exports = 1;\n",
        &["js/index.js", "js/lib/all.js"],
    ),
    (
        "js/lib/all.js",
        "export * from \"./fmt\";\n",
        &["js/index.js"],
    ),
    (
        "js/index.js",
        "const f = require(\"./lib/fmt\");\nimport \"./lib/all\";\nimport x from \"express\";\n",
        &[],
    ),
    ("go/go.mod", "module example.com/app\n", &[]),
    (
        "php/composer.json",
        "{\"autoload\":{\"psr-4\":{\"App\\\\\":\"src/\"}}}\n",
        &[],
    ),
    (
        "go/billing/pay.go",
        "package billing\n\nfunc Pay() {}\n",
        &["go/main.go"],
    ),
    (
        "go/main.go",
        "package main\n\nimport \"example.com/app/billing\"\n\nfunc main() {}\n",
        &[],
    ),
    ("rs/src/money.rs", "pub fn tax() {}\n", &["rs/src/main.rs"]),
    (
        "rs/src/main.rs",
        "mod money;\nuse crate::money::tax;\nfn main() {}\n",
        &[],
    ),
    (
        "java/src/p/Item.java",
        "package p;\npublic class Item {}\n",
        &["java/src/Main.java"],
    ),
    (
        "java/src/Main.java",
        "import p.Item;\nimport java.util.List;\nclass Main {}\n",
        &[],
    ),
    (
        "php/src/Billing/Charge.php",
        "<?php\nclass Charge {}\n",
        &["php/index.php"],
    ),
    (
        "php/helpers.php",
        "<?php\nfunction h() {}\n",
        &["php/index.php"],
    ),
    (
        "php/index.php",
        "<?php\nuse App\\Billing\\Charge;\nrequire_once \"helpers.php\";\n",
        &[],
    ),
    ("rb/lib/billing.rb", "def charge\nend\n", &["rb/app.rb"]),
    (
        "rb/app.rb",
        "require_relative \"lib/billing\"\nrequire \"json\"\n",
        &[],
    ),
    ("c/util.h", "int util(void);\n", &["c/main.c"]),
    (
        "c/main.c",
        "#include <stdio.h>\n#include \"util.h\"\nint main(void) {\n    return 0;\n}\n",
        &[],
    ),
];

#[test]
#[ignore = "needs Podman; the first run downloads the tool"]
fn what_a_file_uses_is_followed_back_to_who_uses_it() {
    let engine = engine();
    let project = TempDir::new().unwrap();
    let root = project.path();
    for (name, content, _) in LINKS {
        let path = root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }
    let indexed = engine.index(root).unwrap();
    assert!(
        indexed.readers.first().unwrap().failed.is_none(),
        "{indexed:?}"
    );

    let mut wrong = Vec::new();
    for (name, _, expected) in LINKS {
        let found: BTreeSet<String> = engine
            .impact(root, name)
            .unwrap()
            .affected
            .iter()
            .filter(|a| a.distance == 1)
            .map(|u| u.path.display())
            .collect();
        let expected: BTreeSet<String> = expected.iter().map(|s| (*s).to_owned()).collect();
        wrong.extend(
            expected
                .difference(&found)
                .map(|m| format!("{name}: missed {m}")),
        );
        wrong.extend(
            found
                .difference(&expected)
                .map(|m| format!("{name}: extra {m}")),
        );
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
