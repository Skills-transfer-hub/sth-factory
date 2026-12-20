# Security and privacy

This document covers the Rust engine and CLI. In a checkout that includes the historical Python edition, see `SECURITY-python.md` for its separate trust model.

## Report a problem privately

Use the repository's private vulnerability reporting channel if enabled. Otherwise ask a maintainer for a private channel without disclosing details in a public issue. Include the version, platform, expected behavior and a minimal synthetic example. Never attach credentials, actual run directories, private patches or logs from customer projects.

## Decide what to trust

The local operator, Git installation, executables, toolchains, OS account, local daemon, configuration directory and machine are trusted. A project can contain code executed by tests, dependency managers, build hooks and agents. Review it before granting access.

Keep operator files outside the repository. Use absolute paths to reviewed programs. Do not copy credentials into prompts, team instructions, JSON files or command arguments. Inspect profiles again before resuming. Keep the worktree and run directory inaccessible to other users.

| Mode | Scope and residual risk |
| --- | --- |
| Local | A private working copy, minimal environment and task home reduce accidental changes. A child still has the operator's OS permissions. |
| System sandbox | On macOS `sandbox-exec` and on Linux bubblewrap constrain check, command and harness processes. Selected executable folders, Git data and toolchains can be readable. Linux needs usable namespaces. A requested boundary fails closed when unavailable. No Windows sandbox is claimed. |
| Container | Unix hosts with a local Docker socket and an installed digest-pinned Linux image. Network off, nonroot user, read-only root, limits on CPU, memory, process count and temporary space. Host disk use is not hard-capped. A rootful daemon or shared kernel remains a trust boundary. |
| Provider CLI | Existing accounts and provider-specific permissions apply, including filesystem and network access. The command sandbox does not cover these processes. Usage can be billed. |
| Local model | The built-in client uses loopback HTTP with no proxy or redirect. The server sees selected text and feedback. A server may log, forward data or execute its own extensions. Trust it first. |

The `network` and `harness_network` options on a system sandbox allow process networking, with no destination firewall. The generated local model policy gives network access to the harness and keeps checks offline. Avoid adding untrusted harnesses to that policy. Container policies support only `network: "none"`.

A read-only check rejects a Git-visible change after the process runs. Outside a strong execution boundary this cannot prevent the process from reading secrets, making external requests, touching other files or leaving ignored output. Run untrusted projects only in a dedicated isolated environment. The controller's wall clock, captured-output threshold and process cleanup are best effort. A detached process or orphaned container can require independent investigation after a crash.

## Handle evidence as private

- Runs may hold repository contents and history, environment-dependent paths, STH references, requests, worker reports, diagnostics, screenshots and Git patches. Keep run folders out of source control and shared drives.
- The project library lives at `.sth/local/code/library.json`. Keep it out of Git. Selecting `--asset` grants the worker its full body. Workers can quote it in patches or reports, and a provider can send it to an external service. Verify the plan and project identity first.
- Reports can include code and natural-language comments. Logs are opt-in. Metadata-only mode still includes identifiers, timestamps, status, hashes and counts. Check the actual file before sharing.
- Secret detection and test-change warnings are heuristics. They can miss credentials or flag benign source. No report is automatically safe to publish.
- An HTML monitor URL grants read access to a single run until the process exits. Keep it private. The server binds to loopback and accepts read-only requests.
- SHA-256 receipts detect inconsistent files. Anyone with sufficient write access to the whole evidence directory can replace data and receipts together. Preserve an independently reviewed patch digest when authorizing a local branch.
- Cancellation and failed runs remain visible. A successful task from a failed run may have missed critical checks. Review the failed gate before choosing any recovery option.

The project includes no private keys or model credentials. Published artifacts should have an independent release authorization, license review and platform verification. A checksum delivered next to an archive alone does not establish publisher identity.
