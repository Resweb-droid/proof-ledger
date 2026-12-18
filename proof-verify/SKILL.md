---
name: proof-verify
description: Prove a 'done' claim by re-running its command. Use whenever any agent claims it finished work.
---

Do not trust claims. Verify.

1. Ask for command, changed files, expected output. Cannot answer = reject.
2. Scan for stubs first: `todo!()`, `TODO`, `pass`, `NotImplemented`, empty function, `return []` / `return ""` without reason. Found 1 = STUB.
3. Run the command yourself. Do not use agent logs.
4. Record: command, exit_code, sha256 of stdout + output files, `git status`.
5. Verdict:
- VERIFIED: exit 0 + hash matches + file exists + no stub
- FAILED: exit != 0 / hash mismatch / file missing
- STUB: placeholder exists, even if tests pass

Output:
CLAIM: ...
COMMAND: ...
EXIT: ...
HASH: ...
STUB: CLEAN / STUB - [file]
VERDICT: ...
