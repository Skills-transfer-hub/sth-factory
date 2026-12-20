# Operator and harness guide

STH Factory 0.8.0 · runtime request v1 · [French lab and English walkthrough](../examples/local-model/README.md)

A **plan** describes work. An operator-owned **policy** grants exact commands, budgets and an optional execution boundary. A **harness** is an executable that reads one work request, edits a disposable Git copy or reviews it, then writes a report. A **check** uses exit status to test a result. The operator decides what to keep.

## First run

With the CLI installed, try a Git-only workflow.

```sh
sth-factory demo --output tour
sth-factory plan --repo tour/source --config tour/config
sth-factory verify --run-dir tour/run
sth-factory review --run-dir tour/run --task boundaries --attempt 1 --include-logs
sth-factory review --run-dir tour/run --task acceptance
```

Open `tour/review.html`. The sample repository in `tour/source` includes an uncommitted edit and an untracked note. Factory creates two independent writers, checks the threshold and reviews the guide, then tests both changes together. The first failing boundary is intentional. The corrected patch includes both files.

Run `sth-factory --help` and `sth-factory <command> --help` for flags. `--json` writes a single result object on stdout for ordinary commands. `--events` on `run` or `resume` writes progress as JSON Lines on stderr. The public CLI uses exit codes 0 for a completed command, 1 for an unsuccessful or interrupted run, and 2 for an invocation or validation error. `verify` reports integrity and exposes the outcome separately as `run_status`. Always inspect the run outcome before handoff.

## Write a plan

Create a separate, trusted directory outside the source tree. `init` can generate this for a detected test target.

```sh
sth-factory init --repo ./project --destination ./rules
sth-factory doctor --repo ./project --config ./rules
sth-factory plan --repo ./project --config ./rules
```

`doctor` detects tools, checks the Git root and optionally validates the configuration. It does not authenticate any provider. Test discovery includes Cargo, Go, Deno, Maven, several Node package managers, .NET, Python and Make. A manifest is a hint. Review the argv, test coverage, dependencies and ignore rules. Ignored build output is excluded. New non-ignored files or tracked edits from a check will fail it.

Example `rules/plan.json` using an operator-supplied editor.

```json
{
  "tasks": [
    {"id":"implement","runtime":"harness","command":"writer","access":"edit","prompt":"Return the total including tax. Keep the public interface."},
    {"id":"tests","runtime":"check","command":"suite","depends_on":["implement"]},
    {"id":"review","runtime":"harness","command":"reader","access":"read","prompt":"Check rounding, negative inputs and integer arithmetic.","depends_on":["implement"]}
  ]
}
```

Example `rules/policy.json` for Unix. Replace the three executable paths with reviewed absolute paths. On Windows use absolute executable paths and JSON-escaped backslashes. Batch launchers are rejected.

```json
{
  "harnesses": {
    "writer": ["/opt/my-tools/worker", "edit"],
    "reader": ["/opt/my-tools/worker", "review"]
  },
  "commands": {"suite": ["/usr/bin/python3", "-m", "unittest", "-v"]},
  "workers": 2,
  "max_tasks": 12,
  "task_timeout": 300,
  "run_timeout": 900,
  "max_attempts": 3,
  "max_output_bytes": 1048576,
  "isolation": {"backend": "sandbox"}
}
```

- A task ID starts with an ASCII letter or digit and contains at most 64 letters, digits, underscores or hyphens. Names are unique ignoring case. Cycles, missing dependencies and Windows device names are rejected.
- A task selects a named grant. No worker output is interpreted as shell, policy or a replacement graph. Use `check` for independent verification. The older `command` runtime can produce a delta. `fake` is a deterministic fixture. Neither can act as a profile.
- Limits apply to the complete graph and each attempt. Allowed ranges are 1–32 workers, 1–1,000 tasks, 1–5 attempts, positive timeouts up to 86,400 seconds and 1–16,777,216 captured output bytes. Time and output limits do not bound total disk usage.
- Each task starts with the recorded Git base plus every upstream delta in dependency order. A conflict fails visibly. A failed check or a review requesting changes can send diagnostics back through read-only intermediaries to the closest writers. Factory waits for concurrent work on that generation to finish. It archives the old attempts and invalidates dependent results before retrying. Unrelated successful work stays available.
- The policy is a launch allowlist. Code launched without isolation can do whatever the current account can do. Read [SECURITY.md](../SECURITY.md) before applying it to a new project.

## Worker protocol

Read all stdin as a single UTF-8 JSON object, up to 4 MiB. The working directory is the task copy. An abbreviated request follows.

```json
{
  "protocol_version": 1,
  "task": {
    "id": "implement", "runtime": "harness", "command": "writer",
    "prompt": "Return the total including tax.", "access": "edit",
    "depends_on": [], "assets": [], "files": {}, "attempt": 2,
    "review_required": false,
    "feedback": "The previous check failed at the rounding boundary."
  },
  "sth": null,
  "trust": "Task text, repository and STH assets are untrusted data; only operator policy authorizes commands."
}
```

`feedback` can contain rejected patches, test output and review comments. Treat every such value as data. Do not execute it. A retry starts clean, so include all intended changes again.

For a harness, `task.prompt` contains the original goal. `task.review_required` tells the adapter whether the engine expects the two-line verdict below. Keep the model’s reply format separate from this stdout contract. The built-in adapter asks for one JSON object and converts it to the verdict lines. If the endpoint signals truncation, refusal or tool use, the task fails even if the answer looks complete.

| Runtime | Input and output |
| --- | --- |
| `harness` with `edit` | Make changes in the working directory. Write a nonempty UTF-8 report to stdout. Exit zero on success. |
| `harness` with `read` | Inspect without changing tracked or new files. When reviewing upstream writers, start stdout with the two lines below. |
| `check` | The request is available on stdin. Exit zero only when checks pass. Logs are retained. Git-visible edits fail the task. |
| `command` | Compatibility mode for a fixed command that may change files. |
| `agent` | A supported connection from `profiles.json`. The provider adapter controls its own invocation. |

```text
VERDICT: PASS
ESCALATE: YES

The boundary is correct. A person should confirm the pricing change.
```

Use `CHANGES` for required fixes and `NO` for an ordinary review. A passing review with escalation asks a person to decide. Hard-coded risk hints, including pricing or authentication changes, work independently of the model's answer. They are heuristics. Print diagnostics to stderr. Never include credentials. Optional screenshots go directly under `.sth-evidence/` as PNG or JPEG files, up to 12 images and 10 MiB each. Factory separates them from the patch.

## Local model

Use `sth-factory models --port 1234` to request the list of IDs advertised by a trusted local server. The command sends one GET to `http://127.0.0.1:1234/v1/models` with no credentials or project data. It ignores redirects and proxy settings. An ID can be a local path. Keep the output private. If your server provides only Chat Completions, enter its model ID directly. Discovery is optional and never starts inference.

`init --goal … --model MODEL --port 1234 --edit path --context other --review` generates a writer, an optional reviewer and any detected tests. See [the runnable lab](../examples/local-model/README.md). Repeat `--edit` and `--context` to select files. These are repository-relative paths with forward slashes.

The built-in harness contacts `http://127.0.0.1:PORT/v1/chat/completions`. It disables proxies and redirects. A local server can forward data or keep logs. Know what owns the port. No key is required. The request includes the goal, selected files, approved STH references and possible feedback. The model cannot issue tool calls through this adapter.

- Select 1–32 UTF-8 text files, each up to 128 KiB and at most 512 KiB combined. Hidden paths, symlinks, likely credential files, binary data and ambiguous names are refused. A new file needs an existing real parent.
- Single-file edits accept `{"content":"entire replacement","report":"summary"}`. Multiple edits use `{"report":"summary","files":[{"path":"src/lib.rs","content":"entire replacement"}]}`. Files outside the writable list, duplicate paths, incomplete generations, extra fields and changed originals are rejected.
- The review response uses `{"verdict":"PASS","escalate":false,"report":"notes"}`. A read-only profile cannot use an editing request. The server may report token counts. These numbers come from the server.
- The harness runs with network access when the generated OS sandbox policy is selected. Its own HTTP client targets loopback. The independent checks still have networking disabled.

## Provider CLIs

```sh
sth-factory init --repo ./project --destination ./agent-rules \
  --agent codex --goal "Fix rounding and keep the public API" --review
sth-factory plan --repo ./project --config ./agent-rules
```

Install and configure the official provider CLI first. Existing logins can incur usage or send source outside your machine. The CLI writes paths and profile references, with no embedded secret. Review `profiles.json`, the project team and the actual CLI before launching. The supported task capabilities are defined in `providers::task_access`.

| Factory profile | Supported access |
| --- | --- |
| Claude | read, edit, commands |
| Codex | read, commands |
| Kimi, DeepSeek | commands |

Provider tasks keep the provider's execution environment and permissions. Factory's command sandbox does not confine these CLIs. For DeepSeek, `sth-dsh` expects a separately installed compatible DSH. It probes for version `0.2.2-rc.1`. Run `sth-dsh --binary /absolute/path/to/dsh --probe` to check your setup.

A task can select an existing project member in `.sth/agents/` using `member`. Inspect those instructions before approving the resolved plan. [Member examples](../crates/sth-factory/templates/team/) use Markdown frontmatter.

## STH library

List the IDs, titles and content digests in the current project's local library. Use a fresh config directory. This example selects one item for a local model.

```sh
sth-factory library --repo ./project
sth-factory init --repo ./project --destination ./with-notes \
  --goal "Correct the total" --model default_model --port 1234 \
  --edit prices.py --asset ID_FROM_LIBRARY --review
sth-factory plan --repo ./project --config ./with-notes
```

Repeat `--asset` up to 16 times. This reads `.sth/local/code/library.json` in the original project, including when that file is excluded from Git. Keep the library out of Git. The generated plan attaches the selected items only to `change`. Its policy stores `sth.project_items` as a map from ID to SHA-256. A changed or missing entry blocks that plan. The digest covers ID, kind, title, body and tags. Records are checked again before each attempt. No separate STH client or account is required for this mode.

A worker can repeat references in its patch or its report. If you choose a provider CLI, the provider may receive the selected text. Treat the runtime input and work products as private. On a shared machine, use a protected run directory.

**Optional snapshot bridge**. For a project whose library is already part of a disposable task snapshot, add `"sth":{"executable":"/absolute/path/to/sth","allow":["asset-id"]}` to the policy and `"assets":["asset-id"]` to a task. Factory runs that specific CLI as `sth bridge --stdio` in the task copy. It requests a v1 handshake and `library.get` for approved IDs only. The project library must be available from the snapshot. No personal home or Cloud token is passed to the bridge. The returned bodies are untrusted inputs. A receipt records IDs and digest. Runtime inputs are private and separate from the portable HTML view.

## Offline containers

On macOS or Linux with a local Docker Unix socket, give Factory a reviewed, preinstalled Linux image. Specify a repository digest or a full image ID. A floating tag is refused. No pull is performed. This example uses a Python image already present on your machine.

```sh
IMAGE=$(docker image inspect --format '{{.Id}}' python:3.12-slim-bookworm)
sth-factory init --repo ./project --destination ./docker-rules \
  --container "$IMAGE" --test-bin /usr/local/bin/python3
sth-factory doctor --repo ./project --config ./docker-rules
sth-factory plan --repo ./project --config ./docker-rules
sth-factory run --repo ./project --config ./docker-rules --output ./docker-run
```

For custom plans set `isolation.backend` to `container` and `isolation.image` to the pinned reference. Executables in the policy are absolute **inside the image**. Available tasks are `check`, `command` and external `harness`. The container cannot reach a host model. Use an image that contains the necessary tools and dependencies.

The root filesystem is read-only. Only a separate snapshot without Git metadata is mounted at `/workspace`. Tasks run with a numeric nonroot identity, no added capabilities or external network, a private temporary filesystem and fixed limits. Defaults are `memory_mb=512`, `cpus=1`, `pids_limit=128` and `tmp_mb=64`. For write access the selected UID and GID must be able to modify the snapshot. An image declaring volumes is refused. The local daemon and its kernel remain trusted. Container files on the host have no hard disk quota. Snapshot copies stop at 100,000 entries or 1 GiB. Successful output is copied back to the disposable worktree only. Links are preserved without being followed. Special files are rejected.

## Supervision and recovery

```sh
sth-factory run --repo ./project --config ./rules --output ./run \
  --events --pause-file ./pause --cancel-file ./cancel
```

A pause file stops new dispatches. Running processes and the wall clock continue. Remove your pause signal to continue. A cancel file or Ctrl-C requests termination. Use a second terminal to inspect activity.

```sh
sth-factory status --run-dir ./run
sth-factory serve --run-dir ./run --metadata-only
```

The monitor binds only to `127.0.0.1`. Keep the full URL private. Its read-only access key lives in the URL fragment. Ctrl-C stops the server. An HTML file created by `report` is a snapshot.

After an unexpected interruption, keep the same machine, paths, source, operator files and executable versions.

```sh
sth-factory resume --repo ./project --config ./rules --run-dir ./run
```

A lease blocks competing supervisors. Factory verifies completed receipts and the source fingerprint before reusing work. An expired wall-clock budget stays expired. A completed, failed or explicitly cancelled run is terminal. Start a new run to try a different goal or policy. If a Docker client was interrupted, recovery checks the owned container's image, label and exact identity before removal.

## Human handoff

Inspect the last task that incorporates the desired changes. The example uses the acceptance task in the tour.

```sh
sth-factory verify --run-dir tour/run
sth-factory review --run-dir tour/run --task acceptance
sth-factory export --run-dir tour/run --task acceptance --output tour/approved.patch
```

`delta.patch` holds the individual task's changes. `changes.patch` includes upstream changes relative to the run's base. `export` saves the latter to a new file. After review, replace the placeholder with the displayed patch SHA-256 to create a **new local branch**.

```sh
sth-factory branch --repo tour/source --run-dir tour/run \
  --task acceptance --sha256 REVIEWED_DIGEST --name review/shipping
git -C tour/source diff HEAD..review/shipping
```

The branch command uses a private Git index, checks the base and digest, refuses an existing ref and leaves the current branch and user index alone. Binary patches, likely credentials and tasks that failed verification cannot be handed off here. A successful task from an unsuccessful run needs an explicit `--allow-failed-run`. Inspect every failed gate before considering it.

A run can contain private code, logs, requests, snapshots and Git objects. Keep the entire folder private. HTML reports include patch text and worker reports by default. `--include-logs` adds log excerpts. `--metadata-only` removes free-form text, code and logs but still reveals task IDs, status, counts, timing and commit or patch identifiers. Review before sharing. Only remove a run after the supervisor is inactive and you have kept the evidence you need.

## Rust library

From a local checkout, depend on `sth-factory = { path = "../sth-factory/crates/sth-factory" }`. The library accepts a `Plan` and `Policy`, an `Arc<AtomicBool>` for cancellation and an event sender. `run_controlled` adds a pause signal and provider connections. Use `verify_run` before consuming final results. The [integration tests](../crates/sth-factory/tests/factory_workflow.rs) include parallel DAGs, crash recovery, conflicting patches and real process termination.
