# No Python file stands in the repository
Area: Workspace

The owner's word of 20 December 2026:

> Please make sure all the Python is gone right now. There should be no Python in any of our code ever so make sure the workers, the agents, everyone is aware of that. Add a guard in place if needed, or a pre-check, or a git pre-commit hook, something along those lines. Please make sure there's no Python in the repo.

The repository refuses a Python file by two checks of its own. The test target `no_python` of the package `tod` (`crates/tod/tests/no_python.rs`) walks the checkout's root and fails, naming each path, on a file whose name ends in `.py`, `.pyi`, `.pyw` or `.ipynb` in any ASCII case, on a regular file whose first line starts a Python interpreter directly or through `env`, on a regular file named `pre-commit` whose first line is not `#!/bin/sh` or that holds more than 20 lines, and on a line of `languages.toml` outside a comment that names Python or a Python ending ahead of a quote mark. The hook `.githooks/pre-commit`, an sh file of at most 20 lines, refuses a commit that stages a file by the first two of those rules, and `[kinds.sh]` of `languages.toml` names `pre-commit` so the kit's language check passes the hook. `AGENTS.md`, section "Languages", states the rule.

The first reason: the check is a test target of the package `tod`, beside the decisions test, with its four rules in the same file. The target uses the standard library alone and adds no dependency and no manifest line: the rule over `languages.toml` reads lines, not TOML. The script crate `xtask` is not the place, since the artifact map gives every path under it to the formal runner, and a test file there would select the formal stage for a file the runner never reads.

The second reason: the check is one read, a walk that starts no git. It judges in every copy of the tree, a tool's copy without a git directory among them, and it is stricter than git's tracked list: an untracked Python file fails it. It lists with `fs::read_dir` as the decisions test does, recurses, follows no link and leaves out the root's `target` and the root's `.git`, where the build directory and the git directory of a checkout stand. It carries no handle pin, so its verdict holds on every target.
