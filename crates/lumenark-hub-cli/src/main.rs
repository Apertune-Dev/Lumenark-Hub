//! Dev-only CLI: local key generation and request signing for manual
//! testing (M1 design §5). Never deployed; the Hub never generates
//! production keys. See docs/api.md for a full walkthrough.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use ed25519_dalek::{Signer, SigningKey};
use lumenark_hub_core::{Algorithm, canonical_string, from_hex, to_hex};
use std::process::ExitCode;

const USAGE: &str = "lumenark-hub-cli — dev-only tool (never deployed)

Usage:
  lumenark-hub-cli keygen
  lumenark-hub-cli sign --key <secret-hex> --key-id <uuid> --path <path>
                        [--method GET] [--body <string>] [--body-file <path>]
                        [--nonce <hex>] [--timestamp <unix-secs>]

keygen  Print a dev keypair (secret_key_hex, public_key_hex).
sign    Print x-lumenark-* headers for a signed request (design §4).
        --body-file reads the request body from a file (binary-safe;
        prefer it over --body for image uploads).";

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
        "sign" => sign(&args[1..]),
        other => Err(format!("unknown command '{other}'")),
    }
}

fn keygen() -> Result<(), String> {
    let mut secret = [0u8; 32];
    rand::fill(&mut secret);
    let signing = SigningKey::from_bytes(&secret);
    println!("# dev-only keypair — never use for production");
    println!("secret_key_hex={}", to_hex(&secret));
    println!(
        "public_key_hex={}",
        to_hex(&signing.verifying_key().to_bytes())
    );
    Ok(())
}

fn option_value(args: &[String], index: &mut usize, flag: &str) -> Result<String, String> {
    *index += 1;
    args.get(*index)
        .cloned()
        .ok_or_else(|| format!("{flag} needs a value"))
}

fn sign(args: &[String]) -> Result<(), String> {
    let mut key_hex: Option<String> = None;
    let mut key_id: Option<String> = None;
    let mut method = "GET".to_string();
    let mut path: Option<String> = None;
    let mut body = String::new();
    let mut body_file: Option<String> = None;
    let mut nonce: Option<String> = None;
    let mut timestamp: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--key" => key_hex = Some(option_value(args, &mut i, "--key")?),
            "--key-id" => key_id = Some(option_value(args, &mut i, "--key-id")?),
            "--method" => method = option_value(args, &mut i, "--method")?,
            "--path" => path = Some(option_value(args, &mut i, "--path")?),
            "--body" => body = option_value(args, &mut i, "--body")?,
            "--body-file" => body_file = Some(option_value(args, &mut i, "--body-file")?),
            "--nonce" => nonce = Some(option_value(args, &mut i, "--nonce")?),
            "--timestamp" => timestamp = Some(option_value(args, &mut i, "--timestamp")?),
            other => return Err(format!("unknown option '{other}'")),
        }
        i += 1;
    }

    let key_hex = key_hex.ok_or("--key <secret-hex> is required")?;
    let key_id = key_id.ok_or("--key-id <uuid> is required (the device_keys row id)")?;
    let path = path.ok_or("--path is required")?;
    let secret_vec = from_hex(&key_hex).ok_or("invalid hex secret key")?;
    let secret: &[u8; 32] = secret_vec
        .as_slice()
        .try_into()
        .map_err(|_| "secret key must be exactly 32 bytes")?;
    let signing = SigningKey::from_bytes(secret);

    let nonce = nonce.unwrap_or_else(|| {
        let mut bytes = [0u8; 16];
        rand::fill(&mut bytes);
        to_hex(&bytes)
    });
    let timestamp = timestamp.unwrap_or_else(|| chrono::Utc::now().timestamp().to_string());

    // Binary bodies cannot travel through argv (std::env::args is UTF-8),
    // so --body-file reads them from disk instead.
    let body_bytes: Vec<u8> = match &body_file {
        Some(path) => {
            std::fs::read(path).map_err(|err| format!("cannot read body file {path}: {err}"))?
        }
        None => body.into_bytes(),
    };

    let canonical = canonical_string(
        Algorithm::Ed25519V1,
        &method,
        &path,
        &timestamp,
        &nonce,
        &body_bytes,
    );
    let signature = signing.sign(canonical.as_bytes());

    println!("# pass these as curl -H headers (dev tool output)");
    println!("x-lumenark-key-id: {key_id}");
    println!("x-lumenark-timestamp: {timestamp}");
    println!("x-lumenark-nonce: {nonce}");
    println!("x-lumenark-alg: ed25519-v1");
    println!(
        "x-lumenark-signature: {}",
        BASE64.encode(signature.to_bytes())
    );
    Ok(())
}
