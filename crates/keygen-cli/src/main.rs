use clap::{Parser, Subcommand};
use core_crypto::license::{sign_license, verify_license, verify_license_with_key, LicensePayload};
use ed25519_dalek::{SigningKey, VerifyingKey};
use platform_bridge::{native_platform, PlatformProvider};
use rand::rngs::OsRng;
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

#[derive(Parser)]
#[command(name = "keygen-cli", about = "LjruiDrop Ed25519 Offline License Keygen")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Generate Ed25519 master keypair (keep master.key private!)
    InitKeys {
        #[arg(long, default_value = "private-keys")]
        out_dir: PathBuf,
    },
    /// Issue a signed hardware-bound license.lic file
    Issue {
        #[arg(long)]
        key: PathBuf,
        #[arg(long)]
        owner: String,
        /// Comma-separated list of authorized HWIDs (e.g. LD-AAAA-...,LD-BBBB-...)
        #[arg(long)]
        hwids: String,
        #[arg(long, default_value = "license.lic")]
        out: PathBuf,
        /// Optional validity in days (omit for perpetual license)
        #[arg(long)]
        expires_days: Option<u64>,
    },
    /// Verify a license.lic file against an HWID
    Verify {
        #[arg(long)]
        license: PathBuf,
        #[arg(long)]
        hwid: String,
        /// Optional path to public.key (defaults to EMBEDDED_PUBLIC_KEY)
        #[arg(long)]
        public_key: Option<PathBuf>,
    },
    /// Print this machine's LjruiDrop HWID
    Hwid,
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn main() {
    let cli = Cli::parse();
    match cli.command {
        Commands::InitKeys { out_dir } => {
            fs::create_dir_all(&out_dir).expect("failed to create output directory");
            let sk = SigningKey::generate(&mut OsRng);
            let vk = sk.verifying_key();

            let master_path = out_dir.join("master.key");
            let pub_path = out_dir.join("public.key");

            fs::write(&master_path, hex::encode(sk.to_bytes())).expect("failed to write master.key");
            fs::write(&pub_path, hex::encode(vk.to_bytes())).expect("failed to write public.key");

            println!("Generated Ed25519 master keypair:");
            println!("  Private (KEEP SECRET): {}", master_path.display());
            println!("  Public:                {}", pub_path.display());
            println!("\nCopy into crates/core-crypto/src/lib.rs:");
            println!("pub const EMBEDDED_PUBLIC_KEY: [u8; 32] = {:?};", vk.to_bytes());
        }
        Commands::Issue {
            key,
            owner,
            hwids,
            out,
            expires_days,
        } => {
            let key_hex = fs::read_to_string(&key).expect("failed to read master.key");
            let key_bytes = hex::decode(key_hex.trim()).expect("invalid hex in master.key");
            let key_arr: [u8; 32] = key_bytes
                .try_into()
                .expect("master.key must be 32 bytes (64 hex chars)");
            let signing_key = SigningKey::from_bytes(&key_arr);

            let allowed_hwids: Vec<String> = hwids
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            if allowed_hwids.is_empty() {
                eprintln!("Error: at least one HWID is required");
                std::process::exit(1);
            }

            let issued_at = now_unix();
            let expires_at = expires_days.map(|days| issued_at + days * 86_400);
            let license_id = format!("LDLIC-{}", &Uuid::new_v4().simple().to_string()[..12].to_uppercase());

            let payload = LicensePayload {
                license_id,
                owner,
                allowed_hwids,
                issued_at,
                expires_at,
            };

            let signed = sign_license(payload, &signing_key).expect("failed to sign license");
            let json = serde_json::to_string_pretty(&signed).expect("failed to serialize license");

            if let Some(parent) = out.parent() {
                if !parent.as_os_str().is_empty() {
                    fs::create_dir_all(parent).expect("failed to create output dir");
                }
            }
            fs::write(&out, json).expect("failed to write license file");
            println!("Issued license: {}", out.display());
            println!("  License ID: {}", signed.payload.license_id);
            println!("  Owner:      {}", signed.payload.owner);
            println!("  HWIDs:      {:?}", signed.payload.allowed_hwids);
        }
        Commands::Verify {
            license,
            hwid,
            public_key,
        } => {
            let json = fs::read_to_string(&license).expect("failed to read license file");
            let result = if let Some(pk_path) = public_key {
                let pk_hex = fs::read_to_string(&pk_path).expect("failed to read public.key");
                let pk_bytes = hex::decode(pk_hex.trim()).expect("invalid hex in public.key");
                let pk_arr: [u8; 32] = pk_bytes.try_into().expect("public.key must be 32 bytes");
                let vk = VerifyingKey::from_bytes(&pk_arr).expect("invalid Ed25519 public key");
                verify_license_with_key(&json, &hwid, &vk, now_unix())
            } else {
                verify_license(&json, &hwid)
            };

            match result {
                Ok(payload) => {
                    println!("VALID LICENSE");
                    println!("  License ID: {}", payload.license_id);
                    println!("  Owner:      {}", payload.owner);
                    println!("  HWIDs:      {:?}", payload.allowed_hwids);
                    println!("  Expires at: {:?}", payload.expires_at);
                }
                Err(err) => {
                    eprintln!("INVALID LICENSE: {}", err);
                    std::process::exit(1);
                }
            }
        }
        Commands::Hwid => {
            let p = native_platform();
            match p.get_hwid() {
                Ok(hwid) => println!("{}", hwid),
                Err(e) => {
                    eprintln!("Error: {}", e);
                    std::process::exit(1);
                }
            }
        }
    }
}
