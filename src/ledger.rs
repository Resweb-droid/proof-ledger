use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

#[path = "anti_cheat.rs"]
pub mod anti_cheat;
#[path = "drift.rs"]
pub mod drift;
#[path = "verify.rs"]
pub mod verify;

pub const GENESIS_HASH: &str = "GENESIS";

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum Status {
    #[default]
    Pending,
    Approved,
    Rejected,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum LedgerEvent {
    Approve {
        entry_id: u64,
        approved_by: String,
    },
    Reject {
        entry_id: u64,
        approved_by: String,
        reason: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Entry {
    pub seq: u64,
    pub timestamp: String,
    pub agent_id: String,
    pub claim: String,
    pub command: String,
    pub exit_code: i32,
    pub sha256_output: String,
    #[serde(default)]
    pub status: Status,
    #[serde(default)]
    pub approved_by: Option<String>,
    #[serde(default)]
    pub reject_reason: Option<String>,
    #[serde(default)]
    pub event: Option<LedgerEvent>,
    pub prev_hash: String,
    pub entry_hash: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChainReport {
    pub ok: bool,
    pub entries: usize,
    pub last_hash: String,
    pub reason: Option<String>,
}

pub fn compute_entry_hash(entry: &Entry) -> String {
    let mut hasher = Sha256::new();
    let fields = [
        entry.seq.to_string(),
        entry.timestamp.clone(),
        entry.agent_id.clone(),
        entry.claim.clone(),
        entry.command.clone(),
        entry.exit_code.to_string(),
        entry.sha256_output.clone(),
        entry.prev_hash.clone(),
    ];
    let event_fields: Vec<String> = match &entry.event {
        Some(LedgerEvent::Approve {
            entry_id,
            approved_by,
        }) => vec![
            "Approve".to_string(),
            entry_id.to_string(),
            approved_by.clone(),
        ],
        Some(LedgerEvent::Reject {
            entry_id,
            approved_by,
            reason,
        }) => vec![
            "Reject".to_string(),
            entry_id.to_string(),
            approved_by.clone(),
            reason.clone(),
        ],
        None => Vec::new(),
    };
    for field in fields.into_iter().chain(event_fields) {
        let bytes = field.as_bytes();
        hasher.update((bytes.len() as u64).to_le_bytes());
        hasher.update(bytes);
    }

    format!("{:x}", hasher.finalize())
}

pub fn load_entries(path: &Path) -> Result<Vec<Entry>, String> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Vec::new());
        }
        Err(error) => {
            return Err(format!(
                "failed to open ledger {}: {}",
                path.display(),
                error
            ));
        }
    };

    let mut entries = Vec::new();
    for (index, line) in BufReader::new(file).lines().enumerate() {
        let line = line.map_err(|error| format!("failed to read line {}: {}", index + 1, error))?;
        if line.trim().is_empty() {
            return Err(format!("empty line at {}", index + 1));
        }
        let entry = serde_json::from_str(&line)
            .map_err(|error| format!("invalid JSON at line {}: {}", index + 1, error))?;
        entries.push(entry);
    }

    apply_events(entries)
}

pub fn append_entry(
    path: &Path,
    timestamp: String,
    agent_id: String,
    claim: String,
    command: String,
    exit_code: i32,
    sha256_output: String,
) -> Result<Entry, String> {
    if claim.trim().is_empty() || command.trim().is_empty() {
        return Err("claim and command must not be empty".to_string());
    }

    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent)
            .map_err(|error| format!("failed to create ledger directory: {}", error))?;
    }

    let existing = load_entries(path)?;
    let report = verify_chain(&existing);
    if !report.ok {
        let reason = report.reason.unwrap_or_else(|| "unknown".to_string());
        return Err(format!("append rejected: broken chain ({})", reason));
    }

    let (seq, prev_hash) = match existing.last() {
        Some(last) => (
            last.seq
                .checked_add(1)
                .ok_or_else(|| "append rejected: sequence number overflow".to_string())?,
            last.entry_hash.clone(),
        ),
        None => (1, GENESIS_HASH.to_string()),
    };

    let mut entry = Entry {
        seq,
        timestamp,
        agent_id,
        claim,
        command,
        exit_code,
        sha256_output,
        status: Status::Pending,
        approved_by: None,
        reject_reason: None,
        event: None,
        prev_hash,
        entry_hash: String::new(),
    };
    entry.entry_hash = compute_entry_hash(&entry);

    append_record(path, &entry)?;
    Ok(entry)
}

pub fn approve(path: &Path, entry_id: u64, human_name: String) -> Result<Entry, String> {
    append_decision(
        path,
        entry_id,
        human_name.clone(),
        LedgerEvent::Approve {
            entry_id,
            approved_by: human_name,
        },
    )
}

pub fn reject(
    path: &Path,
    entry_id: u64,
    human_name: String,
    reason: String,
) -> Result<Entry, String> {
    append_decision(
        path,
        entry_id,
        human_name.clone(),
        LedgerEvent::Reject {
            entry_id,
            approved_by: human_name,
            reason,
        },
    )
}

pub fn can_use(path: &Path, entry_id: u64) -> bool {
    let Ok(entries) = load_entries(path) else {
        return false;
    };
    if !verify_chain(&entries).ok {
        return false;
    }

    entries
        .iter()
        .find(|entry| entry.seq == entry_id && entry.event.is_none())
        .is_some_and(|entry| entry.status == Status::Approved)
}

fn append_decision(
    path: &Path,
    entry_id: u64,
    human_name: String,
    event: LedgerEvent,
) -> Result<Entry, String> {
    let mut entries = load_entries(path)?;
    let report = verify_chain(&entries);
    if !report.ok {
        let reason = report.reason.unwrap_or_else(|| "unknown".to_string());
        return Err(format!("decision rejected: broken chain ({})", reason));
    }

    let target = entries
        .iter()
        .find(|entry| entry.seq == entry_id && entry.event.is_none())
        .ok_or_else(|| format!("entry {} not found", entry_id))?;
    if target.status != Status::Pending {
        return Err(format!("entry {} is already {:?}", entry_id, target.status));
    }
    validate_human(&human_name, &target.agent_id)?;

    let (status, approved_by, reject_reason) = match &event {
        LedgerEvent::Approve { .. } => (Status::Approved, Some(human_name.clone()), None),
        LedgerEvent::Reject { reason, .. } => {
            if reason.trim().is_empty() {
                return Err("rejection reason must not be empty".to_string());
            }
            (
                Status::Rejected,
                Some(human_name.clone()),
                Some(reason.clone()),
            )
        }
    };
    let (seq, prev_hash) = match entries.last() {
        Some(last) => (
            last.seq
                .checked_add(1)
                .ok_or_else(|| "append rejected: sequence number overflow".to_string())?,
            last.entry_hash.clone(),
        ),
        None => return Err(format!("entry {} not found", entry_id)),
    };

    let mut record = Entry {
        seq,
        timestamp: event_timestamp()?,
        agent_id: human_name,
        claim: String::new(),
        command: String::new(),
        exit_code: 0,
        sha256_output: String::new(),
        status,
        approved_by,
        reject_reason,
        event: Some(event),
        prev_hash,
        entry_hash: String::new(),
    };
    record.entry_hash = compute_entry_hash(&record);
    append_record(path, &record)?;

    let target = entries
        .iter_mut()
        .find(|entry| entry.seq == entry_id && entry.event.is_none())
        .ok_or_else(|| format!("entry {} not found after decision", entry_id))?;
    target.status = status;
    target.approved_by = Some(record.agent_id);
    target.reject_reason = record.reject_reason;
    Ok(target.clone())
}

fn validate_human(human_name: &str, agent_id: &str) -> Result<(), String> {
    let human_name = human_name.trim();
    if human_name.is_empty() {
        return Err("human name must not be empty".to_string());
    }
    if human_name.eq_ignore_ascii_case(agent_id.trim()) {
        return Err("an AI agent cannot approve or reject its own entry".to_string());
    }
    Ok(())
}

fn event_timestamp() -> Result<String, String> {
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| format!("failed to read system time: {}", error))?;
    Ok(format!("unix-ms:{}", elapsed.as_millis()))
}

fn append_record(path: &Path, entry: &Entry) -> Result<(), String> {
    let mut serialized = serde_json::to_string(&entry)
        .map_err(|error| format!("failed to serialize entry: {}", error))?;
    serialized.push('\n');

    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|error| format!("failed to open ledger for append: {}", error))?;
    file.write_all(serialized.as_bytes())
        .map_err(|error| format!("failed to write entry: {}", error))?;
    file.sync_data()
        .map_err(|error| format!("failed to sync ledger: {}", error))?;

    Ok(())
}

fn apply_events(mut entries: Vec<Entry>) -> Result<Vec<Entry>, String> {
    for index in 0..entries.len() {
        let event = entries[index].event.clone();
        match event {
            None => {
                if entries[index].status != Status::Pending
                    || entries[index].approved_by.is_some()
                    || entries[index].reject_reason.is_some()
                {
                    return Err(format!(
                        "invalid initial status on entry {}",
                        entries[index].seq
                    ));
                }
            }
            Some(LedgerEvent::Approve {
                entry_id,
                approved_by,
            }) => {
                validate_decision_record(&entries[index], Status::Approved, &approved_by, None)?;
                let target = entries[..index]
                    .iter_mut()
                    .find(|entry| entry.seq == entry_id && entry.event.is_none())
                    .ok_or_else(|| format!("approval references missing entry {}", entry_id))?;
                if target.status != Status::Pending {
                    return Err(format!("entry {} has multiple decisions", entry_id));
                }
                validate_human(&approved_by, &target.agent_id)?;
                target.status = Status::Approved;
                target.approved_by = Some(approved_by);
            }
            Some(LedgerEvent::Reject {
                entry_id,
                approved_by,
                reason,
            }) => {
                validate_decision_record(
                    &entries[index],
                    Status::Rejected,
                    &approved_by,
                    Some(&reason),
                )?;
                if reason.trim().is_empty() {
                    return Err(format!("rejection for entry {} has no reason", entry_id));
                }
                let target = entries[..index]
                    .iter_mut()
                    .find(|entry| entry.seq == entry_id && entry.event.is_none())
                    .ok_or_else(|| format!("rejection references missing entry {}", entry_id))?;
                if target.status != Status::Pending {
                    return Err(format!("entry {} has multiple decisions", entry_id));
                }
                validate_human(&approved_by, &target.agent_id)?;
                target.status = Status::Rejected;
                target.approved_by = Some(approved_by);
                target.reject_reason = Some(reason);
            }
        }
    }

    Ok(entries)
}

fn validate_decision_record(
    record: &Entry,
    expected_status: Status,
    approved_by: &str,
    reject_reason: Option<&str>,
) -> Result<(), String> {
    if record.status != expected_status
        || record.approved_by.as_deref() != Some(approved_by)
        || record.reject_reason.as_deref() != reject_reason
    {
        return Err(format!(
            "invalid decision record at sequence {}",
            record.seq
        ));
    }
    Ok(())
}

pub fn verify_chain(entries: &[Entry]) -> ChainReport {
    let mut expected_prev = GENESIS_HASH.to_string();

    for (index, entry) in entries.iter().enumerate() {
        let expected_seq = match u64::try_from(index).ok().and_then(|n| n.checked_add(1)) {
            Some(seq) => seq,
            None => {
                return ChainReport {
                    ok: false,
                    entries: entries.len(),
                    last_hash: entry.entry_hash.clone(),
                    reason: Some("sequence number overflow".to_string()),
                };
            }
        };
        if entry.seq != expected_seq {
            return ChainReport {
                ok: false,
                entries: entries.len(),
                last_hash: entry.entry_hash.clone(),
                reason: Some(format!(
                    "seq mismatch at index {}: got {}, expected {}",
                    index, entry.seq, expected_seq
                )),
            };
        }
        if entry.prev_hash != expected_prev {
            return ChainReport {
                ok: false,
                entries: entries.len(),
                last_hash: entry.entry_hash.clone(),
                reason: Some(format!("prev_hash mismatch at seq {}", entry.seq)),
            };
        }

        let recomputed_hash = compute_entry_hash(entry);
        if recomputed_hash != entry.entry_hash {
            return ChainReport {
                ok: false,
                entries: entries.len(),
                last_hash: entry.entry_hash.clone(),
                reason: Some(format!("entry_hash mismatch at seq {}", entry.seq)),
            };
        }
        expected_prev.clone_from(&entry.entry_hash);
    }

    ChainReport {
        ok: true,
        entries: entries.len(),
        last_hash: expected_prev,
        reason: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    fn seed_three(path: &Path) {
        for index in 1..=3 {
            append_entry(
                path,
                format!("2026-12-18T00:00:0{}Z", index),
                "copilot".to_string(),
                format!("step {} done", index),
                "echo ok".to_string(),
                0,
                "hash_out".to_string(),
            )
            .expect("seed append");
        }
    }

    fn seed_one(path: &Path) -> Entry {
        append_entry(
            path,
            "2026-12-18T00:00:01Z".to_string(),
            "copilot".to_string(),
            "implemented feature".to_string(),
            "cargo test".to_string(),
            0,
            "hash_out".to_string(),
        )
        .expect("seed append")
    }

    fn rewrite_lines(path: &Path, lines: &[String]) {
        fs::write(path, format!("{}\n", lines.join("\n"))).expect("rewrite ledger");
    }

    #[test]
    fn ledger_valid_chain_passes() {
        let directory = tempdir().expect("create temp directory");
        let path = directory.path().join("ledger.jsonl");
        seed_three(&path);

        let entries = load_entries(&path).expect("load ledger");
        let report = verify_chain(&entries);
        assert!(report.ok, "{:?}", report.reason);
        assert_eq!(report.entries, 3);
        assert_eq!(report.last_hash, entries[2].entry_hash);
    }

    #[test]
    fn ledger_mutating_middle_line_breaks_chain() {
        let directory = tempdir().expect("create temp directory");
        let path = directory.path().join("ledger.jsonl");
        seed_three(&path);

        let raw = fs::read_to_string(&path).expect("read ledger");
        let mut lines: Vec<String> = raw.lines().map(str::to_string).collect();
        lines[1] = lines[1].replace("step 2 done", "step 2 forged");
        rewrite_lines(&path, &lines);

        let entries = load_entries(&path).expect("load modified ledger");
        assert!(!verify_chain(&entries).ok);
    }

    #[test]
    fn ledger_deleting_middle_line_breaks_chain() {
        let directory = tempdir().expect("create temp directory");
        let path = directory.path().join("ledger.jsonl");
        seed_three(&path);

        let raw = fs::read_to_string(&path).expect("read ledger");
        let mut lines: Vec<String> = raw.lines().map(str::to_string).collect();
        lines.remove(1);
        rewrite_lines(&path, &lines);

        let entries = load_entries(&path).expect("load shortened ledger");
        assert!(!verify_chain(&entries).ok);
    }

    #[test]
    fn ledger_swapping_lines_breaks_chain() {
        let directory = tempdir().expect("create temp directory");
        let path = directory.path().join("ledger.jsonl");
        seed_three(&path);

        let raw = fs::read_to_string(&path).expect("read ledger");
        let mut lines: Vec<String> = raw.lines().map(str::to_string).collect();
        lines.swap(1, 2);
        rewrite_lines(&path, &lines);

        let entries = load_entries(&path).expect("load reordered ledger");
        assert!(!verify_chain(&entries).ok);
    }

    #[test]
    fn ledger_append_rejects_broken_chain_without_changing_file() {
        let directory = tempdir().expect("create temp directory");
        let path = directory.path().join("ledger.jsonl");
        seed_three(&path);

        let raw = fs::read_to_string(&path).expect("read ledger");
        let mut lines: Vec<String> = raw.lines().map(str::to_string).collect();
        lines[1] = lines[1].replace("step 2 done", "step 2 forged");
        rewrite_lines(&path, &lines);
        let corrupted = fs::read(&path).expect("read corrupted ledger");

        let result = append_entry(
            &path,
            "2026-12-18T00:00:04Z".to_string(),
            "copilot".to_string(),
            "step 4 done".to_string(),
            "echo ok".to_string(),
            0,
            "hash_out".to_string(),
        );

        assert!(result.is_err());
        assert_eq!(
            fs::read(&path).expect("read ledger after rejected append"),
            corrupted
        );
    }

    #[test]
    fn new_ledger_entry_defaults_to_pending() {
        let directory = tempdir().expect("create temp directory");
        let path = directory.path().join("ledger.jsonl");

        let entry = seed_one(&path);

        assert_eq!(entry.status, Status::Pending);
        assert_eq!(entry.approved_by, None);
        assert_eq!(entry.reject_reason, None);
    }

    #[test]
    fn ai_cannot_approve_its_own_entry() {
        let directory = tempdir().expect("create temp directory");
        let path = directory.path().join("ledger.jsonl");
        seed_one(&path);

        let result = approve(&path, 1, "copilot".to_string());

        assert!(result.is_err());
        assert_eq!(load_entries(&path).expect("load ledger").len(), 1);
    }

    #[test]
    fn pending_entry_cannot_be_used() {
        let directory = tempdir().expect("create temp directory");
        let path = directory.path().join("ledger.jsonl");
        seed_one(&path);

        assert!(!can_use(&path, 1));
    }

    #[test]
    fn human_approval_updates_status_and_allows_use() {
        let directory = tempdir().expect("create temp directory");
        let path = directory.path().join("ledger.jsonl");
        seed_one(&path);

        let approved = approve(&path, 1, "yasser".to_string()).expect("approve entry");
        let entries = load_entries(&path).expect("load ledger");

        assert_eq!(approved.status, Status::Approved);
        assert_eq!(approved.approved_by.as_deref(), Some("yasser"));
        assert!(can_use(&path, 1));
        assert_eq!(entries.len(), 2);
        assert!(matches!(
            entries[1].event,
            Some(LedgerEvent::Approve { entry_id: 1, .. })
        ));
        assert!(verify_chain(&entries).ok);
    }

    #[test]
    fn human_rejection_records_status_and_reason() {
        let directory = tempdir().expect("create temp directory");
        let path = directory.path().join("ledger.jsonl");
        seed_one(&path);

        let rejected = reject(
            &path,
            1,
            "yasser".to_string(),
            "missing evidence".to_string(),
        )
        .expect("reject entry");
        let entries = load_entries(&path).expect("load ledger");

        assert_eq!(rejected.status, Status::Rejected);
        assert_eq!(rejected.approved_by.as_deref(), Some("yasser"));
        assert_eq!(rejected.reject_reason.as_deref(), Some("missing evidence"));
        assert!(!can_use(&path, 1));
        assert!(matches!(
            entries[1].event,
            Some(LedgerEvent::Reject {
                entry_id: 1,
                ref reason,
                ..
            }) if reason == "missing evidence"
        ));
        assert!(verify_chain(&entries).ok);
    }

    #[test]
    fn approved_entry_cannot_be_decided_again() {
        let directory = tempdir().expect("create temp directory");
        let path = directory.path().join("ledger.jsonl");
        seed_one(&path);
        approve(&path, 1, "yasser".to_string()).expect("approve entry");

        assert!(approve(&path, 1, "other human".to_string()).is_err());
        assert!(reject(
            &path,
            1,
            "other human".to_string(),
            "changed decision".to_string()
        )
        .is_err());

        let entries = load_entries(&path).expect("load ledger");
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].status, Status::Approved);
        assert!(verify_chain(&entries).ok);
    }
}
