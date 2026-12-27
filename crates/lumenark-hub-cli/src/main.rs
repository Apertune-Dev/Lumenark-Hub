//! Dev-only CLI: local API key generation for manual testing
//! (M1 design §5; M3.5/ADR-012). Never deployed; the Hub never generates
//! production keys — the Lumenark client generates its own. See docs/api.md
//! for a full walkthrough.

use lumenark_hub_core::to_hex;
use std::process::ExitCode;

const USAGE: &str = "lumenark-hub-cli — dev-only tool (never deployed)

Usage:
  lumenark-hub-cli keygen

keygen  Print a dev API key (api_key=<64 hex chars>, 32 random bytes).
        Authenticate requests with: curl -H \"Authorization: Bearer <key>\".";

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("lumenark-hub-cli: {err}\n\n{USAGE}");
            ExitCode::from(2)
        }
    }
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(command) = args.first() else {
        return Err("missing command".to_string());
    };
    match command.as_str() {
        "keygen" => keygen(),
        other => Err(format!("unknown command '{other}'")),
    }
}

fn keygen() -> Result<(), String> {
    let mut bytes = [0u8; 32];
    rand::fill(&mut bytes);
    println!("# dev-only API key — never use for production");
    println!("api_key={}", to_hex(&bytes));
    Ok(())
}
