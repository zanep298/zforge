## zforge Commands

This client is given no zforge MCP tools: run `zforge` in the shell. These
commands prepare and observe; none of them accepts, revises or hands over.

| Command | Use |
|---------|-----|
| `zforge status [--global]` | Every intake, its handovers and runs, and the next step |
| `zforge intake new <ID> [--small\|--tiny]`, `zforge intake task <ID> <TASK>` | Start an intake or a task contract |
| `zforge intake status <ID>` | Files, their review state, open questions, lint issues |
| `zforge intake review <ID> --all [--note "<what changed and why>"]` | Send the whole intake — or one `<file>` — for the user's review |
| `zforge intake pack <ID>` | The review pack to show the user: brief, each file's summary and diff, warnings, how to decide |
| `zforge readiness <ID>` | Can the accepted files be handed over, and why not |
| `zforge questions status [<NAME>]` | Shared stakeholder questions: open or answered, and who cites them — never invent an answer |
| `zforge run <HANDOVER> --async`, `zforge run status\|log\|cancel\|wait <ID>` | Build a handover, and follow it |
| `zforge run walkthrough <HANDOVER>` | Once the integration is verified: what was built, in execution order, with checked `path:line` |
| `zforge knowledge index`, `zforge knowledge get <ID…>` | Regenerate the knowledge index; read accepted knowledge items by ID, `--module` or `--grep` |
| `zforge onboard`, `zforge onboard status`, `zforge onboard review <file>` | Probe the project, see each knowledge file's state, send one for review |

Accepting, asking for changes, handing over and recording known baseline
failures are the user's decisions: the user types `zforge intake
accept|revise`, `zforge handover` and `zforge onboard accept|revise|baseline`
in a terminal. Never run them yourself.

