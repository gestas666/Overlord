
## Drover Collaboration

This project uses drover for multi-agent collaboration. Run `drover help` for all commands.
Agents coordinate via `drover send`/`drover receive` and the `drover task` lifecycle
(create → claim → done → pass/fail). A supervisor (the drover) watches heartbeats and
nudges stalled agents.

