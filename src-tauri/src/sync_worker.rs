use crate::state::SyncPairConfig;
use core_transfer::engine::{SyncTargetHandler, TransferEngine};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, RwLock};
use std::time::UNIX_EPOCH;
use walkdir::WalkDir;

#[derive(Default)]
pub struct SyncStateTracker {
    /// `(pair_id, rel_path) -> (size, mtime_secs, blake3_hash)`
    pub files: HashMap<(String, String), (u64, u64, [u8; 32])>,
    /// `(pair_id, rel_path) -> blake3_hash` recently written by incoming sync (suppress echo back)
    pub echo_suppress: HashMap<(String, String), [u8; 32]>,
    pub seeded_pairs: HashSet<String>,
}

impl SyncStateTracker {
    pub fn record_echo_suppress(&mut self, pair_id: &str, rel_path: &str, hash: [u8; 32]) {
        self.echo_suppress
            .insert((pair_id.to_string(), rel_path.to_string()), hash);
    }

    pub fn scan_pair(&mut self, pair: &SyncPairConfig, force_all: bool) -> Vec<(PathBuf, String)> {
        let root = Path::new(&pair.local_dir);
        if !pair.enabled || !root.is_dir() {
            return Vec::new();
        }

        let is_first_seed = !self.seeded_pairs.contains(&pair.id);
        let mut present_keys = HashSet::new();
        let mut to_send = Vec::new();

        for entry in WalkDir::new(root).follow_links(false).into_iter().flatten() {
            if entry.file_type().is_symlink() || !entry.file_type().is_file() {
                continue;
            }
            let Ok(rel) = entry.path().strip_prefix(root) else {
                continue;
            };
            let rel_str = rel.to_string_lossy().replace('\\', "/");
            if rel_str.is_empty() || is_sync_ignored(&rel_str, &pair.ignore_patterns) {
                continue;
            }

            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let size = meta.len();
            let mtime = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);

            let key = (pair.id.clone(), rel_str.clone());
            present_keys.insert(key.clone());

            if !force_all {
                if let Some(&(prev_size, prev_mtime, _)) = self.files.get(&key) {
                    if prev_size == size && prev_mtime == mtime && !self.echo_suppress.contains_key(&key) {
                        continue;
                    }
                }
            }

            let Ok(hash) = compute_file_blake3(entry.path()) else {
                continue;
            };

            if let Some(suppressed_hash) = self.echo_suppress.get(&key).copied() {
                if suppressed_hash == hash {
                    self.echo_suppress.remove(&key);
                    self.files.insert(key, (size, mtime, hash));
                    continue;
                }
            }

            let changed = match self.files.get(&key) {
                Some(&(_, _, prev_hash)) => force_all || prev_hash != hash,
                None => true,
            };

            self.files.insert(key, (size, mtime, hash));

            if changed && (!is_first_seed || force_all) {
                to_send.push((entry.path().to_path_buf(), rel_str));
            }
        }

        // Retain entries belonging to other pairs OR still present in this pair
        self.files.retain(|k, _| k.0 != pair.id || present_keys.contains(k));
        self.seeded_pairs.insert(pair.id.clone());

        to_send
    }
}

pub fn is_sync_ignored(rel_path: &str, patterns: &[String]) -> bool {
    let norm = rel_path.replace('\\', "/");
    let lower = norm.to_ascii_lowercase();
    if lower.ends_with(".ljruidrop.part")
        || lower.ends_with(".ljruipart")
        || lower.ends_with(".ljruidrop.meta")
    {
        return true;
    }

    let segments: Vec<&str> = norm.split('/').filter(|s| !s.is_empty()).collect();
    let file_name = segments.last().copied().unwrap_or("");

    for raw_pat in patterns {
        let pat = raw_pat.trim();
        if pat.is_empty() {
            continue;
        }
        let pat_l = pat.to_ascii_lowercase();
        if let Some(suffix) = pat_l.strip_prefix('*') {
            if file_name.to_ascii_lowercase().ends_with(suffix) || lower.ends_with(suffix) {
                return true;
            }
        } else if let Some(prefix) = pat_l.strip_suffix('*') {
            if file_name.to_ascii_lowercase().starts_with(prefix) {
                return true;
            }
        } else if segments.iter().any(|seg| seg.eq_ignore_ascii_case(&pat_l)) || lower == pat_l {
            return true;
        }
    }
    false
}

fn compute_file_blake3(path: &Path) -> std::io::Result<[u8; 32]> {
    let mut file = File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(*hasher.finalize().as_bytes())
}

pub struct SyncRuntime {
    pairs: RwLock<Vec<SyncPairConfig>>,
    tracker: Mutex<SyncStateTracker>,
    engine: TransferEngine,
}

impl SyncRuntime {
    pub fn new(initial_pairs: Vec<SyncPairConfig>, engine: TransferEngine) -> Self {
        Self {
            pairs: RwLock::new(initial_pairs),
            tracker: Mutex::new(SyncStateTracker::default()),
            engine,
        }
    }

    pub fn set_pairs(&self, next_pairs: Vec<SyncPairConfig>) {
        let active_ids: HashSet<String> = next_pairs.iter().map(|p| p.id.clone()).collect();
        *self.pairs.write().unwrap() = next_pairs;
        let mut tracker = self.tracker.lock().unwrap();
        tracker.seeded_pairs.retain(|id| active_ids.contains(id));
        tracker.files.retain(|(id, _), _| active_ids.contains(id));
        tracker
            .echo_suppress
            .retain(|(id, _), _| active_ids.contains(id));
    }

    pub async fn run_scan(&self, target_pair_id: Option<&str>, force_all: bool) -> usize {
        let pairs: Vec<SyncPairConfig> = {
            let guard = self.pairs.read().unwrap();
            guard
                .iter()
                .filter(|p| p.enabled && target_pair_id.map(|id| id == p.id).unwrap_or(true))
                .cloned()
                .collect()
        };

        if pairs.is_empty() {
            return 0;
        }

        let online_peers = self.engine.list_peers();
        let mut dispatched = 0usize;

        for pair in pairs {
            let Some(peer) = online_peers
                .iter()
                .find(|p| p.device_id == pair.peer_id && p.online && p.is_trusted)
            else {
                continue;
            };
            let peer_id = peer.device_id.clone();
            let root = PathBuf::from(&pair.local_dir);
            if !root.is_dir() {
                let _ = fs::create_dir_all(&root);
                continue;
            }

            let pending = {
                let mut tracker = self.tracker.lock().unwrap();
                tracker.scan_pair(&pair, force_all)
            };

            for (full_path, _) in pending {
                let eng = self.engine.clone();
                let pid = peer_id.clone();
                let pair_id = pair.id.clone();
                let root_c = root.clone();
                dispatched += 1;
                tokio::spawn(async move {
                    if let Err(err) = eng.send_sync_file(&pid, &pair_id, &root_c, &full_path).await {
                        tracing::debug!("Sync send_sync_file failed: {}", err);
                    }
                });
            }
        }

        dispatched
    }
}

impl SyncTargetHandler for SyncRuntime {
    fn resolve_dest_path(&self, pair_id: &str, peer_id: &str, rel_path: &str) -> Option<PathBuf> {
        let guard = self.pairs.read().unwrap();
        let pair = guard
            .iter()
            .find(|p| p.enabled && p.id == pair_id && p.peer_id == peer_id)?;
        if is_sync_ignored(rel_path, &pair.ignore_patterns) {
            return None;
        }
        Some(PathBuf::from(&pair.local_dir).join(rel_path))
    }

    fn on_sync_file_received(
        &self,
        pair_id: &str,
        rel_path: &str,
        _dest_path: &Path,
        blake3_hash: [u8; 32],
    ) {
        let mut tracker = self.tracker.lock().unwrap();
        tracker.record_echo_suppress(pair_id, rel_path, blake3_hash);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::default_sync_ignores;
    use uuid::Uuid;

    #[test]
    fn sync_ignore_filters_git_node_modules_and_part_files() {
        let patterns = default_sync_ignores();
        assert!(is_sync_ignored(".git/HEAD", &patterns));
        assert!(is_sync_ignored("app/node_modules/pkg/index.js", &patterns));
        assert!(is_sync_ignored("target/debug/app.exe", &patterns));
        assert!(is_sync_ignored("doc.txt.ljruidrop.part", &patterns));
        assert!(is_sync_ignored("temp.tmp", &patterns));
        assert!(!is_sync_ignored("src/main.rs", &patterns));
        assert!(!is_sync_ignored("notes/todo.md", &patterns));
    }

    #[test]
    fn sync_tracker_detects_changes_and_suppresses_echo() {
        let dir = std::env::temp_dir().join(format!("ljruidrop_sync_test_{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let f_existing = dir.join("existing.txt");
        fs::write(&f_existing, b"v1").unwrap();

        let pair = SyncPairConfig {
            id: "p1".to_string(),
            local_dir: dir.to_string_lossy().to_string(),
            peer_id: "peer-1".to_string(),
            peer_name: "Peer".to_string(),
            enabled: true,
            ignore_patterns: default_sync_ignores(),
        };

        let mut tracker = SyncStateTracker::default();
        // First scan seeds existing files without blasting on startup
        assert!(tracker.scan_pair(&pair, false).is_empty());

        // Echo-suppressed write from remote peer is NOT sent back
        let incoming = dir.join("from_peer.txt");
        let payload = b"from-remote";
        fs::write(&incoming, payload).unwrap();
        let hash = *blake3::hash(payload).as_bytes();
        tracker.record_echo_suppress("p1", "from_peer.txt", hash);
        assert!(tracker.scan_pair(&pair, false).is_empty());

        // Local modification triggers outbound sync
        let f_new = dir.join("local_edit.txt");
        fs::write(&f_new, b"hello").unwrap();
        let pending = tracker.scan_pair(&pair, false);
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].1, "local_edit.txt");

        let _ = fs::remove_dir_all(&dir);
    }
}
