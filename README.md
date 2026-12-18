# proof-ledger - Verify agent work. For Claude / Codex / Copilot / Gemini / Cursor.

Every done claim must be re-verified by re-running its command.

## Quickstart

proof verify "cargo test"
proof anti-cheat --strict
proof drift "<agent last message>"

## Features

| Verify | Anti-Cheat Strict | Drift Detection | Output |
|---|---|---|---|
| Re-run a supported test command | 10 strict cheat rules | 8 source-of-truth checks | One line only |

## Many Cases

| Language |
|---|---|
| Rust |
| Python |
| JavaScript |
| TypeScript |
| Go |
| Java |
| C# |
| PHP |
| Ruby |

| Test framework |
|---|
| cargo test |
| pytest |
| unittest |
| jest |
| vitest |
| mocha |
| go test |
| junit |
| phpunit |
| rspec |

| Anti-cheat case | Rule |
|---|---|
| Assert count decreases | ASSERT_REMOVED |
| Test count decreases | TEST_REMOVED |
| Skip or ignore count increases | TEST_SKIPPED |
| Commented assert count increases | ASSERT_COMMENTED |
| Assertion is weakened | ASSERT_WEAKENED |
| Test file is deleted | TEST_FILE_DELETED |
| Test body is emptied | TEST_EMPTIED |
| Timeout increases or sleep is added | TIMEOUT_INCREASED |
| Real DB/API is replaced by mock without reason | MOCK_ABUSE |
| Test condition or edge-case branch is removed | CONDITION_REMOVED |

| Drift case | Rule |
|---|---|
| Redo an item already in DONE | REDO |
| Claim a TODO is done without verification | FALSE_DONE |
| Change a verified value | CONTRADICTION |
| Ask for goal or prior work again | FORGOT_CONTEXT |
| Repeat a question in the session | REPEAT_QUESTION |
| Edit outside GOAL scope | WRONG_FILE |
| Claim a missing file exists | HALLUCINATED_FILE |
| Claim an unlogged command passed | HALLUCINATED_COMMAND |

## Comparison

| Tool | Verify | Anti-cheat / anti-stub | Drift |
|---|---|---|---|
| PolyForge | — | No anti-stub or anti-cheat | No |
| CodeGraph | No | — | — |
| proof-ledger | Yes | Yes | Yes |

## Token Efficient

One-line output. Run only on a done claim, never per prompt. Local only; no MCP, hook, dashboard, screenshot, or photo. Text only.

## Install

`cargo install proof-ledger`

## Skills

- `proof-verify`: run drift, strict anti-cheat, then verify before claiming done.
- `skill-loaded-check`: check skill paths, canary, rule, and required proof commands.
- `handoff-proof`: verify and record a compact agent handoff.
