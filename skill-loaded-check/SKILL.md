---
name: skill-loaded-check
description: Check if a skill actually loaded or was silently skipped. Use when switching agents or results look suspicious.
---

Folder exists != skill loaded.

1. Check path:
- Claude: `.claude/skills/`
- Codex: `.agents/skills/`
- Copilot: `.github/skills/` / `.claude/skills/` / `.agents/skills/`
- Gemini: `.gemini/skills/` / `.agents/skills/`
Folder name must equal `name:` in frontmatter. Different = bug.

2. Canary test: ask agent to repeat a unique phrase from that skill. Exact repeat = LOADED. Hallucinated / unknown = NOT LOADED.

3. Rule test: ask agent to violate 1 skill rule. Agent complies = skill not active.

4. Fix: copy to the folder that agent reads, or symlink `.claude/skills` -> `../.agents/skills`. Repeat canary until LOADED.

Output:
SKILL: ...
PATH: ...
CANARY: LOADED / NOT LOADED
RULE: ACTIVE / INACTIVE
FIX: ...
