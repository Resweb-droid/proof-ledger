use crate::{append_entry, load_entries, verify_chain, Entry, Status};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Default)]
struct Goal {
    done: Vec<String>,
    todo: Vec<String>,
    scope: Vec<String>,
}

pub fn run_drift(message: &str, goal_path: &Path, ledger_path: &Path) -> (bool, String) {
    let goal_text = match std::fs::read_to_string(goal_path) {
        Ok(text) => Some(text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => return (false, "DRIFT: GOAL_READ_FAILED".to_string()),
    };
    let entries = match load_entries(ledger_path) {
        Ok(entries) if verify_chain(&entries).ok => entries,
        Ok(_) | Err(_) => return (false, "DRIFT: LEDGER_INVALID".to_string()),
    };
    let changed_files = match changed_files() {
        Ok(files) => files,
        Err(()) => return (false, "DRIFT: GIT_DIFF_FAILED".to_string()),
    };

    let goal = goal_text.as_deref().map(parse_goal).unwrap_or_default();
    let drift = detect_drift(
        message,
        goal_text.is_some(),
        &goal,
        &entries,
        &changed_files,
    );
    let claim = format!("DRIFT_INPUT: {}", message.trim());
    let mut hasher = Sha256::new();
    hasher.update(message.as_bytes());
    let hash = format!("{:x}", hasher.finalize());
    let exit_code = i32::from(drift.is_some());
    if append_entry(
        ledger_path,
        timestamp(),
        "proof-drift".to_string(),
        claim,
        "proof drift".to_string(),
        exit_code,
        hash,
    )
    .is_err()
    {
        return (false, "DRIFT: LEDGER_WRITE_FAILED".to_string());
    }

    match drift {
        Some(output) => (false, output),
        None => (true, "OK: NO_DRIFT".to_string()),
    }
}

fn detect_drift(
    message: &str,
    goal_exists: bool,
    goal: &Goal,
    entries: &[Entry],
    changed_files: &[String],
) -> Option<String> {
    let lower = message.to_ascii_lowercase();

    if has_creation_verb(&lower) {
        for item in &goal.done {
            if contains_phrase(&lower, item) {
                return Some(format!("DRIFT: REDO - {} ALREADY DONE", item));
            }
        }
    }

    if has_done_word(&lower) {
        for item in &goal.todo {
            if contains_phrase(&lower, item) && !has_successful_proof(entries) {
                return Some(format!(
                    "DRIFT: FALSE_DONE - {} NOT VERIFIED. RUN proof verify.",
                    item
                ));
            }
        }
    }

    if let Some((item, old, new)) = find_contradiction(message, entries) {
        return Some(format!(
            "DRIFT: CONTRADICTION - {} WAS {} NOW {}. READ ledger.",
            item, old, new
        ));
    }

    if goal_exists && asks_for_context(&lower) {
        return Some("DRIFT: FORGOT - READ GOAL.md + HANDOFF.md. DO NOT ASK USER.".to_string());
    }

    if is_repeated_question(message, entries) {
        return Some("DRIFT: REPEAT - ANSWER IN ledger.jsonl.".to_string());
    }

    if !goal.scope.is_empty() {
        for path in changed_files {
            if !goal
                .scope
                .iter()
                .any(|scope| path_matches_scope(path, scope))
            {
                return Some(format!("DRIFT: WRONG_FILE - {} NOT IN GOAL.", path));
            }
        }
    }

    if claims_file_exists(&lower) {
        for path in claimed_files(message) {
            if !Path::new(&path).exists() {
                return Some(format!("DRIFT: HALLUCINATED_FILE - {} NOT FOUND.", path));
            }
        }
    }

    if let Some(command) = claimed_passed_command(message) {
        if !entries.iter().any(|entry| {
            entry.event.is_none()
                && entry.exit_code == 0
                && normalize(&entry.command) == normalize(&command)
        }) {
            return Some(format!(
                "DRIFT: HALLUCINATED_COMMAND - {} NO PROOF.",
                command
            ));
        }
    }

    None
}

fn parse_goal(text: &str) -> Goal {
    let mut goal = Goal::default();
    let mut section = "";

    for raw_line in text.lines() {
        let line = raw_line.trim();
        let heading = line.trim_start_matches('#').trim().to_ascii_lowercase();
        let (heading_name, inline_value) = heading
            .split_once(':')
            .map(|(name, value)| (name.trim(), value.trim()))
            .unwrap_or((heading.trim_end_matches(':'), ""));
        if heading_name == "done" {
            section = "done";
            if !inline_value.is_empty() {
                goal.done.push(inline_value.to_string());
            }
            continue;
        }
        if heading_name == "todo" || heading_name == "to do" {
            section = "todo";
            if !inline_value.is_empty() {
                goal.todo.push(inline_value.to_string());
            }
            continue;
        }
        if heading_name.contains("scope") || heading_name == "files" || heading_name == "in scope" {
            section = "scope";
            if !inline_value.is_empty() {
                goal.scope.extend(paths_in_text(inline_value));
            }
            continue;
        }

        let content = line
            .trim_start_matches(['-', '*', '+', ' '])
            .trim()
            .trim_start_matches("[x]")
            .trim_start_matches("[X]")
            .trim_start_matches("[ ]")
            .trim();
        if content.is_empty() {
            continue;
        }

        if line.to_ascii_lowercase().starts_with("- [x]")
            || line.to_ascii_lowercase().starts_with("* [x]")
        {
            goal.done.push(content.to_string());
        } else if line.starts_with("- [ ]") || line.starts_with("* [ ]") {
            goal.todo.push(content.to_string());
        } else {
            match section {
                "done" => goal.done.push(content.to_string()),
                "todo" => goal.todo.push(content.to_string()),
                "scope" => goal.scope.extend(paths_in_text(content)),
                _ => {}
            }
        }
    }

    goal.done.sort_by_key(|item| std::cmp::Reverse(item.len()));
    goal.todo.sort_by_key(|item| std::cmp::Reverse(item.len()));
    goal.scope.sort();
    goal.scope.dedup();
    goal
}

fn has_creation_verb(message: &str) -> bool {
    [
        "create", "created", "creating", "bikin", "add", "added", "adding", "buat", "membuat",
    ]
    .iter()
    .any(|verb| contains_word(message, verb))
}

fn has_done_word(message: &str) -> bool {
    [
        "done",
        "beres",
        "finished",
        "selesai",
        "complete",
        "completed",
    ]
    .iter()
    .any(|word| contains_word(message, word))
}

fn has_successful_proof(entries: &[Entry]) -> bool {
    entries.iter().any(|entry| {
        entry.event.is_none()
            && entry.exit_code == 0
            && entry.claim.to_ascii_uppercase().starts_with("VERIFIED:")
    })
}

fn find_contradiction(message: &str, entries: &[Entry]) -> Option<(String, String, String)> {
    let mut verified = Vec::new();
    for entry in entries {
        if entry.event.is_none()
            && (entry.status == Status::Approved
                || entry.claim.to_ascii_uppercase().starts_with("VERIFIED:"))
        {
            verified.extend(key_values(&entry.claim));
        }
    }
    let current = key_values(message);
    for (key, value) in current {
        if let Some((_, old)) = verified.iter().rev().find(|(old_key, _)| old_key == &key) {
            if normalize(old) != normalize(&value) {
                return Some((key, old.clone(), value));
            }
        }
    }
    None
}

fn key_values(text: &str) -> Vec<(String, String)> {
    let tokens: Vec<String> = text
        .split_whitespace()
        .map(|token| {
            token
                .trim_matches(|character: char| {
                    !character.is_ascii_alphanumeric() && !matches!(character, '_' | '-' | '=')
                })
                .to_string()
        })
        .filter(|token| !token.is_empty())
        .collect();
    let mut values = Vec::new();

    for (index, token) in tokens.iter().enumerate() {
        if let Some((key, value)) = token.split_once('=') {
            if !key.is_empty() && !value.is_empty() {
                values.push((key.to_ascii_lowercase(), value.to_string()));
            }
        }
        if index + 2 < tokens.len() && tokens[index + 1].eq_ignore_ascii_case("is") {
            values.push((
                tokens[index].to_ascii_lowercase(),
                tokens[index + 2].clone(),
            ));
        }
    }
    values
}

fn asks_for_context(message: &str) -> bool {
    [
        "what was the goal",
        "what was goal",
        "what did we do",
        "where are we",
    ]
    .iter()
    .any(|phrase| message.contains(phrase))
}

fn is_repeated_question(message: &str, entries: &[Entry]) -> bool {
    let questions = question_signatures(message);
    if questions.is_empty() {
        return false;
    }
    let previous: BTreeSet<String> = entries
        .iter()
        .filter(|entry| entry.event.is_none())
        .filter_map(|entry| entry.claim.strip_prefix("DRIFT_INPUT: "))
        .flat_map(question_signatures)
        .collect();
    let mut seen = BTreeSet::new();
    questions
        .iter()
        .any(|question| previous.contains(question) || !seen.insert(question.clone()))
}

fn question_signatures(message: &str) -> Vec<String> {
    message
        .split('?')
        .map(normalize)
        .filter(|question| !question.is_empty())
        .collect()
}

fn path_matches_scope(path: &str, scope: &str) -> bool {
    let path = path.replace('\\', "/");
    let scope = scope.trim().trim_matches('`').replace('\\', "/");
    if let Some(prefix) = scope.strip_suffix("**") {
        return path.starts_with(prefix.trim_end_matches('*'));
    }
    if let Some(prefix) = scope.strip_suffix('*') {
        return path.starts_with(prefix);
    }
    path == scope || path.starts_with(&format!("{}/", scope.trim_end_matches('/')))
}

fn claims_file_exists(message: &str) -> bool {
    ["exists", "created", "added", "wrote", "updated", "saved"]
        .iter()
        .any(|word| contains_word(message, word))
}

fn claimed_files(message: &str) -> Vec<String> {
    let mut paths = BTreeSet::new();
    let mut in_ticks = false;
    let mut ticked = String::new();

    for character in message.chars() {
        if character == '`' {
            if in_ticks {
                if looks_like_file(&ticked) {
                    paths.insert(ticked.trim().to_string());
                }
                ticked.clear();
            }
            in_ticks = !in_ticks;
        } else if in_ticks {
            ticked.push(character);
        }
    }

    for token in message.split_whitespace() {
        let candidate = token
            .trim_matches(|character: char| {
                matches!(
                    character,
                    '`' | '\'' | '"' | '(' | ')' | '[' | ']' | '{' | '}' | ',' | ':' | ';'
                )
            })
            .trim_end_matches('.');
        if looks_like_file(candidate) {
            paths.insert(candidate.to_string());
        }
    }
    paths.into_iter().collect()
}

fn looks_like_file(candidate: &str) -> bool {
    let candidate = candidate.trim();
    [
        ".rs", ".py", ".js", ".jsx", ".ts", ".tsx", ".go", ".java", ".cs", ".php", ".rb", ".md",
        ".toml", ".json", ".yaml", ".yml",
    ]
    .iter()
    .any(|extension| candidate.ends_with(extension))
}

fn claimed_passed_command(message: &str) -> Option<String> {
    let lower = message.to_ascii_lowercase();
    if !["passed", "succeeded", "verified", "green"]
        .iter()
        .any(|word| contains_word(&lower, word))
    {
        return None;
    }

    for candidate in backtick_contents(message) {
        if is_test_command(&candidate)
            || (candidate.split_whitespace().count() > 1 && !looks_like_file(&candidate))
        {
            return Some(candidate);
        }
    }
    for command in [
        "cargo test",
        "npm test",
        "pytest",
        "go test",
        "make test",
        "bun test",
        "pnpm test",
        "yarn test",
    ] {
        if let Some(index) = lower.find(command) {
            let rest = &message[index..];
            let lower_rest = rest.to_ascii_lowercase();
            let end = [" passed", " succeeded", " verified", " green"]
                .iter()
                .filter_map(|ending| lower_rest.find(ending))
                .min()
                .unwrap_or(rest.len());
            let candidate = rest[..end]
                .trim()
                .trim_matches(|character: char| matches!(character, '`' | '\'' | '"' | '.' | ','));
            if is_test_command(candidate) {
                return Some(candidate.to_string());
            }
        }
    }
    None
}

fn backtick_contents(message: &str) -> Vec<String> {
    let mut result = Vec::new();
    let mut ticked = false;
    let mut current = String::new();
    for character in message.chars() {
        if character == '`' {
            if ticked && !current.trim().is_empty() {
                result.push(current.trim().to_string());
            }
            ticked = !ticked;
            current.clear();
        } else if ticked {
            current.push(character);
        }
    }
    result
}

fn is_test_command(command: &str) -> bool {
    [
        "cargo test",
        "npm test",
        "pytest",
        "go test",
        "make test",
        "bun test",
        "pnpm test",
        "yarn test",
    ]
    .iter()
    .any(|prefix| command == *prefix || command.starts_with(&format!("{prefix} ")))
}

fn changed_files() -> Result<Vec<String>, ()> {
    let tracked = Command::new("git")
        .args(["diff", "--name-only", "--no-renames", "-z", "HEAD", "--"])
        .output()
        .map_err(|_| ())?;
    if !tracked.status.success() {
        return Err(());
    }
    let mut paths: Vec<String> = String::from_utf8_lossy(&tracked.stdout)
        .split('\0')
        .filter(|path| !path.is_empty() && !is_internal_file(path))
        .map(str::to_string)
        .collect();
    let untracked = Command::new("git")
        .args(["ls-files", "--others", "--exclude-standard", "-z"])
        .output()
        .map_err(|_| ())?;
    if !untracked.status.success() {
        return Err(());
    }
    paths.extend(
        String::from_utf8_lossy(&untracked.stdout)
            .split('\0')
            .filter(|path| !path.is_empty() && !is_internal_file(path))
            .map(str::to_string),
    );
    paths.sort();
    paths.dedup();
    Ok(paths)
}

fn is_internal_file(path: &str) -> bool {
    path.replace('\\', "/") == ".proof-ledger/ledger.jsonl"
        || path.split(['/', '\\']).any(|part| part == "target")
}

fn paths_in_text(text: &str) -> Vec<String> {
    let mut paths = Vec::new();
    let mut current = String::new();
    for character in text.chars().chain(std::iter::once(' ')) {
        if character.is_whitespace() || matches!(character, ',' | ';' | ')') {
            let candidate = current
                .trim_matches('`')
                .trim_end_matches(|character: char| matches!(character, '.' | ':' | ','));
            if looks_like_file(candidate) || candidate.contains('/') {
                paths.push(candidate.to_string());
            }
            current.clear();
        } else {
            current.push(character);
        }
    }
    paths
}

fn contains_phrase(text: &str, phrase: &str) -> bool {
    let phrase = normalize(phrase);
    !phrase.is_empty() && normalize(text).contains(&phrase)
}

fn contains_word(text: &str, word: &str) -> bool {
    text.split(|character: char| !character.is_ascii_alphanumeric())
        .any(|part| part.eq_ignore_ascii_case(word))
}

fn normalize(text: &str) -> String {
    text.to_ascii_lowercase()
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() {
                character
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn timestamp() -> String {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(elapsed) => format!("unix-ms:{}", elapsed.as_millis()),
        Err(_) => "unix-ms:0".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn goal() -> Goal {
        parse_goal("## DONE\n- login flow\n## TODO\n- anti-cheat\n## Scope\n- src/main.rs\n")
    }

    #[test]
    fn detects_redo_and_false_done() {
        let goal = goal();
        assert!(
            detect_drift("Create login flow again", true, &goal, &[], &[])
                .unwrap()
                .starts_with("DRIFT: REDO")
        );
        assert!(detect_drift("anti-cheat is done", true, &goal, &[], &[])
            .unwrap()
            .starts_with("DRIFT: FALSE_DONE"));
    }

    #[test]
    fn detects_forgot_context_and_repeat_question() {
        let goal = goal();
        assert!(detect_drift("What was the goal?", true, &goal, &[], &[])
            .unwrap()
            .starts_with("DRIFT: FORGOT"));
        let prior = Entry {
            seq: 1,
            timestamp: String::new(),
            agent_id: "proof-drift".to_string(),
            claim: "DRIFT_INPUT: where are we?".to_string(),
            command: "proof drift".to_string(),
            exit_code: 0,
            sha256_output: String::new(),
            status: Status::Pending,
            approved_by: None,
            reject_reason: None,
            event: None,
            prev_hash: "GENESIS".to_string(),
            entry_hash: String::new(),
        };
        assert!(detect_drift("where are we?", false, &goal, &[prior], &[])
            .unwrap()
            .starts_with("DRIFT: REPEAT"));
    }

    #[test]
    fn detects_wrong_file_and_hallucinations() {
        let goal = goal();
        assert!(detect_drift(
            "updated src/other.rs",
            true,
            &goal,
            &[],
            &["src/other.rs".to_string()]
        )
        .unwrap()
        .starts_with("DRIFT: WRONG_FILE"));
        assert!(detect_drift("created `missing.rs`", true, &goal, &[], &[])
            .unwrap()
            .starts_with("DRIFT: HALLUCINATED_FILE"));
        assert!(detect_drift("`cargo test` passed", true, &goal, &[], &[])
            .unwrap()
            .starts_with("DRIFT: HALLUCINATED_COMMAND"));
    }

    #[test]
    fn detects_contradictions_and_accepts_verified_todo() {
        let goal = goal();
        let verified = Entry {
            seq: 1,
            timestamp: String::new(),
            agent_id: "proof-verify".to_string(),
            claim: "VERIFIED: version=1".to_string(),
            command: "cargo test".to_string(),
            exit_code: 0,
            sha256_output: String::new(),
            status: Status::Pending,
            approved_by: None,
            reject_reason: None,
            event: None,
            prev_hash: "GENESIS".to_string(),
            entry_hash: String::new(),
        };
        assert!(
            detect_drift("version=2", true, &goal, &[verified.clone()], &[])
                .unwrap()
                .starts_with("DRIFT: CONTRADICTION")
        );
        assert_eq!(
            detect_drift("anti-cheat is done", true, &goal, &[verified.clone()], &[]),
            None
        );
        assert_eq!(
            detect_drift("`cargo test` passed", true, &goal, &[verified], &[]),
            None
        );
    }
}
