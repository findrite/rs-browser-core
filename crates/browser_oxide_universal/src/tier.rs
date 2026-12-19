//! Device tiers and what each may run.

use std::time::Duration;

use serde::Serialize;

/// The four backends, cheapest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    /// Level 1: HTTP fetch and HTML parser. No script runs.
    Static,
    /// Level 2: the BrowserOxide engine runs the page's scripts.
    Engine,
    /// Level 3: Chromium, for pages the engine cannot run and for geometry.
    Chromium,
    /// Level 4: OCR or a vision model over a rendered page.
    Vision,
}

impl Level {
    pub fn number(self) -> u8 {
        match self {
            Level::Static => 1,
            Level::Engine => 2,
            Level::Chromium => 3,
            Level::Vision => 4,
        }
    }
}

/// Memory class of the device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceTier {
    Gb4,
    Gb8,
    Gb16,
    Gb32,
}

/// What a tier may run. These are starting values: they are meant to be
/// tuned from measurements on real devices of each class.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TierPolicy {
    pub tier: DeviceTier,
    /// Highest level the pipeline moves to on its own.
    pub auto_max_level: Level,
    /// Highest level a caller may ask for by name.
    pub explicit_max_level: Level,
    /// Engine pages that may run at once.
    pub engine_pages: usize,
    /// Chromium pages that may be open at once.
    pub chromium_pages: usize,
    /// Largest HTML document handed to a script-running backend.
    pub max_script_html_bytes: usize,
    /// Longest a script-running backend may spend on one page.
    #[serde(serialize_with = "as_millis")]
    pub script_timeout: Duration,
}

fn as_millis<S: serde::Serializer>(d: &Duration, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_u64(d.as_millis() as u64)
}

impl DeviceTier {
    /// Tier for an amount of installed memory, in gigabytes.
    pub fn from_memory_gb(gb: f64) -> Self {
        // A machine sold as "8 GB" reports a little less, so the cut-offs
        // sit between the classes.
        if gb < 6.0 {
            DeviceTier::Gb4
        } else if gb < 12.0 {
            DeviceTier::Gb8
        } else if gb < 24.0 {
            DeviceTier::Gb16
        } else {
            DeviceTier::Gb32
        }
    }

    /// Tier of this machine. `FINDRITE_DEVICE_MEMORY_GB` overrides the
    /// reading; when memory cannot be read the 8 GB tier is assumed.
    pub fn detect() -> Self {
        let gb = std::env::var("FINDRITE_DEVICE_MEMORY_GB")
            .ok()
            .and_then(|v| v.trim().parse::<f64>().ok())
            .filter(|gb| *gb > 0.0)
            .or_else(installed_memory_gb);
        gb.map_or(DeviceTier::Gb8, Self::from_memory_gb)
    }

    pub fn policy(self) -> TierPolicy {
        const MIB: usize = 1024 * 1024;
        match self {
            DeviceTier::Gb4 => TierPolicy {
                tier: self,
                auto_max_level: Level::Engine,
                explicit_max_level: Level::Chromium,
                engine_pages: 1,
                chromium_pages: 1,
                max_script_html_bytes: 4 * MIB,
                script_timeout: Duration::from_secs(20),
            },
            DeviceTier::Gb8 => TierPolicy {
                tier: self,
                auto_max_level: Level::Chromium,
                explicit_max_level: Level::Chromium,
                engine_pages: 1,
                chromium_pages: 1,
                max_script_html_bytes: 8 * MIB,
                script_timeout: Duration::from_secs(30),
            },
            DeviceTier::Gb16 => TierPolicy {
                tier: self,
                auto_max_level: Level::Chromium,
                explicit_max_level: Level::Vision,
                engine_pages: 2,
                chromium_pages: 2,
                max_script_html_bytes: 16 * MIB,
                script_timeout: Duration::from_secs(30),
            },
            DeviceTier::Gb32 => TierPolicy {
                tier: self,
                auto_max_level: Level::Vision,
                explicit_max_level: Level::Vision,
                engine_pages: 4,
                chromium_pages: 4,
                max_script_html_bytes: 32 * MIB,
                script_timeout: Duration::from_secs(45),
            },
        }
    }
}

/// Installed memory in gigabytes, when the platform says.
pub fn installed_memory_gb() -> Option<f64> {
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    #[cfg(target_os = "linux")]
    {
        let meminfo = std::fs::read_to_string("/proc/meminfo").ok()?;
        let line = meminfo.lines().find(|l| l.starts_with("MemTotal:"))?;
        let kib: f64 = line.split_whitespace().nth(1)?.parse().ok()?;
        Some(kib * 1024.0 / GIB)
    }
    #[cfg(target_os = "macos")]
    {
        let out = std::process::Command::new("/usr/sbin/sysctl")
            .args(["-n", "hw.memsize"])
            .output()
            .ok()?;
        let bytes: f64 = String::from_utf8(out.stdout).ok()?.trim().parse().ok()?;
        Some(bytes / GIB)
    }
    #[cfg(target_os = "windows")]
    {
        let out = std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-Command",
                "(Get-CimInstance Win32_ComputerSystem).TotalPhysicalMemory",
            ])
            .output()
            .ok()?;
        let bytes: f64 = String::from_utf8(out.stdout).ok()?.trim().parse().ok()?;
        Some(bytes / GIB)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        let _ = GIB;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiers_follow_installed_memory() {
        assert_eq!(DeviceTier::from_memory_gb(3.8), DeviceTier::Gb4);
        assert_eq!(DeviceTier::from_memory_gb(7.6), DeviceTier::Gb8);
        assert_eq!(DeviceTier::from_memory_gb(16.0), DeviceTier::Gb16);
        assert_eq!(DeviceTier::from_memory_gb(31.3), DeviceTier::Gb32);
        assert_eq!(DeviceTier::from_memory_gb(64.0), DeviceTier::Gb32);
    }

    #[test]
    fn bigger_tiers_never_allow_less() {
        let tiers = [
            DeviceTier::Gb4,
            DeviceTier::Gb8,
            DeviceTier::Gb16,
            DeviceTier::Gb32,
        ];
        for pair in tiers.windows(2) {
            let (small, big) = (pair[0].policy(), pair[1].policy());
            assert!(small.auto_max_level <= big.auto_max_level);
            assert!(small.explicit_max_level <= big.explicit_max_level);
            assert!(small.engine_pages <= big.engine_pages);
            assert!(small.chromium_pages <= big.chromium_pages);
            assert!(small.max_script_html_bytes <= big.max_script_html_bytes);
            assert!(small.auto_max_level <= small.explicit_max_level);
        }
    }

    #[test]
    fn this_machine_reports_its_memory() {
        // Not a fixed number: only that the reading works and is sane.
        if cfg!(any(
            target_os = "linux",
            target_os = "macos",
            target_os = "windows"
        )) {
            let gb = installed_memory_gb().expect("memory reading");
            assert!(gb > 0.5 && gb < 8192.0, "{gb}");
        }
    }
}
