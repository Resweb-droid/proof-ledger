---
name: handoff-proof
description: Handoff between Claude / Codex / Copilot / Gemini / Cursor with verifiable receipt.
---
1. Run proof drift before handoff. If DRIFT, fix first.
2. Run proof verify on last claim. If FAILED, do not handoff.
3. Write HANDOFF.md max 10 lines: GOAL, DONE, NEXT, LAST_VERIFIED.
4. Next agent reads HANDOFF.md + ledger.jsonl only. Do not re-read full workflow. If agent forgets, run proof drift.
