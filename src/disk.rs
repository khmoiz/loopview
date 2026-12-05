//! Free space of the disk that holds the agent data, for the `disk_low` watch event.
//! Unix: `df -Pk` with the path as an argument (no shell). No crate is used. The POSIX output is 1024-byte blocks.
//! Windows: no cheap call without a new Win32 feature, so there is no reading (`None`): the watch gives no event there.
use std::path::Path;

/// Env var for the threshold in GB (GiB, 2^30 bytes). Unset, zero or not a whole number: the default.
pub const ENV_DISK_LOW_GB: &str = "LOOPVIEW_DISK_LOW_GB";
/// Default threshold in GB.
pub const DEFAULT_DISK_LOW_GB: u64 = 10;
const GIB: u64 = 1 << 30;

/// The `disk_low` threshold in bytes, from the env value (`None` when unset).
pub fn threshold_bytes(env: Option<&str>) -> u64 {
    env.and_then(|s| s.trim().parse::<u64>().ok())
        .filter(|g| *g > 0)
        .and_then(|g| g.checked_mul(GIB))
        .unwrap_or(DEFAULT_DISK_LOW_GB * GIB)
}

/// Free bytes on the disk that holds `path`, or None when it cannot be read.
#[cfg(unix)]
pub fn free_bytes(path: &Path) -> Option<u64> {
    let out = std::process::Command::new("df")
        .args(["-Pk", "--"])
        .arg(path)
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    parse_df(&String::from_utf8_lossy(&out.stdout))
}

/// No reading on Windows (see the module note).
#[cfg(not(unix))]
pub fn free_bytes(_path: &Path) -> Option<u64> {
    None
}

/// The available column of the data line of `df -P` output. The capacity column (`NN%`) marks it: available is the
/// field before it. Bytes, from 1024-byte blocks.
pub fn parse_df(text: &str) -> Option<u64> {
    let fields: Vec<&str> = text.lines().nth(1)?.split_whitespace().collect();
    let cap = fields.iter().position(|t| t.ends_with('%'))?;
    let avail: u64 = fields.get(cap.checked_sub(1)?)?.parse().ok()?;
    avail.checked_mul(1024)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn threshold_defaults_to_10_gib_and_reads_the_env() {
        assert_eq!(threshold_bytes(None), 10 * GIB);
        assert_eq!(threshold_bytes(Some("25")), 25 * GIB);
        assert_eq!(threshold_bytes(Some(" 2 ")), 2 * GIB);
        for bad in ["0", "-3", "1.5", "ten", ""] {
            assert_eq!(threshold_bytes(Some(bad)), 10 * GIB, "{bad:?}");
        }
        assert_eq!(threshold_bytes(Some("99999999999999999999")), 10 * GIB);
    }

    #[test]
    fn parse_df_reads_the_available_column() {
        let text = "Filesystem 1024-blocks Used Available Capacity Mounted on\n\
                    /dev/disk3s1 1000 400 600 40% /System/Volumes/Data\n";
        assert_eq!(parse_df(text), Some(600 * 1024));
        assert_eq!(parse_df("Filesystem 1024-blocks\n"), None);
        assert_eq!(parse_df("h\nfs x y z 10% /m\n"), None);
    }
}
