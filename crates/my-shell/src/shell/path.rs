use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct PathCache {
    pub path_dirs: Vec<PathBuf>,
    pub executables: HashMap<String, PathBuf>,
}

impl PathCache {
    pub fn build(inherited_path: Option<&str>) -> Self {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        let mut dirs: Vec<PathBuf> = Vec::new();

        let mut push_unique = |p: PathBuf| {
            if !p.as_os_str().is_empty() && !dirs.contains(&p) {
                dirs.push(p);
            }
        };

        // Prioritized paths for macOS ARM64 & daily dev tools (Homebrew, Cargo, pnpm, local)
        push_unique(PathBuf::from(&home).join(".local/bin"));
        push_unique(PathBuf::from(&home).join(".cargo/bin"));
        push_unique(PathBuf::from(&home).join("Library/pnpm"));
        #[cfg(target_os = "macos")]
        {
            push_unique(PathBuf::from("/opt/homebrew/bin"));
            push_unique(PathBuf::from("/opt/homebrew/sbin"));
        }
        push_unique(PathBuf::from("/usr/local/bin"));

        if let Some(raw) = inherited_path {
            for part in raw.split(':') {
                if !part.is_empty() {
                    push_unique(PathBuf::from(part));
                }
            }
        }

        for sys in ["/usr/bin", "/bin", "/usr/sbin", "/sbin"] {
            push_unique(PathBuf::from(sys));
        }

        let mut executables = HashMap::new();
        for dir in &dirs {
            if let Ok(entries) = std::fs::read_dir(dir) {
                for entry in entries.filter_map(|e| e.ok()) {
                    let path = entry.path();
                    if path.is_file() {
                        if let Ok(meta) = entry.metadata() {
                            if (meta.permissions().mode() & 0o111) != 0 {
                                if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                                    executables.entry(name.to_string()).or_insert(path);
                                }
                            }
                        }
                    }
                }
            }
        }

        Self {
            path_dirs: dirs,
            executables,
        }
    }

    pub fn joined_path(&self) -> String {
        self.path_dirs
            .iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect::<Vec<_>>()
            .join(":")
    }

    pub fn resolve(&self, cmd: &str) -> Option<PathBuf> {
        if cmd.contains('/') {
            let p = Path::new(cmd);
            if p.is_file() {
                return Some(p.to_path_buf());
            }
            return None;
        }
        self.executables.get(cmd).cloned()
    }
}
