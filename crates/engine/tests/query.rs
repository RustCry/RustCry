//! What a change reaches, worked out from facts written straight into memory, so no
//! tool is needed: what is tried here is how the answers are put together.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)] // test helpers

use rustcry_core::{
    fact::{Fact, FactKind, FileFacts},
    path::RelPath,
    text::hex,
};
use rustcry_engine::{Certainty, Channel, Engine, Impact, Kind, NewNote};
use rustcry_store::Memory;
use sha2::{Digest, Sha256};
use std::{fs, path::Path};
use tempfile::TempDir;

/// A fact: kind, name, first and last line.
type Written<'a> = (FactKind, &'a str, u32, u32);

struct Setup {
    data: TempDir,
    project: TempDir,
}

impl Setup {
    fn write(&self, name: &str, content: &str) {
        let path = self.project.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    fn engine(&self) -> Engine {
        Engine::new(self.data.path().to_path_buf(), Vec::new())
    }

    /// Remembers facts for the files as they are now, as a module would.
    fn remember(&self, files: &[(&str, &[Written])]) {
        let module = rustcry_modules::builtin()
            .unwrap()
            .into_iter()
            .find(|m| m.produces == rustcry_modules::Produces::Facts)
            .unwrap();
        let rules = rustcry_modules::fingerprint(self.data.path(), &module);
        let read: Vec<FileFacts> = files
            .iter()
            .map(|(name, facts)| {
                let path = RelPath::from_bytes(*name);
                FileFacts {
                    sha256: hex(&Sha256::digest(
                        fs::read(self.project.path().join(name)).unwrap(),
                    )),
                    complete: true,
                    facts: facts
                        .iter()
                        .map(|(kind, text, line, end_line)| {
                            let fact = Fact {
                                kind: *kind,
                                name: (*text).to_owned(),
                                path: path.clone(),
                                line: *line,
                                end_line: *end_line,
                            };
                            (fact, format!("{name}:{line}"))
                        })
                        .collect(),
                    path,
                }
            })
            .collect();
        let root = self.project.path().canonicalize().unwrap();
        let mut memory = Memory::open(self.data.path(), &root).unwrap();
        memory
            .replace_facts(&module.name, &rules, &read, &[])
            .unwrap();
    }
}

/// `money` is used by `cart`, which `app` uses; two files are called `Item`.
fn shop() -> Setup {
    use FactKind::{Function, Import};
    let setup = Setup {
        data: TempDir::new().unwrap(),
        project: TempDir::new().unwrap(),
    };
    for (name, content) in [
        ("shop/__init__.py", ""),
        (
            "shop/money.py",
            "def total(x):\n    return x\ndef tax(x):\n    return x\n",
        ),
        ("shop/cart.py", "from shop import money\n"),
        ("shop/app.py", "from shop.cart import checkout\n"),
        ("a/src/p/Item.java", "class Item {}\n"),
        ("b/src/p/Item.java", "class Item {}\n"),
        ("Main.java", "import p.Item;\n"),
        ("notes.txt", "nothing\n"),
    ] {
        setup.write(name, content);
    }
    setup.remember(&[
        (
            "shop/money.py",
            &[(Function, "total", 1, 2), (Function, "tax", 3, 4)],
        ),
        (
            "shop/cart.py",
            &[(Import, "shop", 1, 1), (Import, "shop/money", 1, 1)],
        ),
        ("shop/app.py", &[(Import, "shop.cart", 1, 1)]),
        ("Main.java", &[(Import, "p.Item", 1, 1)]),
    ]);
    setup
}

fn reached(impact: &Impact) -> Vec<(String, u32, Certainty)> {
    impact
        .affected
        .iter()
        .map(|a| (a.path.display(), a.distance, a.certainty))
        .collect()
}

#[test]
fn a_change_reaches_who_uses_the_file_and_who_uses_those() {
    let setup = shop();
    let engine = setup.engine();
    let root = setup.project.path();

    let impact = engine.impact(root, "tax").unwrap();
    assert_eq!(impact.of, [RelPath::from_bytes("shop/money.py")]);
    assert_eq!(
        reached(&impact),
        [
            ("shop/cart.py".to_owned(), 1, Certainty::Deduced),
            ("shop/app.py".to_owned(), 2, Certainty::Deduced),
        ]
    );
    // A name that fits two files is a possibility, not a link.
    let impact = engine.impact(root, "a/src/p/Item.java").unwrap();
    assert_eq!(
        reached(&impact),
        [("Main.java".to_owned(), 1, Certainty::Possible)]
    );
    // What was never read is told, so that nothing found is not taken as none.
    assert!(impact.known.read_before);
    assert!(impact.known.never_read > 0);
    assert_eq!(impact.known.without_rules, 1);
}

#[test]
fn a_record_comes_with_what_it_is_about() {
    let setup = shop();
    let engine = setup.engine();
    let root = setup.project.path();
    engine
        .note(
            root,
            &rustcry_engine::NewNote {
                kind: rustcry_engine::Kind::Todo,
                text: "check the rate",
                about: &[Path::new("shop/money.py").to_path_buf()],
                channel: Channel::Program,
            },
        )
        .unwrap();

    let impact = engine.impact(root, "shop/money.py").unwrap();
    assert_eq!(impact.notes[0].text, "check the rate");
    let about = |file: &str| {
        engine
            .resume(root, Some(Path::new(file)))
            .unwrap()
            .todo
            .len()
    };
    assert_eq!((about("shop/money.py"), about("a")), (1, 0));
}

#[test]
fn what_the_ai_writes_is_marked_and_it_decides_nothing() {
    let setup = shop();
    let engine = setup.engine();
    let path = setup.project.path();
    let note = engine
        .note(
            path,
            &NewNote {
                kind: Kind::Note,
                text: "made-up note",
                about: &[],
                channel: Channel::Ai,
            },
        )
        .unwrap();
    assert_eq!(note.channel, Channel::Ai);
    assert_eq!(
        engine.resume(path, None).unwrap().notes[0].channel,
        Channel::Ai
    );
    let refused = [
        engine.close_note(path, &note.id, Channel::Ai).err(),
        engine
            .rule_decision(path, "d1", true, None, Channel::Ai)
            .err(),
        engine.decide(path, "x", Some("why"), Channel::Ai).err(),
    ];
    for error in refused {
        assert_eq!(error.map(|e| e.code()), Some("by_the_person"));
    }
    assert_eq!(engine.resume(path, None).unwrap().notes.len(), 1);
}
