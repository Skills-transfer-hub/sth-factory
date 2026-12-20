# Contribute to STH Factory

Small, reviewable changes are welcome. Use synthetic repositories and disabled external services. Describe the behavior you expect and add a failing regression test first. Include any changes to permissions, evidence or upgrade compatibility in your review.

## Repository map

| Path | Responsibility |
| --- | --- |
| `crates/sth-factory/src/factory.rs` | Task contract, Git copies and supervised execution |
| `crates/sth-factory/src/factory/` | Scheduler, restart and verification, STH bridge, local model plan and optional Docker boundary |
| `crates/sth-factory-cli/src/` | CLI, report generation, local inference, verified handoff |
| `crates/sth-factory-cli/web/` | Portable HTML and live monitor, English and French |
| `crates/sth-dsh/` | Optional DeepSeek adapter |
| `scripts/rust/` | Packaging tools and release manifest |

## Local checks

Use Git, rustup and the repository toolchain. Python 3.11+ is needed for the packaging tests. From a clean checkout run the following.

```sh
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace --no-fail-fast
cargo build --locked --workspace --release
python3 -m unittest discover -s scripts/rust -p 'test_*.py'
cargo run --locked --bin sth-factory -- demo --output ../demo-contributor
```

Open the demo report offline. Check the first failing attempt, cumulative patch, theme, language and narrow layout. A test worker fixture marked ignored may be started explicitly by another test. Provider tests require separately configured accounts and could incur charges. Never run all ignored tests indiscriminately.

On Windows keep temporary paths short. Set `STH_TEST_GIT_SH` to Git for Windows' absolute `bin\sh.exe` for shell fixtures. On macOS or Linux, `STH_REQUIRE_SANDBOX=1` makes an unavailable sandbox a test failure.

Optional integration tests with an installed STH CLI or a local Docker image run on disposable data.

```sh
STH_BIN="$(command -v sth)" cargo test --locked -p sth-factory-cli --test workflow isolated_sth_library_round_trip -- --ignored
STH_TEST_CONTAINER_IMAGE="$(docker image inspect --format '{{.Id}}' python:3.12-slim-bookworm)" \
  cargo test --locked -p sth-factory --test factory_workflow containers:: -- --include-ignored
```

### Browser regression

After a release build, use Node 22 or later. These optional test dependencies are separate from the Rust package.

```sh
cd scripts/web
npm ci --ignore-scripts
npx --no-install playwright install chromium --only-shell
npm test
```

The test creates a temporary repository. It opens both standalone HTML and the private monitor, rejects external requests, tests eight viewport widths and compares the downloaded patch byte for byte. Run it on a machine with Chromium's platform libraries installed.

## Local release rehearsal

```sh
python3 scripts/rust/export_source.py --output ../factory-source
python3 scripts/rust/package_cli.py --output ../factory-package
```

The source exporter copies only the sorted files listed in `scripts/rust/release-files.txt`. Add new runtime files to this list. The standalone tree must rebuild without Git history, Python v2 or the desktop. For a cross-build, pass the exact Rust `--target` and an explicit `--bin-dir` to the packager. Cargo metadata resolution runs offline using the locked dependencies already fetched for that target.

Every binary package includes a readable license inventory, `COMPONENTS.json`, `BUILD.json`, upstream notices and checksums. The component list includes resolved development and build dependencies. Registry checksums come from Cargo.lock. Repeated packaging normalizes file ownership, permissions and timestamps for identical inputs. The build toolchain and environment can still change binary bytes.

Treat version changes, public distribution, signing and registry publication as separate maintainer actions. Check [the security guide](SECURITY.md) before sharing any evidence.
