# RustCry

RustCry is an early-stage, open-source, modular cybersecurity platform written in Rust for the Linux terminal. Its first use is auditing the source code of your own project.

RustCry reads a folder and runs scanner modules on a copy in isolated Podman containers with networking disabled. The built-in modules look for exposed secrets, known vulnerabilities in dependencies, and selected risky code patterns, and collect information about routes and code structure. RustCry keeps a per-project memory of findings and investigation work and can produce a report on findings, confidence, and gaps in coverage.

An optional AI investigation uses Claude Code or Codex through a restricted interface that masks secrets in the material it exposes. It cannot change the audited project or run commands in it; it can keep notes and suspicions in RustCry's own memory and ask for the scanners to be run. The selected provider receives your question and filtered project excerpts through your account.

## Requirements and build

- Linux, Rust stable (1.95 or newer), Cargo, and a C toolchain for bundled SQLite.
- Rootless Podman for scanning. Module setup uses the network to download images and data.
- For AI investigations, an installed and authenticated Claude Code or Codex CLI. None is chosen for you: the console asks the first time.

Build and install the `rustcry` executable from the repository root.

```sh
cargo install --locked --path crates/cli
```

## Console

Run `rustcry` inside a project folder, or `rustcry console <folder>`. The first time, it asks for the language, the AI (or none), its model and effort, and how the tools may run; before that, nothing of the project is sent, no scanner runs and nothing is downloaded. `/setup`, `/model` and `/effort` change it later.

It has four tabs: the session, where you type commands or ask the AI; findings; coverage, which says what was and was not looked at; and a notebook. Press `?` on any tab for its keys.

## First audit

Set `PROJECT` to the folder of your own project. This walkthrough installs all built-in modules, which requires x86-64 Linux.

1. Download the modules and their data, then read the project folder.

   ```sh
   rustcry modules install --all
   rustcry open "$PROJECT"
   ```

2. Run the installed scanners and review their findings. A `check` exit code of `1` means the scan reported findings, and `2` that it was not complete; what did finish can still be reviewed.

   ```sh
   rustcry check "$PROJECT"
   rustcry findings "$PROJECT"
   ```

3. Optionally, investigate access controls with your configured AI provider.

   ```sh
   rustcry audit "$PROJECT" --focus access --account codex --allow-send
   ```

   Nothing is sent to an AI provider without your yes: `--allow-send` here, or the answer given once in the console. The AI also needs a yes before it runs the scanners: add `--allow-check`.

4. Print the report. This works without an AI provider.

   ```sh
   rustcry report "$PROJECT"
   ```

RustCry never runs or modifies the code it audits and never declares a project safe. Findings and coverage depend on the modules, rules, and files examined.

Planned work includes testing a running copy (DAST) and sharing an investigation.

## License

[Apache-2.0](LICENSE)
