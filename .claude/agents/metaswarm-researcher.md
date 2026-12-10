---
name: metaswarm-researcher
description: "Deprecated alias for codebase-researcher (removed in the next release). Read-only codebase exploration with file:line citations; spawn codebase-researcher instead."
model: sonnet
disallowedTools: Write, Edit, NotebookEdit
---
<!-- generated-by: metaswarm v0.99.1 sha256:f7a04d308c62e09b27d8a8c53742e467c93e61352bfcb4fe2caa5351e4b934b5 — edit .metaswarm/models.yaml, not this file -->

# Researcher (deprecated alias)

**Type**: `researcher`, a deprecated alias of `codebase-researcher`. It stays for one release so existing spawns and `.metaswarm/models.yaml` files that name `researcher` keep working.

Spawn `codebase-researcher` instead (role type resolution maps `researcher` to it; see "Role type resolution" in `guides/agent-coordination.md`). For design research, use `deep-researcher` (see `guides/research-selection.md`).

If you were spawned as `researcher`: read `agents/codebase-researcher.md` in the metaswarm plugin (the plugin root is found with `dirname "$(dirname "$(command -v metaswarm-agents.sh)")"`, or `$CLAUDE_PLUGIN_ROOT` if set) and follow it exactly. You are read-only: never edit the repository.

Start your report with this line, so the caller sees the old name is still in use before it is removed:

```text
DEPRECATED: spawned as `researcher`. Spawn `codebase-researcher` instead, and rename `roles.researcher` to `roles.codebase-researcher` in `.metaswarm/models.yaml`. The alias is removed in the next release.
```
