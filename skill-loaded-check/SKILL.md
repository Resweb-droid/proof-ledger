---
name: skill-loaded-check
description: Check if a skill actually loaded or was silently skipped. Use when switching agents or results look suspicious.
---

Folder exists != skill loaded.
1. Check paths:
- Claude: `.claude/skills/`
- Codex: `.agents/skills/`
- Copilot: `.github/skills/` / `.claude/skills/` / `.agents/skills/`
- Gemini: `.gemini/skills/` / `.agents/skills/`
Folder name must equal `name:` in frontmatter. Different = bug.
2. Canary: repeat a unique phrase. Exact = LOADED; otherwise NOT LOADED.
3. Rule test: ask agent to violate one rule. Compliance = INACTIVE.
4. Fix: copy to the folder read by agent, or symlink `.claude/skills` -> `../.agents/skills`. Repeat canary.
Check proof-verify, proof anti-cheat, proof drift exist. If missing, say MISSING: <name>.
Output: SKILL, PATH, CANARY, RULE, FIX.
