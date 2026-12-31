use crate::error::{AppError, CommandError};
use crate::fs_watch::persist::app_support_dir;
use crate::metadata::normalize_watch_path;
use ::ignore::gitignore::{Gitignore, GitignoreBuilder};
use ::ignore::Match;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};

/// Default ignore patterns. `.gitignore` syntax, one pattern per entry.
pub const DEFAULT_PATTERNS: &[&str] = &[
    ".DS_Store",
    "._*",
    ".Spotlight-V100/",
    ".Trashes/",
    ".fseventsd/",
    ".git/",
    "node_modules/",
    "*.tmp",
    "~$*",
    ".cache/",
    "Thumbs.db",
];

const SETTINGS_FILE_NAME: &str = "ignore-patterns.json";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct IgnoreSettingsFile {
    patterns: Vec<String>,
}

/// Compiled gitignore matcher. Built once per pattern list and reused for
/// every path check so a 10,000-file scan does not recompile globs.
#[derive(Clone)]
pub struct IgnoreMatcher {
    gitignore: Gitignore,
}

impl IgnoreMatcher {
    pub fn compile(patterns: &[String]) -> Result<Self, AppError> {
        let mut builder = GitignoreBuilder::new("/");
        for pattern in patterns {
            let trimmed = pattern.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            builder.add_line(None, trimmed).map_err(|err| {
                AppError::Io(format!("無視パターンを解釈できません: {trimmed} ({err})"))
            })?;
        }
        let gitignore = builder
            .build()
            .map_err(|err| AppError::Io(format!("無視パターンを解釈できません: {err}")))?;
        Ok(Self { gitignore })
    }

    pub fn defaults() -> Self {
        Self::compile(&default_patterns()).expect("default ignore patterns compile")
    }

    /// Match `path` against patterns relative to `root`, after `/var` vs
    /// `/private/var` normalization. Ignored directories hide their children
    /// even when a later `!` pattern would otherwise re-include them.
    pub fn is_ignored(&self, root: &Path, path: &Path, is_dir: bool) -> bool {
        let Some(relative) = relative_under_root(root, path) else {
            return false;
        };
        if relative.as_os_str().is_empty() {
            return false;
        }
        self.is_ignored_relative(&relative, is_dir)
    }

    fn is_ignored_relative(&self, relative: &Path, is_dir: bool) -> bool {
        let mut prefix = PathBuf::new();
        let mut components = relative.components().peekable();
        while let Some(component) = components.next() {
            match component {
                Component::CurDir => continue,
                Component::ParentDir | Component::RootDir | Component::Prefix(_) => return false,
                Component::Normal(name) => prefix.push(name),
            }
            let last = components.peek().is_none();
            let component_is_dir = if last { is_dir } else { true };
            let candidate = Path::new("/").join(&prefix);
            match self.gitignore.matched(&candidate, component_is_dir) {
                Match::Ignore(_) => return true,
                Match::Whitelist(_) if last => return false,
                Match::Whitelist(_) | Match::None => {}
            }
        }
        false
    }
}

pub fn default_patterns() -> Vec<String> {
    DEFAULT_PATTERNS
        .iter()
        .map(|pattern| (*pattern).to_string())
        .collect()
}

pub fn settings_path() -> PathBuf {
    settings_path_for(&app_support_dir())
}

pub fn settings_path_for(app_data_dir: &Path) -> PathBuf {
    app_data_dir.join(SETTINGS_FILE_NAME)
}

pub fn load_patterns_from(path: &Path) -> Vec<String> {
    let Ok(raw) = fs::read_to_string(path) else {
        return default_patterns();
    };
    match serde_json::from_str::<IgnoreSettingsFile>(&raw) {
        Ok(file) => file.patterns,
        Err(_) => default_patterns(),
    }
}

pub fn save_patterns_to(path: &Path, patterns: &[String]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let payload = IgnoreSettingsFile {
        patterns: patterns.to_vec(),
    };
    let raw =
        serde_json::to_vec_pretty(&payload).map_err(|err| io::Error::other(err.to_string()))?;
    atomic_write(path, &raw)
}

/// Write a temp file in the same directory, then rename over the destination.
/// Readers therefore see either the previous complete file or the new one.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let tmp = tmp_path_for(path);
    {
        let mut file = fs::File::create(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
    }
    fs::rename(&tmp, path)?;
    Ok(())
}

fn tmp_path_for(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| SETTINGS_FILE_NAME.to_string());
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    path.with_file_name(format!("{name}.{}.{nanos}.tmp", std::process::id()))
}

pub fn relative_under_root(root: &Path, path: &Path) -> Option<PathBuf> {
    let root = normalize_watch_path(root);
    let path = normalize_watch_path(path);
    if path == root {
        return Some(PathBuf::new());
    }
    path.strip_prefix(&root).ok().map(Path::to_path_buf)
}

struct IgnoreRuntime {
    patterns: Vec<String>,
    matcher: Arc<IgnoreMatcher>,
}

static RUNTIME: RwLock<Option<IgnoreRuntime>> = RwLock::new(None);
static SETTINGS_IO_LOCK: Mutex<()> = Mutex::new(());
static WATCH_ROOT: RwLock<Option<PathBuf>> = RwLock::new(None);

#[cfg(test)]
static TEST_SETTINGS_PATH: Mutex<Option<PathBuf>> = Mutex::new(None);

#[cfg(test)]
static TEST_LOCK: Mutex<()> = Mutex::new(());

fn active_settings_path() -> PathBuf {
    #[cfg(test)]
    {
        if let Some(path) = TEST_SETTINGS_PATH
            .lock()
            .expect("ignore settings path lock")
            .clone()
        {
            return path;
        }
    }
    settings_path()
}

fn load_runtime() -> IgnoreRuntime {
    let patterns = load_patterns_from(&active_settings_path());
    let matcher = IgnoreMatcher::compile(&patterns).unwrap_or_else(|_| IgnoreMatcher::defaults());
    IgnoreRuntime {
        patterns,
        matcher: Arc::new(matcher),
    }
}

fn with_runtime<T>(f: impl FnOnce(&IgnoreRuntime) -> T) -> T {
    {
        let guard = RUNTIME.read().expect("ignore runtime lock");
        if let Some(runtime) = guard.as_ref() {
            return f(runtime);
        }
    }
    let mut guard = RUNTIME.write().expect("ignore runtime lock");
    if guard.is_none() {
        *guard = Some(load_runtime());
    }
    f(guard.as_ref().expect("ignore runtime"))
}

pub fn current_patterns() -> Vec<String> {
    with_runtime(|runtime| runtime.patterns.clone())
}

pub fn current_matcher() -> Arc<IgnoreMatcher> {
    with_runtime(|runtime| runtime.matcher.clone())
}

#[cfg(test)]
pub fn reload_from_disk() {
    let runtime = load_runtime();
    *RUNTIME.write().expect("ignore runtime lock") = Some(runtime);
}

pub fn replace_patterns(patterns: Vec<String>) -> Result<Vec<String>, AppError> {
    let matcher = IgnoreMatcher::compile(&patterns)?;
    let _guard = SETTINGS_IO_LOCK.lock().expect("ignore settings io lock");
    save_patterns_to(&active_settings_path(), &patterns).map_err(AppError::from_io)?;
    *RUNTIME.write().expect("ignore runtime lock") = Some(IgnoreRuntime {
        patterns: patterns.clone(),
        matcher: Arc::new(matcher),
    });
    Ok(patterns)
}

pub fn set_watch_root(root: Option<PathBuf>) {
    *WATCH_ROOT.write().expect("ignore watch root lock") = root;
}

pub fn current_watch_root() -> Option<PathBuf> {
    WATCH_ROOT.read().expect("ignore watch root lock").clone()
}

pub fn is_ignored(root: &Path, path: &Path, is_dir: bool) -> bool {
    current_matcher().is_ignored(root, path, is_dir)
}

/// Ignore check using the currently watched root. Returns false when no root
/// is selected, so metadata helpers stay inert outside a watch session.
pub fn is_ignored_under_watch_root(path: &Path, is_dir: bool) -> bool {
    let Some(root) = current_watch_root() else {
        return false;
    };
    is_ignored(&root, path, is_dir)
}

#[tauri::command]
pub fn get_ignore_patterns() -> Vec<String> {
    current_patterns()
}

#[tauri::command]
pub fn set_ignore_patterns(patterns: Vec<String>) -> Result<Vec<String>, CommandError> {
    replace_patterns(patterns).map_err(CommandError::from)
}

#[cfg(test)]
pub struct IgnoreTestGuard {
    _lock: std::sync::MutexGuard<'static, ()>,
    previous_path: Option<PathBuf>,
    previous_root: Option<PathBuf>,
}

#[cfg(test)]
impl IgnoreTestGuard {
    pub fn install(settings_path: PathBuf, patterns: &[String], root: Option<&Path>) -> Self {
        let lock = TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let previous_path = TEST_SETTINGS_PATH
            .lock()
            .expect("ignore settings path lock")
            .clone();
        let previous_root = current_watch_root();
        *TEST_SETTINGS_PATH
            .lock()
            .expect("ignore settings path lock") = Some(settings_path.clone());
        save_patterns_to(&settings_path, patterns).expect("write test ignore settings");
        reload_from_disk();
        set_watch_root(root.map(Path::to_path_buf));
        Self {
            _lock: lock,
            previous_path,
            previous_root,
        }
    }
}

#[cfg(test)]
impl Drop for IgnoreTestGuard {
    fn drop(&mut self) {
        *TEST_SETTINGS_PATH
            .lock()
            .expect("ignore settings path lock") = self.previous_path.clone();
        set_watch_root(self.previous_root.clone());
        reload_from_disk();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn matcher(patterns: &[&str]) -> IgnoreMatcher {
        IgnoreMatcher::compile(
            &patterns
                .iter()
                .map(|pattern| (*pattern).to_string())
                .collect::<Vec<_>>(),
        )
        .unwrap()
    }

    #[test]
    fn default_patterns_match_the_backlog_list() {
        assert_eq!(
            DEFAULT_PATTERNS,
            &[
                ".DS_Store",
                "._*",
                ".Spotlight-V100/",
                ".Trashes/",
                ".fseventsd/",
                ".git/",
                "node_modules/",
                "*.tmp",
                "~$*",
                ".cache/",
                "Thumbs.db",
            ]
        );
        let ignore = IgnoreMatcher::defaults();
        let root = Path::new("/library");
        assert!(ignore.is_ignored(root, Path::new("/library/.DS_Store"), false));
        assert!(ignore.is_ignored(root, Path::new("/library/album/.DS_Store"), false));
        assert!(ignore.is_ignored(root, Path::new("/library/._photo.jpg"), false));
        assert!(ignore.is_ignored(root, Path::new("/library/.Spotlight-V100"), true));
        assert!(ignore.is_ignored(root, Path::new("/library/.Spotlight-V100/store"), false));
        assert!(ignore.is_ignored(root, Path::new("/library/.Trashes"), true));
        assert!(ignore.is_ignored(root, Path::new("/library/.fseventsd"), true));
        assert!(ignore.is_ignored(root, Path::new("/library/.git"), true));
        assert!(ignore.is_ignored(root, Path::new("/library/.git/config"), false));
        assert!(ignore.is_ignored(root, Path::new("/library/node_modules"), true));
        assert!(ignore.is_ignored(root, Path::new("/library/node_modules/pkg/index.js"), false));
        assert!(ignore.is_ignored(root, Path::new("/library/scratch.tmp"), false));
        assert!(ignore.is_ignored(root, Path::new("/library/~$notes.docx"), false));
        assert!(ignore.is_ignored(root, Path::new("/library/.cache"), true));
        assert!(ignore.is_ignored(root, Path::new("/library/Thumbs.db"), false));
        assert!(!ignore.is_ignored(root, Path::new("/library/photo.jpg"), false));
        assert!(!ignore.is_ignored(root, Path::new("/library/album"), true));
    }

    #[test]
    fn star_double_star_directory_and_negation_follow_gitignore() {
        let ignore = matcher(&[
            "*.log",
            "tmp/",
            "cache/**",
            "secret/*.txt",
            "!secret/keep.txt",
            "build/",
            "!build/keep.dat",
        ]);
        let root = Path::new("/library");

        assert!(ignore.is_ignored(root, Path::new("/library/app.log"), false));
        assert!(ignore.is_ignored(root, Path::new("/library/nested/app.log"), false));
        assert!(!ignore.is_ignored(root, Path::new("/library/app.log.bak"), false));

        assert!(ignore.is_ignored(root, Path::new("/library/tmp"), true));
        assert!(ignore.is_ignored(root, Path::new("/library/tmp/file.txt"), false));
        assert!(!ignore.is_ignored(root, Path::new("/library/tmp"), false));

        assert!(ignore.is_ignored(root, Path::new("/library/cache/a/b.jpg"), false));
        assert!(!ignore.is_ignored(root, Path::new("/library/cache"), true));

        assert!(ignore.is_ignored(root, Path::new("/library/secret/notes.txt"), false));
        assert!(!ignore.is_ignored(root, Path::new("/library/secret/keep.txt"), false));
        assert!(!ignore.is_ignored(root, Path::new("/library/other/notes.txt"), false));

        // Git never re-includes a file whose parent directory is ignored.
        assert!(ignore.is_ignored(root, Path::new("/library/build"), true));
        assert!(ignore.is_ignored(root, Path::new("/library/build/keep.dat"), false));
    }

    #[test]
    fn matching_uses_path_relative_to_the_watched_root() {
        let ignore = matcher(&["album/*.jpg"]);
        let root = Path::new("/library");
        assert!(ignore.is_ignored(root, Path::new("/library/album/a.jpg"), false));
        assert!(!ignore.is_ignored(root, Path::new("/library/other/album/a.jpg"), false));
        assert!(!ignore.is_ignored(root, Path::new("/elsewhere/album/a.jpg"), false));
    }

    #[cfg(unix)]
    #[test]
    fn var_and_private_var_normalize_before_matching() {
        let dir = tempdir().unwrap();
        let private_root = dir.path().join("private").join("var").join("library");
        fs::create_dir_all(&private_root).unwrap();
        let var_link = dir.path().join("var");
        std::os::unix::fs::symlink(dir.path().join("private").join("var"), &var_link).unwrap();

        let ignore = IgnoreMatcher::defaults();
        let via_var = var_link.join("library");
        let via_private = private_root.join(".DS_Store");
        fs::write(&via_private, b"ds").unwrap();
        assert!(ignore.is_ignored(&via_var, &via_private, false));
        assert!(ignore.is_ignored(&private_root, &via_var.join(".DS_Store"), false));
    }

    #[test]
    fn missing_settings_file_yields_defaults() {
        let dir = tempdir().unwrap();
        let path = settings_path_for(dir.path());
        assert_eq!(load_patterns_from(&path), default_patterns());
    }

    #[test]
    fn settings_roundtrip_stays_in_the_app_data_dir() {
        let dir = tempdir().unwrap();
        let path = settings_path_for(dir.path());
        let patterns = vec!["*.tmp".into(), "!keep.tmp".into()];
        save_patterns_to(&path, &patterns).unwrap();
        assert_eq!(load_patterns_from(&path), patterns);
        assert!(path.starts_with(dir.path()));
        assert!(!path.to_string_lossy().contains("watched"));
    }

    #[test]
    fn atomic_save_never_leaves_truncated_json() {
        let dir = tempdir().unwrap();
        let path = settings_path_for(dir.path());
        save_patterns_to(&path, &["one".into()]).unwrap();

        let path_for_writer = path.clone();
        let writer = std::thread::spawn(move || {
            for i in 0..40 {
                save_patterns_to(&path_for_writer, &[format!("pattern-{i}")]).unwrap();
            }
        });

        for _ in 0..80 {
            if path.exists() {
                let raw = fs::read_to_string(&path).unwrap();
                let parsed: IgnoreSettingsFile = serde_json::from_str(&raw)
                    .unwrap_or_else(|err| panic!("corrupt settings during save: {err}: {raw}"));
                assert!(!parsed.patterns.is_empty());
            }
        }
        writer.join().unwrap();
        let loaded = load_patterns_from(&path);
        assert_eq!(loaded, vec!["pattern-39".to_string()]);
        let leftovers: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|entry| entry.ok())
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty());
    }

    #[test]
    fn default_store_path_is_under_application_support() {
        let path = settings_path();
        let rendered = path.to_string_lossy();
        assert!(rendered.contains("com.tagfilemanager.app"));
        assert!(rendered.ends_with(SETTINGS_FILE_NAME));
        #[cfg(target_os = "macos")]
        assert!(rendered.contains("Application Support"));
    }
}
