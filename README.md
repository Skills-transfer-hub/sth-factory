# STH Factory

[Français](README.fr.md) · [Harness guide](docs/HARNESS.md) · [Local model lab](examples/local-model/README.md) · [Contributing](CONTRIBUTING.md) · [Trust and data](SECURITY.md)

Take a Git commit through parallel changes, independent tests and a review. Inspect every attempt. Keep the patch you approve. Your checkout stays where you left it.

**0.8.0 · Rust · MIT**

A standalone CLI, the engine used by STH Code Community, and an adapter for external harnesses. The demo needs Git and runs offline. No account, API key, Python installation or paid service is required for the CLI.

```sh
# From the source directory, with rustup and Git installed
cargo run --locked --bin sth-factory -- demo --output ../factory-tour
```

Open `../factory-tour/review.html` in a browser. If you have the prebuilt binary, run `./sth-factory demo` or `.\sth-factory.exe demo` and open the printed path.

![STH Factory review with the five-task shipping example](docs/images/factory.png)

## What should I look for?

The demo runs real processes on a disposable Git repository. The two workers are scripted. One writes the customer guide. The other sets a free-shipping threshold one cent too high.

1. Select **boundaries** and attempt **#1**. The €50 order still pays the delivery fee. A failing command returns that diagnostic to the worker.
2. Select **shipping** and compare attempts. The worker starts from a fresh copy. The second boundary check passes.
3. Open **acceptance**. Its cumulative patch includes code and documentation. The review still flags the pricing decision for a human.
4. Inspect the original `source/README.md` and `source/notes.txt`. The uncommitted note and the untracked file are still there.

The HTML file works on its own. Switch language or theme, inspect a diff and save a patch. Use `--metadata-only` to omit code, comments and logs from a new report.

## Use it on your own project

Install the CLI from this checkout or put the unpacked binary on your PATH.

```sh
cargo install --locked --path crates/sth-factory-cli
cd /path/to/your/git-project
sth-factory doctor
sth-factory init --destination ../project-rules
sth-factory plan --config ../project-rules
```

Read `plan.json` and `policy.json` before executing. The default plan runs the detected tests on **committed HEAD**. Use trusted projects only. Project commands run as your user by default. On supported macOS or Linux systems add `--sandbox` to `init` to require the OS sandbox. [Docker checks](docs/HARNESS.md#offline-containers) are also available on Unix.

```sh
sth-factory run --config ../project-rules --output ../project-run
sth-factory verify --run-dir ../project-run
sth-factory report --run-dir ../project-run --output ../project-review.html
```

Choose fresh output paths. If no tests are detected, you can [author a policy](docs/HARNESS.md#write-a-plan) or start with a model and add your own checks.

| Goal | Entry point |
| --- | --- |
| Test a local model on a small, deliberately broken project | [Run the lab](examples/local-model/README.md) |
| Attach a local STH reference to a single worker | [Library entries and digests](docs/HARNESS.md#sth-library) |
| Use an existing provider account | [CLI profiles and team members](docs/HARNESS.md#provider-clis) |
| Plug in an editor, script or reviewer of your own | [Version 1 stdin contract](docs/HARNESS.md#worker-protocol) |
| Follow a long run or recover after a crash | [Supervision and recovery](docs/HARNESS.md#supervision-and-recovery) |
| Export a reviewed patch or prepare a local branch | [Human handoff](docs/HARNESS.md#human-handoff) |
| Embed the engine in Rust | [Library example](docs/HARNESS.md#rust-library) |

## What the engine guarantees

- Resolves task dependencies and imports each upstream change once. Conflicts stay visible. A failed gate can reopen its upstream writer and invalidate stale descendants within a fixed budget.
- Keeps a private run directory, attempt history, inputs, logs and SHA-256 receipts. `verify` checks consistency. A local digest cannot authenticate a malicious owner of the run directory.
- Accepts fixed argument lists from the operator. Provider CLIs keep their own credentials and permissions. Always inspect the exact commands and [trust boundaries](SECURITY.md).
- Leaves branch creation to an explicit command with the reviewed digest. The Rust CLI has no automatic push, merge, pull request or deployment step.

## Build and contribute

The workspace pins Rust 1.99.1 and `Cargo.lock`. Run `cargo test --workspace --locked`. Start at [CONTRIBUTING.md](CONTRIBUTING.md) for platform checks, packaging and optional live tests.

The [complete repository](https://github.com/Skills-transfer-hub/sth-factory) also preserves the Python v2 implementation in `README-python.md`. Its SQLite runs, cockpit and separately licensed historical artwork stay outside the standalone Rust source archive.

[MIT](LICENSE) for this project. Retain the [Rust copyright notice](crates/sth-factory/LICENSE) and the bundled dependency notices. Models, provider tools, accounts and trademarks have separate terms.
