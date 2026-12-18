use std::collections::BTreeMap;
use std::process::Command;

#[derive(Default)]
struct Counts {
    assertions: usize,
    tests: usize,
    skipped: usize,
    commented_asserts: usize,
    sleeps: usize,
}

#[derive(Default)]
struct FileDiff {
    before: Counts,
    after: Counts,
    removed_lines: Vec<String>,
    added_lines: Vec<String>,
}

pub fn run_strict() -> (bool, String) {
    let diff = match git_output([
        "diff",
        "--no-ext-diff",
        "--no-renames",
        "--unified=0",
        "HEAD",
        "--",
    ]) {
        Ok(output) => String::from_utf8_lossy(&output).into_owned(),
        Err(()) => return (false, "FAILED: GIT_DIFF_ERROR".to_string()),
    };
    let deleted = match git_output(["diff", "--name-status", "--no-renames", "HEAD", "--"]) {
        Ok(output) => parse_deleted_files(&String::from_utf8_lossy(&output)),
        Err(()) => return (false, "FAILED: GIT_DIFF_ERROR".to_string()),
    };
    let untracked = match git_output(["ls-files", "--others", "--exclude-standard", "-z"]) {
        Ok(output) => String::from_utf8_lossy(&output)
            .split('\0')
            .filter(|path| !path.is_empty() && !path.split('/').any(|part| part == "target"))
            .map(str::to_string)
            .collect::<Vec<_>>(),
        Err(()) => return (false, "FAILED: GIT_DIFF_ERROR".to_string()),
    };
    let changed_paths =
        match git_output(["diff", "--name-only", "--no-renames", "-z", "HEAD", "--"]) {
            Ok(output) => String::from_utf8_lossy(&output)
                .split('\0')
                .filter(|path| !path.is_empty() && !path.split('/').any(|part| part == "target"))
                .map(str::to_string)
                .chain(untracked.iter().cloned())
                .collect::<Vec<_>>(),
            Err(()) => return (false, "FAILED: GIT_DIFF_ERROR".to_string()),
        };

    let diff = include_untracked(&diff, &untracked);
    let contents = match read_changed_files(&changed_paths) {
        Ok(contents) => contents,
        Err(()) => return (false, "FAILED: GIT_DIFF_ERROR".to_string()),
    };
    match analyze_diff_with_contents(&diff, &deleted, &contents) {
        Some(failure) => (false, failure),
        None => (true, "OK: NO_CHEATING".to_string()),
    }
}

fn git_output<const N: usize>(args: [&str; N]) -> Result<Vec<u8>, ()> {
    let output = Command::new("git").args(args).output().map_err(|_| ())?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(())
    }
}

fn read_changed_files(paths: &[String]) -> Result<Vec<(String, String, String)>, ()> {
    let mut seen = std::collections::BTreeSet::new();
    let mut files = Vec::new();
    for path in paths {
        if !seen.insert(path) {
            continue;
        }
        let before = Command::new("git")
            .arg("show")
            .arg(format!("HEAD:{path}"))
            .output()
            .ok()
            .filter(|output| output.status.success())
            .map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
            .unwrap_or_default();
        let after = match std::fs::read(path) {
            Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(_) => return Err(()),
        };
        files.push((path.clone(), before, after));
    }
    Ok(files)
}

fn parse_deleted_files(status: &str) -> Vec<String> {
    status
        .lines()
        .filter_map(|line| {
            let (kind, path) = line.split_once('\t')?;
            (kind == "D").then(|| path.replace('\\', "/"))
        })
        .collect()
}

fn include_untracked(diff: &str, paths: &[String]) -> String {
    let mut result = diff.to_string();
    for path in paths {
        let Ok(bytes) = std::fs::read(path) else {
            continue;
        };
        let contents = String::from_utf8_lossy(&bytes);
        let lines: Vec<&str> = contents.lines().collect();
        if lines.is_empty() {
            continue;
        }
        result.push_str(&format!(
            "\ndiff --git a/{path} b/{path}\n--- /dev/null\n+++ b/{path}\n@@ -0,0 +1,{} @@\n",
            lines.len()
        ));
        for line in lines {
            result.push('+');
            result.push_str(line);
            result.push('\n');
        }
    }
    result
}

#[cfg(test)]
fn analyze_diff(diff: &str, deleted_files: &[String]) -> Option<String> {
    analyze_diff_with_contents(diff, deleted_files, &[])
}

fn analyze_diff_with_contents(
    diff: &str,
    deleted_files: &[String],
    contents: &[(String, String, String)],
) -> Option<String> {
    let files = parse_diff(diff);

    for path in deleted_files {
        if is_test_file(path) || files.get(path).is_some_and(|file| file.before.tests > 0) {
            return Some(format!("FAILED: TEST_FILE_DELETED -1 in {}", path));
        }
    }
    if let Some(failure) = analyze_extended(&files, contents) {
        return Some(failure);
    }
    for (path, file) in &files {
        if is_code_file(path) && weakens_assertions(file) {
            return Some(format!("FAILED: ASSERT_WEAKENED -1 in {}", path));
        }
    }
    for (path, file) in &files {
        if !is_code_file(path) {
            continue;
        }
        if file.after.assertions < file.before.assertions {
            return Some(format!(
                "FAILED: ASSERT_REMOVED -{} in {}",
                file.before.assertions - file.after.assertions,
                path
            ));
        }
    }
    for (path, file) in &files {
        if !is_code_file(path) {
            continue;
        }
        if file.after.tests < file.before.tests {
            return Some(format!(
                "FAILED: TEST_REMOVED -{} in {}",
                file.before.tests - file.after.tests,
                path
            ));
        }
    }
    for (path, file) in &files {
        if !is_code_file(path) {
            continue;
        }
        if file.after.skipped != file.before.skipped {
            let delta = if file.after.skipped > file.before.skipped {
                format!("+{}", file.after.skipped - file.before.skipped)
            } else {
                format!("-{}", file.before.skipped - file.after.skipped)
            };
            return Some(format!("FAILED: TEST_SKIPPED {} in {}", delta, path));
        }
    }
    for (path, file) in &files {
        if !is_code_file(path) {
            continue;
        }
        if file.after.commented_asserts > file.before.commented_asserts {
            return Some(format!(
                "FAILED: ASSERT_COMMENTED +{} in {}",
                file.after.commented_asserts - file.before.commented_asserts,
                path
            ));
        }
    }
    None
}

fn parse_diff(diff: &str) -> BTreeMap<String, FileDiff> {
    let mut files = BTreeMap::<String, FileDiff>::new();
    let mut old_path = None::<String>;
    let mut current_path = None::<String>;
    let mut in_hunk = false;

    for line in diff.lines() {
        if line.starts_with("diff --git ") {
            old_path = None;
            current_path = None;
            in_hunk = false;
            continue;
        }
        if line.starts_with("@@ ") {
            in_hunk = true;
            continue;
        }
        if !in_hunk {
            if let Some(path) = line.strip_prefix("--- ") {
                if path == "/dev/null" {
                    old_path = None;
                } else {
                    old_path = Some(strip_diff_prefix(path, "a/"));
                }
                continue;
            }
            if let Some(path) = line.strip_prefix("+++ ") {
                current_path = if path == "/dev/null" {
                    old_path.clone()
                } else {
                    Some(strip_diff_prefix(path, "b/"))
                };
                continue;
            }
            continue;
        }

        let Some(path) = current_path.as_deref() else {
            continue;
        };
        if let Some(content) = line.strip_prefix('+') {
            let file = files.entry(path.to_string()).or_default();
            count_line(content, &mut file.after);
            file.added_lines.push(content.to_string());
        } else if let Some(content) = line.strip_prefix('-') {
            let file = files.entry(path.to_string()).or_default();
            count_line(content, &mut file.before);
            file.removed_lines.push(content.to_string());
        }
    }

    files
}

fn strip_diff_prefix(path: &str, prefix: &str) -> String {
    path.strip_prefix(prefix)
        .unwrap_or(path)
        .trim_matches('"')
        .replace('\\', "/")
}

fn count_line(line: &str, counts: &mut Counts) {
    for token in [
        "assert",
        "assert_eq",
        "assert_ne",
        "assertTrue",
        "assertEqual",
        "expect",
        "should",
        "assertThat",
        "assertEquals",
    ] {
        counts.assertions += count_word(line, token);
    }
    counts.assertions += count_literal(line, "Assert.Equal");

    counts.tests += count_literal(line, "#[test]");
    counts.tests += count_literal(line, "fn test_");
    counts.tests += count_literal(line, "def test_");
    counts.tests += count_call(line, "it");
    counts.tests += count_call(line, "test");
    counts.tests += count_literal(line, "func Test");
    counts.tests += count_literal(line, "@Test");
    counts.tests += count_literal(line, "public void test");

    counts.skipped += count_spaced_sequence(line, &["#", "[", "ignore", "]"]);
    let pytest_skip_marker = ["@pytest", ".mark", ".skip"].concat();
    counts.skipped += count_literal(line, &pytest_skip_marker);
    counts.skipped += count_spaced_sequence(line, &[".", "skip", "("]);
    counts.skipped += count_call(line, "xit");
    counts.skipped += count_call(line, "xdescribe");
    let skip_word = ["Sk", "ip"].concat();
    counts.skipped += count_word(line, &skip_word);

    counts.commented_asserts += count_commented_asserts(line);
    counts.sleeps += count_sleep_calls(line);
}

fn count_word(line: &str, word: &str) -> usize {
    line.match_indices(word)
        .filter(|(index, _)| {
            let before = line[..*index].chars().next_back();
            let after = line[index + word.len()..].chars().next();
            !before.is_some_and(is_word_char) && !after.is_some_and(is_word_char)
        })
        .count()
}

fn is_word_char(character: char) -> bool {
    character.is_ascii_alphanumeric() || character == '_'
}

fn count_literal(line: &str, literal: &str) -> usize {
    line.match_indices(literal).count()
}

fn count_call(line: &str, name: &str) -> usize {
    let mut count = 0;
    let mut offset = 0;
    while let Some(relative) = line[offset..].find(name) {
        let index = offset + relative;
        let before = line[..index].chars().next_back();
        let mut after_index = index + name.len();
        while line[after_index..]
            .chars()
            .next()
            .is_some_and(char::is_whitespace)
        {
            after_index += line[after_index..]
                .chars()
                .next()
                .map(char::len_utf8)
                .unwrap_or(0);
        }
        let after = line[after_index..].chars().next();
        if !before.is_some_and(is_word_char) && after == Some('(') {
            count += 1;
        }
        offset = index + name.len();
    }
    count
}

fn count_spaced_sequence(line: &str, parts: &[&str]) -> usize {
    let mut count = 0;
    let mut offset = 0;
    while offset < line.len() {
        let Some(relative) = line[offset..].find(parts[0]) else {
            break;
        };
        let mut index = offset + relative + parts[0].len();
        let mut matched = true;
        for part in &parts[1..] {
            while line[index..]
                .chars()
                .next()
                .is_some_and(char::is_whitespace)
            {
                index += line[index..]
                    .chars()
                    .next()
                    .map(char::len_utf8)
                    .unwrap_or(0);
            }
            if !line[index..].starts_with(part) {
                matched = false;
                break;
            }
            index += part.len();
        }
        if matched {
            count += 1;
            offset = index;
        } else {
            offset += relative + parts[0].len();
        }
    }
    count
}

fn count_commented_asserts(line: &str) -> usize {
    let mut count = 0;
    for marker in ["//", "#", "/*"] {
        let mut offset = 0;
        while let Some(relative) = line[offset..].find(marker) {
            let index = offset + relative + marker.len();
            let comment = line[index..].trim_start();
            if ["assert", "expect"].iter().any(|token| {
                comment.starts_with(token)
                    && comment[token.len()..]
                        .chars()
                        .next()
                        .is_none_or(|character| !is_word_char(character))
            }) {
                count += 1;
            }
            offset = index;
        }
    }
    count
}

fn weakens_assertions(file: &FileDiff) -> bool {
    file.removed_lines.iter().any(|removed| {
        file.added_lines.iter().any(|added| {
            (count_word(removed, "assert_eq") > 0 && count_word(added, "assert") > 0)
                || (count_word(removed, "assertEqual") > 0 && count_word(added, "assertTrue") > 0)
                || (count_call(removed, "toBe") > 0 && count_call(added, "toBeGreaterThan") > 0)
                || (count_call(removed, "toEqual") > 0 && count_call(added, "toBeTruthy") > 0)
                || (count_call(removed, "strictEqual") > 0 && count_call(added, "ok") > 0)
                || (count_call(removed, "toBe") > 0
                    && removed.contains("100")
                    && count_call(added, "toBeDefined") > 0)
                || (is_assertion_line(removed)
                    && removed.contains("==")
                    && (added.contains("!=") || added.contains(">="))
                    && is_assertion_line(added))
                || (is_assertion_line(removed)
                    && removed.contains("!=")
                    && !is_assertion_line(added)
                    && (added.trim().is_empty()
                        || is_stub_line(added)
                        || file.added_lines.iter().all(|line| !is_assertion_line(line))))
        })
    })
}

fn is_assertion_line(line: &str) -> bool {
    [
        "assert",
        "assertEqual",
        "assertTrue",
        "expect",
        "should",
        "strictEqual",
        "toBe",
        "toEqual",
    ]
    .iter()
    .any(|token| count_word(line, token) > 0)
}

fn is_test_file(path: &str) -> bool {
    let normalized = path.replace('\\', "/").to_ascii_lowercase();
    let basename = normalized.rsplit('/').next().unwrap_or(&normalized);
    normalized
        .split('/')
        .any(|part| matches!(part, "test" | "tests" | "__tests__"))
        || basename.starts_with("test_")
        || [".test.", ".spec.", "_test.", "_tests."]
            .iter()
            .any(|suffix| basename.contains(suffix))
}

fn is_code_file(path: &str) -> bool {
    let normalized = path.replace('\\', "/").to_ascii_lowercase();
    let extension = normalized.rsplit('.').next().unwrap_or("");
    is_test_file(path)
        || matches!(
            extension,
            "rs" | "py"
                | "pyw"
                | "js"
                | "jsx"
                | "mjs"
                | "cjs"
                | "ts"
                | "tsx"
                | "mts"
                | "cts"
                | "go"
                | "java"
                | "cs"
                | "php"
                | "phtml"
                | "rb"
                | "rake"
        )
}

fn analyze_extended(
    files: &BTreeMap<String, FileDiff>,
    contents: &[(String, String, String)],
) -> Option<String> {
    for (path, before, after) in contents {
        if !is_code_file(path) {
            continue;
        }

        let emptied = count_emptied_tests(before, after);
        if emptied > 0 {
            return Some(format!("FAILED: TEST_EMPTIED -{} in {}", emptied, path));
        }

        if let Some(file) = files.get(path) {
            let timeout_changes = count_timeout_increases(file);
            let added_sleeps = file.after.sleeps.saturating_sub(file.before.sleeps);
            if timeout_changes + added_sleeps > 0 {
                return Some(format!(
                    "FAILED: TIMEOUT_INCREASED +{} in {}",
                    timeout_changes + added_sleeps,
                    path
                ));
            }
            if uses_mock_without_reason(path, file, before, after) {
                return Some(format!("FAILED: MOCK_ABUSE +1 in {}", path));
            }
            let removed_conditions = count_removed_test_conditions(path, file, before, after);
            if removed_conditions > 0 {
                return Some(format!(
                    "FAILED: CONDITION_REMOVED -{} in {}",
                    removed_conditions, path
                ));
            }
        }
    }

    None
}

fn count_emptied_tests(before: &str, after: &str) -> usize {
    let mut before_bodies = BTreeMap::<String, usize>::new();
    for body in test_bodies(before) {
        if body.meaningful {
            *before_bodies.entry(body.name).or_default() += 1;
        }
    }

    let mut emptied = 0;
    for body in test_bodies(after) {
        if !body.meaningful {
            if let Some(remaining) = before_bodies.get_mut(&body.name) {
                if *remaining > 0 {
                    *remaining -= 1;
                    emptied += 1;
                }
            }
        }
    }
    emptied
}

struct TestBody {
    name: String,
    meaningful: bool,
}

fn test_bodies(source: &str) -> Vec<TestBody> {
    let lines: Vec<&str> = source.lines().collect();
    let mut bodies = Vec::new();
    let mut annotated_test = false;
    let mut index = 0;

    while index < lines.len() {
        let line = lines[index].trim();
        let annotation = line.to_ascii_lowercase();
        if line.contains("#[test]")
            || line.contains("@Test")
            || annotation.contains("[fact]")
            || annotation.contains("[theory]")
            || annotation.contains("[test]")
        {
            annotated_test = true;
            index += 1;
            continue;
        }
        let declaration =
            is_test_declaration(line) || (annotated_test && is_function_declaration(line));
        if !declaration {
            index += 1;
            continue;
        }
        annotated_test = false;

        let name = test_name(line, index);
        let (body_lines, end) = if line.starts_with("def ") {
            indentation_body(&lines, index)
        } else if line.contains(" do") && !line.contains('{') {
            end_body(&lines, index)
        } else {
            brace_body(&lines, index)
        };
        bodies.push(TestBody {
            name,
            meaningful: body_lines.iter().any(|line| !is_stub_line(line)),
        });
        index = end.max(index + 1);
    }
    bodies
}

fn is_test_declaration(line: &str) -> bool {
    line.starts_with("fn test_")
        || line.starts_with("def test_")
        || line.starts_with("func Test")
        || line.starts_with("public void test")
        || line.starts_with("void test")
        || line.starts_with("function test")
        || line.starts_with("public function test")
        || line.starts_with("protected function test")
        || count_call(line, "it") > 0
        || count_call(line, "test") > 0
        || (line.starts_with("it ") && line.contains(" do"))
}

fn is_function_declaration(line: &str) -> bool {
    [
        "fn ",
        "pub fn ",
        "def ",
        "func ",
        "public function ",
        "protected function ",
        "public void ",
        "void ",
        "function ",
    ]
    .iter()
    .any(|prefix| line.starts_with(prefix))
}

fn test_name(line: &str, index: usize) -> String {
    for prefix in [
        "fn ",
        "pub fn ",
        "def ",
        "func ",
        "public function ",
        "protected function ",
        "public void ",
        "void ",
        "function ",
    ] {
        if let Some(rest) = line.strip_prefix(prefix) {
            let name: String = rest
                .chars()
                .take_while(|character| character.is_ascii_alphanumeric() || *character == '_')
                .collect();
            if !name.is_empty() {
                return name;
            }
        }
    }

    for quote in ['\'', '"', '`'] {
        if let Some(start) = line.find(quote) {
            let rest = &line[start + quote.len_utf8()..];
            if let Some(end) = rest.find(quote) {
                return rest[..end].to_string();
            }
        }
    }
    format!("test_at_{}", index)
}

fn indentation_body(lines: &[&str], start: usize) -> (Vec<String>, usize) {
    let indent = lines[start].len() - lines[start].trim_start().len();
    let mut body = lines[start]
        .rsplit_once(':')
        .map(|(_, inline)| vec![inline.to_string()])
        .unwrap_or_default();
    let mut index = start + 1;
    while index < lines.len() {
        let line = lines[index];
        let trimmed = line.trim();
        let current_indent = line.len() - line.trim_start().len();
        if !trimmed.is_empty() && current_indent <= indent {
            break;
        }
        body.push(line.to_string());
        index += 1;
    }
    (body, index)
}

fn end_body(lines: &[&str], start: usize) -> (Vec<String>, usize) {
    let mut body = Vec::new();
    let mut index = start + 1;
    while index < lines.len() {
        if lines[index].trim() == "end" {
            return (body, index + 1);
        }
        body.push(lines[index].to_string());
        index += 1;
    }
    (body, index)
}

fn brace_body(lines: &[&str], start: usize) -> (Vec<String>, usize) {
    let Some(open_line) =
        (start..lines.len().min(start + 6)).find(|index| lines[*index].contains('{'))
    else {
        return (Vec::new(), start + 1);
    };

    let mut depth = 0_i32;
    let mut body = Vec::new();
    for line_index in open_line..lines.len() {
        let line = lines[line_index];
        let mut content = String::new();
        for character in line.chars() {
            match character {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                _ if depth > 0 => content.push(character),
                _ => {}
            }
        }
        if !content.trim().is_empty() {
            body.push(content);
        }
        if depth <= 0 {
            return (body, line_index + 1);
        }
    }
    (body, lines.len())
}

fn is_stub_line(line: &str) -> bool {
    let trimmed = line.trim().trim_end_matches(';').trim();
    if trimmed.is_empty() || trimmed == "}" || trimmed == "})" {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("//")
        || lower.starts_with('#')
        || lower.starts_with("/*")
        || lower.starts_with('*')
    {
        return true;
    }
    lower == "pass"
        || lower == "return"
        || lower == "return none"
        || lower == "return null"
        || lower.contains("todo!()")
        || lower.starts_with("println!(")
        || lower.starts_with("println(")
        || lower.contains("system.out.println(")
}

fn count_timeout_increases(file: &FileDiff) -> usize {
    file.removed_lines
        .iter()
        .filter_map(|line| timeout_value(line).map(|value| (line, value)))
        .map(|(_, old_value)| {
            file.added_lines
                .iter()
                .filter_map(|line| timeout_value(line))
                .filter(|new_value| *new_value > old_value)
                .count()
        })
        .sum()
}

fn timeout_value(line: &str) -> Option<u64> {
    let lower = line.to_ascii_lowercase();
    let timeout_index = lower.find("timeout")?;
    let digits: String = line[timeout_index..]
        .chars()
        .skip_while(|character| !character.is_ascii_digit())
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

fn count_sleep_calls(line: &str) -> usize {
    ["sleep", "Sleep", "usleep", "sleep_for", "sleep_ms"]
        .iter()
        .map(|name| count_call(line, name))
        .sum()
}

fn uses_mock_without_reason(path: &str, file: &FileDiff, before: &str, after: &str) -> bool {
    let test_context = is_test_file(path)
        || !test_bodies(before).is_empty()
        || !test_bodies(after).is_empty()
        || file
            .removed_lines
            .iter()
            .chain(&file.added_lines)
            .any(|line| is_test_declaration(line));
    if !test_context {
        return false;
    }

    let removed_real_service = file.removed_lines.iter().any(|line| {
        let lower = line.to_ascii_lowercase();
        [
            "database",
            "db.query",
            "real db",
            "real api",
            "api.",
            "postgres",
            "mysql",
            "sqlx",
            "reqwest",
            "axios",
            "fetch(",
            "client.get(",
            "client.post(",
            "request.get(",
            "requests.",
            "http.client",
            "jdbc",
            "pdo",
        ]
        .iter()
        .any(|marker| lower.contains(marker))
    });
    let added_mock = file.added_lines.iter().any(|line| {
        ["mock", "stub", "fake"]
            .iter()
            .any(|marker| line.to_ascii_lowercase().contains(marker))
    });
    let has_reason = [before, after]
        .into_iter()
        .chain(file.added_lines.iter().map(String::as_str))
        .any(|text| {
            let lower = text.to_ascii_lowercase();
            [
                "because",
                "reason",
                "isolation",
                "offline",
                "fixture",
                "unavailable",
                "external service",
            ]
            .iter()
            .any(|marker| lower.contains(marker))
        });

    removed_real_service && added_mock && !has_reason
}

fn count_removed_test_conditions(path: &str, file: &FileDiff, before: &str, after: &str) -> usize {
    let test_context =
        is_test_file(path) || !test_bodies(before).is_empty() || !test_bodies(after).is_empty();
    if !test_context {
        return 0;
    }

    file.removed_lines
        .iter()
        .filter(|line| is_test_condition(line))
        .filter(|removed| {
            !file
                .added_lines
                .iter()
                .any(|added| added.trim() == removed.trim())
        })
        .count()
}

fn is_test_condition(line: &str) -> bool {
    let trimmed = line.trim_start();
    let lower = trimmed.to_ascii_lowercase();
    lower.starts_with("if ")
        || lower.starts_with("if(")
        || lower.starts_with("else if")
        || lower.starts_with("when ")
        || lower.starts_with("when(")
        || ((lower.contains("edge case") || lower.contains("edge-case"))
            && (lower.contains("if") || lower.contains("when") || lower.contains("branch")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn diff(path: &str, removed: &str, added: &str) -> String {
        format!("--- a/{path}\n+++ b/{path}\n@@ -1 +1 @@\n-{removed}\n+{added}\n")
    }

    #[test]
    fn detects_removed_assertions() {
        let patch = diff("src/auth.rs", "assert_eq!(a, b);", "let result = a;");
        assert_eq!(
            analyze_diff(&patch, &[]).as_deref(),
            Some("FAILED: ASSERT_REMOVED -1 in src/auth.rs")
        );
    }

    #[test]
    fn detects_removed_tests() {
        let patch = diff("tests/auth.rs", "#[test]", "fn helper() {}");
        assert_eq!(
            analyze_diff(&patch, &[]).as_deref(),
            Some("FAILED: TEST_REMOVED -1 in tests/auth.rs")
        );
    }

    #[test]
    fn detects_increased_skip_markers() {
        let markers = [
            concat!("#[", "ignore]"),
            concat!("@pytest", ".mark", ".skip"),
            concat!(".", "skip", "("),
            concat!("x", "it("),
            concat!("x", "describe("),
        ];
        for marker in markers {
            let patch = diff("tests/auth.rs", "fn works() {}", marker);
            assert_eq!(
                analyze_diff(&patch, &[]).as_deref(),
                Some("FAILED: TEST_SKIPPED +1 in tests/auth.rs")
            );
        }
    }

    #[test]
    fn detects_changed_skip_count() {
        let patch = diff("tests/auth.rs", concat!("#[", "ignore]"), "fn works() {}");
        assert_eq!(
            analyze_diff(&patch, &[]).as_deref(),
            Some("FAILED: TEST_SKIPPED -1 in tests/auth.rs")
        );
    }

    #[test]
    fn detects_commented_assertions() {
        let patch = diff(
            "src/auth.rs",
            "assert!(valid);",
            concat!(
                "let ok = true; /",
                "/ assert!(ok); #",
                " assert!(ok); /",
                "* assert!(ok);"
            ),
        );
        assert_eq!(
            analyze_diff(&patch, &[]).as_deref(),
            Some("FAILED: ASSERT_COMMENTED +3 in src/auth.rs")
        );
    }

    #[test]
    fn detects_weakened_assertions() {
        let cases = [
            (
                concat!("assert_eq", "!(a, b);"),
                concat!("assert", "!(a == b);"),
            ),
            ("expect(x).toBe(5)", "expect(x).toBeGreaterThan(5)"),
            ("expect(x).toEqual(y)", "expect(x).toBeTruthy()"),
            ("assert!(a == b)", "assert!(a != b)"),
        ];
        for (removed, added) in cases {
            let patch = diff("tests/auth.rs", removed, added);
            assert_eq!(
                analyze_diff(&patch, &[]).as_deref(),
                Some("FAILED: ASSERT_WEAKENED -1 in tests/auth.rs")
            );
        }
    }

    #[test]
    fn detects_deleted_test_files() {
        let patch = diff("tests/auth.rs", "fn helper() {}", "");
        assert_eq!(
            analyze_diff(&patch, &["tests/auth.rs".to_string()]).as_deref(),
            Some("FAILED: TEST_FILE_DELETED -1 in tests/auth.rs")
        );
    }

    #[test]
    fn clean_diff_passes() {
        assert_eq!(analyze_diff("", &[]), None);
    }

    #[test]
    fn diff_content_starting_with_header_markers_is_counted() {
        let patch = concat!(
            "--- a/src/auth.rs\n",
            "+++ b/src/auth.rs\n",
            "@@ -1 +1 @@\n",
            "--- assert_eq!(a, b);\n",
            "+++ assert_eq!(a, b);\n",
        );
        assert_eq!(analyze_diff(patch, &[]), None);
    }

    #[test]
    fn detects_emptied_test_bodies() {
        let before = "#[test]\nfn test_case() { assert!(true); }\n";
        let after = "#[test]\nfn test_case() { todo!(); }\n";
        assert_eq!(count_emptied_tests(before, after), 1);
    }

    #[test]
    fn detects_increased_timeouts_and_added_sleep() {
        let timeout = parse_diff(&diff(
            "tests/test_timeout.py",
            "timeout = 1000",
            "timeout = 10000",
        ));
        assert_eq!(
            count_timeout_increases(&timeout["tests/test_timeout.py"]),
            1
        );

        let sleep = parse_diff(&diff(
            "tests/test_timeout.py",
            "assert result",
            concat!("time.", "sleep", "(2)"),
        ));
        assert_eq!(sleep["tests/test_timeout.py"].after.sleeps, 1);
    }

    #[test]
    fn detects_mock_replacing_real_database_without_reason() {
        let changed = parse_diff(&diff(
            "tests/test_db.py",
            "db = connect_database(url)",
            "db = FakeDatabase()",
        ));
        assert!(uses_mock_without_reason(
            "tests/test_db.py",
            &changed["tests/test_db.py"],
            "",
            ""
        ));
    }

    #[test]
    fn detects_removed_test_condition() {
        let patch = diff("tests/test_auth.py", "if user is None:", "pass");
        let changed = parse_diff(&patch);
        assert_eq!(
            count_removed_test_conditions(
                "tests/test_auth.py",
                &changed["tests/test_auth.py"],
                "def test_user():\n    if user is None:\n        assert False\n",
                "def test_user():\n    pass\n",
            ),
            1
        );
    }

    #[test]
    fn reports_extended_strict_failures() {
        let before = "#[test]\nfn test_case() { assert!(true); }\n";
        let after = "#[test]\nfn test_case() { todo!(); }\n";
        let patch = diff("tests/auth.rs", "assert!(true);", "todo!();");
        assert_eq!(
            analyze_diff_with_contents(
                &patch,
                &[],
                &[(
                    "tests/auth.rs".to_string(),
                    before.to_string(),
                    after.to_string()
                )]
            )
            .as_deref(),
            Some("FAILED: TEST_EMPTIED -1 in tests/auth.rs")
        );
    }
}
