//! Shared test helpers and fixture-manifest types used across crates and CI
//! scripts. Deliberately stdlib-only (no serde) to keep the workspace lean.

/// A single entry in a generated-fixture manifest.
#[derive(Debug, Clone, PartialEq)]
pub struct ManifestEntry {
    pub path: String,
    pub file_type: String,
    pub size: u64,
    pub ino: u64,
    pub mode: u32,
    pub nlink: u32,
    pub sha256: Option<String>,
    pub link_target: Option<String>,
}

impl ManifestEntry {
    /// Serialize to a stable, sortable line for the manifest file.
    /// Fields are `|`-separated; `sha256`/`link_target` omitted when absent.
    pub fn to_manifest_line(&self) -> String {
        let mut parts = vec![
            self.path.clone(),
            self.file_type.clone(),
            self.size.to_string(),
            self.ino.to_string(),
            self.mode.to_string(),
            self.nlink.to_string(),
        ];
        parts.push(self.sha256.clone().unwrap_or_default());
        parts.push(self.link_target.clone().unwrap_or_default());
        parts.join("|")
    }

    /// Parse a line produced by [`ManifestEntry::to_manifest_line`].
    pub fn from_line(line: &str) -> Option<Self> {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            return None;
        }
        let p: Vec<&str> = line.split('|').collect();
        if p.len() < 6 {
            return None;
        }
        let sha = if p.get(6).map_or("", |s| *s).is_empty() {
            None
        } else {
            Some(p[6].to_string())
        };
        let target = if p.get(7).map_or("", |s| *s).is_empty() {
            None
        } else {
            Some(p[7].to_string())
        };
        Some(Self {
            path: p[0].to_string(),
            file_type: p[1].to_string(),
            size: p[2].parse().ok()?,
            ino: p[3].parse().ok()?,
            mode: p[4].parse().ok()?,
            nlink: p[5].parse().ok()?,
            sha256: sha,
            link_target: target,
        })
    }
}

pub const MANIFEST_VERSION: &str = "1";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_full() {
        let e = ManifestEntry {
            path: "/a/b".into(),
            file_type: "reg".into(),
            size: 42,
            ino: 5,
            mode: 0o100644,
            nlink: 1,
            sha256: Some("abc".into()),
            link_target: None,
        };
        let line = e.to_manifest_line();
        let back = ManifestEntry::from_line(&line).unwrap();
        assert_eq!(e, back);
    }

    #[test]
    fn roundtrip_minimal_and_blank() {
        let e = ManifestEntry {
            path: "/top".into(),
            file_type: "dir".into(),
            size: 4096,
            ino: 2,
            mode: 0o40755,
            nlink: 2,
            sha256: None,
            link_target: None,
        };
        let line = e.to_manifest_line();
        assert_eq!(ManifestEntry::from_line(&line).unwrap(), e);
        assert!(ManifestEntry::from_line("# comment").is_none());
        assert!(ManifestEntry::from_line("").is_none());
    }
}
