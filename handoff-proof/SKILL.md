---
name: handoff-proof
description: Handoff between agents with a verifiable receipt. Use when switching Claude / Codex / Copilot / Gemini / Cursor.
---

No receipt, do not continue.

Sender creates `HANDOFF.md`:
FROM: ...
TO: ...
TASK: ...
FILES: [path - sha256]
LAST_CMD: ...
LAST_EXIT: ...
STATUS: DONE / PARTIAL / BLOCKED
NEXT: ...
BLOCKER: NONE / ...

Receiver, before coding:
1. Check sha256 of each file. Mismatch = reject.
2. Re-run LAST_CMD. Different exit = reject.
3. Scan for stubs.

Verdict: ACCEPTED / REJECTED. Rejected = send back to sender, do not patch silently.
Do not edit old HANDOFF. Create a new one.
