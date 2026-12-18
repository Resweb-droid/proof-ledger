use std::io::Read;
use std::path::Path;
use std::process;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("anti-cheat")
            if args.get(2).is_some_and(|arg| arg == "--strict") && args.len() == 3 =>
        {
            let (ok, output) = proof_ledger::anti_cheat::run_strict();
            println!("{output}");
            if !ok {
                process::exit(1);
            }
        }
        Some("drift") => {
            let message = if args.len() > 2 {
                args[2..].join(" ")
            } else {
                let mut input = String::new();
                if std::io::stdin().read_to_string(&mut input).is_err() {
                    println!("DRIFT: INPUT_READ_FAILED");
                    process::exit(1);
                }
                input
            };
            let (ok, output) = proof_ledger::drift::run_drift(
                &message,
                Path::new("GOAL.md"),
                Path::new(".proof-ledger/ledger.jsonl"),
            );
            println!("{output}");
            if !ok {
                process::exit(1);
            }
        }
        Some("verify") if args.len() > 2 => {
            let command = args[2..]
                .iter()
                .map(|argument| {
                    if argument.chars().any(char::is_whitespace) {
                        format!("\"{}\"", argument.replace('"', "\\\""))
                    } else {
                        argument.clone()
                    }
                })
                .collect::<Vec<_>>()
                .join(" ");
            let verified =
                proof_ledger::verify::verify(&command, Path::new(".proof-ledger/ledger.jsonl"));
            println!("{}", if verified { "VERIFIED" } else { "FAILED" });
            if !verified {
                process::exit(1);
            }
        }
        _ => {
            println!("FAILED: USAGE");
            process::exit(1);
        }
    }
}
