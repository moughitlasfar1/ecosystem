//! `ecosystem-send`: AirDrop-grade CLI & KDE Dolphin service-menu drop tool.
//!
//! Usage:
//!   ecosystem-send --target phone <file1> [file2 ...]
//!   ecosystem-send --target tv <file1> [file2 ...]
//!
//! Pushes selected file(s) to the target device and shows a native KDE desktop notification.

use pc_client_lib::tv_adb_bridge::{self, DeviceTarget};
use std::path::Path;
use std::process::Command;

fn desktop_toast(summary: &str, body: &str, urgent: bool) {
    #[cfg(target_os = "linux")]
    {
        let mut cmd = Command::new("notify-send");
        cmd.args(["-a", "Ecosystem", "-i", "document-send", "-t", "5000"]);
        if urgent {
            cmd.args(["-u", "critical"]);
        }
        let _ = cmd.arg(summary).arg(body).status();
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (summary, body, urgent);
    }
}

fn pick_file_native() -> Option<String> {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    if let Ok(out) = Command::new("kdialog")
        .args(["--getopenfilename", &home, "*|All Files"])
        .output()
    {
        if out.status.success() {
            let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !p.is_empty() {
                return Some(p);
            }
        }
        return None;
    }
    if let Ok(out) = Command::new("zenity")
        .args(["--file-selection", "--title=Send via Ecosystem"])
        .output()
    {
        if out.status.success() {
            let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !p.is_empty() {
                return Some(p);
            }
        }
    }
    None
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut target_str = "phone".to_string();
    let mut pick_mode = false;
    let mut files: Vec<String> = Vec::new();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--target" | "-t" => {
                if let Some(val) = args.get(i + 1) {
                    target_str = val.clone();
                    i += 2;
                    continue;
                }
            }
            "--pick" | "-p" => {
                pick_mode = true;
            }
            "--help" | "-h" => {
                println!("Usage: ecosystem-send [--target phone|tv] [--pick] <file1> [file2 ...]");
                return;
            }
            other => files.push(other.to_string()),
        }
        i += 1;
    }

    if files.is_empty() && pick_mode {
        if let Some(picked) = pick_file_native() {
            files.push(picked);
        } else {
            return;
        }
    }

    if files.is_empty() {
        eprintln!("Usage: ecosystem-send [--target phone|tv] [--pick] <file1> [file2 ...]");
        std::process::exit(2);
    }

    let dev = DeviceTarget::from_str(&target_str);
    let label = match dev {
        DeviceTarget::Phone => "Phone",
        DeviceTarget::Tv => "Android TV",
    };

    let mut sent = 0usize;
    let mut failed = 0usize;
    let mut last_err = String::new();

    for path in &files {
        if !Path::new(path).exists() {
            failed += 1;
            last_err = format!("Not found: {}", path);
            eprintln!("[ecosystem-send] {}", last_err);
            continue;
        }
        match tv_adb_bridge::push_file_to_device(dev, path) {
            Ok(msg) => {
                sent += 1;
                println!("[ecosystem-send] {}", msg);
            }
            Err(err) => {
                failed += 1;
                last_err = err;
                eprintln!("[ecosystem-send] Failed {}: {}", path, last_err);
            }
        }
    }

    if failed == 0 {
        let body = if sent == 1 {
            Path::new(&files[0])
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| files[0].clone())
        } else {
            format!("{} files sent", sent)
        };
        desktop_toast(&format!("Sent to {}", label), &body, false);
    } else {
        desktop_toast(
            &format!("Send to {} failed ({} ok, {} failed)", label, sent, failed),
            &last_err,
            true,
        );
        std::process::exit(1);
    }
}
