# drover sim harness

Durable end-to-end proof that worktree isolation + orchestrator integration
actually work. The sim IS the test — it runs a real mission and asserts on the
result. It proves: (1) the goal completes, (2) both writing agents' commits
(worker-1, coder-1) are integrated onto `main`, and (3) no agent wrote outside
its own worktree (the root tree is clean afterward).

**How it works:** `simup.sh` spins up a throwaway git workspace, defines a team
whose runtime is the scripted `fake_agent.py` (join → claim/commit → review →
integrate), launches it with the real `drover up --host tmux`, waits for the
goal, then asserts the merges landed and the root tree is clean.

**Prereqs:** `tmux`, `python3` + `pyyaml`, and a release build
(`cargo build --release`). No network, no AI CLIs.

**Run:** `./sim/simup.sh` → prints `SIM PASS: isolation + integration verified`.

**Debug:** on failure the script dumps `drover goal/agents/task list/digest/tail`.
Live, attach with `tmux attach -t drover-<ws-basename>`, or watch a pane with
`drover tail`. Each run uses a fresh temp workspace + tmux session, so re-runs
never collide; the trap kills the session on exit.
