---
name: proof-verify
description: Prove a done claim. Use when any agent says done / beres / finished / selesai.
---
1. Run proof drift. If DRIFT, stop, read ledger.jsonl line shown.
2. Run proof anti-cheat --strict. If FAILED, stop.
3. Run proof verify <command>. If FAILED, stop.
4. Only if all 3 OK, claim done.
5. Never claim done from memory. Always from proof.
