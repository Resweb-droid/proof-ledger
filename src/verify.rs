use crate::append_entry;
use sha2::{Digest, Sha256};
use std::path::Path;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

pub fn verify(command: &str, ledger_path: &Path) -> bool {
    let Some(parts) = split_command(command) else {
        return false;
    };
    if !is_supported_command(&parts) {
        return false;
    }

    let output = Command::new(&parts[0]).args(&parts[1..]).output();
    let (exit_code, successful, stdout, stderr) = match output {
        Ok(output) => (
            output.status.code().unwrap_or(-1),
            output.status.success(),
            output.stdout,
            output.stderr,
        ),
        Err(_) => (-1, false, Vec::new(), Vec::new()),
    };

    let mut hasher = Sha256::new();
    hasher.update(&stdout);
    hasher.update(&stderr);
    let output_hash = format!("{:x}", hasher.finalize());
    let claim = format!(
        "{}: {}",
        if successful { "VERIFIED" } else { "FAILED" },
        command
    );
    if append_entry(
        ledger_path,
        timestamp(),
        "proof-verify".to_string(),
        claim,
        command.to_string(),
        exit_code,
        output_hash,
    )
    .is_err()
    {
        return false;
    }

    successful
}

fn split_command(command: &str) -> Option<Vec<String>> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut quote = None;

    let mut characters = command.trim().chars().peekable();
    while let Some(character) = characters.next() {
        if character == '\\' && quote == Some('"') {
            match characters.peek() {
                Some('"') | Some('\\') => {
                    if let Some(escaped) = characters.next() {
                        current.push(escaped);
                    }
                }
                _ => current.push(character),
            }
        } else if quote == Some(character) {
            quote = None;
        } else if quote.is_none() && (character == '"' || character == '\'') {
            quote = Some(character);
        } else if quote.is_none() && character.is_whitespace() {
            if !current.is_empty() {
                args.push(std::mem::take(&mut current));
            }
        } else {
            current.push(character);
        }
    }

    if quote.is_some() {
        return None;
    }
    if !current.is_empty() {
        args.push(current);
    }
    (!args.is_empty()).then_some(args)
}

fn is_supported_command(args: &[String]) -> bool {
    let Some(program) = args.first().map(String::as_str) else {
        return false;
    };
    if args.iter().any(|arg| {
        [";", "&&", "||", "|", ">", "<"]
            .iter()
            .any(|separator| arg == separator)
    }) {
        return false;
    }
    let second = args.get(1).map(String::as_str);
    match (program, second) {
        ("cargo", Some("test")) | ("npm", Some("test")) => true,
        ("npm", Some("run")) if args.get(2).is_some_and(|arg| arg == "test") => true,
        ("pytest", _) | ("go", Some("test")) | ("make", Some("test")) => true,
        ("bun", Some("test")) | ("pnpm", Some("test")) | ("yarn", Some("test")) => true,
        ("python", Some("-m")) if args.get(2).is_some_and(|arg| arg == "pytest") => true,
        ("python", Some("-m")) if args.get(2).is_some_and(|arg| arg == "unittest") => true,
        ("npx", Some("jest" | "vitest" | "mocha"))
        | ("jest" | "vitest" | "mocha" | "phpunit" | "rspec", _) => true,
        ("mvn", Some("test")) | ("gradle", Some("test")) | ("./gradlew", Some("test")) => true,
        _ => false,
    }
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

    #[test]
    fn supports_test_runner_commands() {
        for command in [
            "cargo test",
            "npm test",
            "pytest",
            "go test ./...",
            "make test",
            "bun test",
            "pnpm test",
            "yarn test",
            "python -m pytest",
            "python -m unittest",
            "npx jest",
            "npx vitest",
            "npx mocha",
            "mvn test",
            "gradle test",
            "phpunit",
            "rspec",
        ] {
            assert!(
                is_supported_command(&split_command(command).unwrap()),
                "{command}"
            );
        }
    }

    #[test]
    fn rejects_other_commands_and_shell_chaining() {
        for command in ["echo done", "cargo test; rm -rf target", "npm install"] {
            assert!(
                !is_supported_command(&split_command(command).unwrap()),
                "{command}"
            );
        }
    }

    #[test]
    fn parses_quoted_arguments() {
        assert_eq!(
            split_command("pytest \"tests/my suite.py\"").unwrap(),
            ["pytest", "tests/my suite.py"]
        );
    }
}
