use serde::Serialize;
use std::collections::HashSet;
use std::process::Command;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct DriveInfo {
    pub name: String,
    pub mount_path: String,
    pub free_bytes: u64,
    pub free_label: String,
}

pub fn format_free_space(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    const TB: f64 = GB * 1024.0;
    let b = bytes as f64;
    if b >= TB {
        format!("{:.1} TB free", b / TB)
    } else if b >= GB {
        format!("{:.0} GB free", b / GB)
    } else if b >= MB {
        format!("{:.0} MB free", b / MB)
    } else {
        format!("{} B free", bytes)
    }
}

fn friendly_drive_name(source: &str, mount_path: &str) -> String {
    if mount_path == "/" {
        return "Linux (/)".to_string();
    }
    if mount_path == "/home" {
        return "Home (/home)".to_string();
    }
    if let Some(last) = mount_path.rsplit('/').find(|s| !s.is_empty()) {
        return last.to_string();
    }
    source.to_string()
}

pub fn parse_df_output(raw: &str) -> Vec<DriveInfo> {
    let mut drives = Vec::new();
    let mut seen_mounts = HashSet::new();

    for line in raw.lines().skip(1) {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 4 {
            continue;
        }
        let source = parts[0];
        let fstype = parts[1].to_ascii_lowercase();
        let Ok(avail) = parts[2].parse::<u64>() else {
            continue;
        };
        let mount_path = parts[3..].join(" ");

        if matches!(
            fstype.as_str(),
            "tmpfs" | "devtmpfs" | "efivarfs" | "squashfs" | "overlay" | "fuse.fuse-overlayfs"
        ) {
            continue;
        }
        if mount_path.starts_with("/boot") || mount_path.starts_with("/snap") {
            continue;
        }
        let is_real = source.starts_with("/dev/")
            || mount_path.starts_with("/run/media/")
            || mount_path.starts_with("/mnt/")
            || mount_path.starts_with("/media/");
        if !is_real {
            continue;
        }
        if !seen_mounts.insert(mount_path.clone()) {
            continue;
        }

        drives.push(DriveInfo {
            name: friendly_drive_name(source, &mount_path),
            mount_path,
            free_bytes: avail,
            free_label: format_free_space(avail),
        });
    }

    drives
}

pub fn list_mounted_drives() -> Vec<DriveInfo> {
    let Ok(out) = Command::new("df")
        .args(["-B1", "--output=source,fstype,avail,target"])
        .output()
    else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    parse_df_output(&String::from_utf8_lossy(&out.stdout))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_df_output_and_skips_virtual_and_boot_mounts() {
        let sample = "\
Filesystem     Type                      Avail Mounted on
/dev/sda2      ext4                72627449856 /
devtmpfs       devtmpfs                4194304 /dev
tmpfs          tmpfs                8150458368 /dev/shm
/dev/sda1      vfat                  535449600 /boot/efi
/dev/sdb1      exfat              225485783040 /run/media/moughit/Data
fuse-overlayfs fuse.fuse-overlayfs  1575952384 /run/user/1000/psd/fx
";
        let drives = parse_df_output(sample);
        assert_eq!(drives.len(), 2);
        assert_eq!(drives[0].name, "Linux (/)");
        assert_eq!(drives[0].mount_path, "/");
        assert_eq!(drives[0].free_label, "68 GB free");
        assert_eq!(drives[1].name, "Data");
        assert_eq!(drives[1].mount_path, "/run/media/moughit/Data");
        assert_eq!(drives[1].free_label, "210 GB free");
    }
}
