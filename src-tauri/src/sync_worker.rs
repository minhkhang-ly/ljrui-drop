use crate::state::SyncPairConfig;
use core_transfer::discovery::now_unix;
use core_transfer::engine::{compute_file_blake3, SyncTargetHandler, TransferEngine};
use core_transfer::sanitize::sanitize_relative_path;
use platform_bridge::{NativePlatform, PlatformProvider};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::UNIX_EPOCH;
use walkdir::WalkDir;

const MAX_SYNC_ACTIVITY_LOGS: usize = 30;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncActivityLog {
    pub timestamp: u64,
    pub pair_id: String,
    pub action: String, // "sent" | "received" | "deleted" | "conflict"
    pub rel_path: String,
    pub detail: String,
}

#[derive(Default)]
pub struct SyncScanResult {
    /// `(full_path, rel_path, previous_base_hash_hex)`
    pub to_send: Vec<(PathBuf, String, Option<String>)>,
    /// Relative paths deleted locally since previous scan
    pub deleted_paths: Vec<String>,
}

#[derive(Default)]
pub struct SyncStateTracker {
    /// `(pair_id, rel_path) -> (size, mtime_nanos, blake3_hash)`
    pub files: HashMap<(String, String), (u64, u128, [u8; 32])>,
    /// `(pair_id, rel_path) -> blake3_hash` recently written by incoming sync (suppress echo back)
    pub echo_suppress: HashMap<(String, String), [u8; 32]>,
    /// `(pair_id, rel_path)` recently deleted by incoming sync (suppress delete echo back)
    pub echo_suppress_deletes: HashSet<(String, String)>,
    pub seeded_pairs: HashSet<String>,
}

impl SyncStateTracker {
    pub fn record_echo_suppress(&mut self, pair_id: &str, rel_path: &str, hash: [u8; 32]) {
        let key = (pair_id.to_string(), rel_path.to_string());
        self.echo_suppress_deletes.remove(&key);
        self.echo_suppress.insert(key, hash);
    }

    pub fn record_delete_echo_suppress(&mut self, pair_id: &str, rel_path: &str) {
        let key = (pair_id.to_string(), rel_path.to_string());
        self.echo_suppress.remove(&key);
        self.files.remove(&key);
        self.echo_suppress_deletes.insert(key);
    }

    pub fn scan_pair(&mut self, pair: &SyncPairConfig, force_all: bool) -> SyncScanResult {
        let root = Path::new(&pair.local_dir);
        if !pair.enabled || !root.is_dir() {
            return SyncScanResult::default();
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
                .map(|d| d.as_nanos())
                .unwrap_or(0);

            let key = (pair.id.clone(), rel_str.clone());
            present_keys.insert(key.clone());
            self.echo_suppress_deletes.remove(&key);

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

            let prev_hash_hex = self.files.get(&key).map(|&(_, _, h)| hex::encode(h));
            let changed = match self.files.get(&key) {
                Some(&(_, _, prev_hash)) => force_all || prev_hash != hash,
                None => true,
            };

            self.files.insert(key, (size, mtime, hash));

            if changed && (!is_first_seed || force_all) {
                to_send.push((entry.path().to_path_buf(), rel_str, prev_hash_hex));
            }
        }

        let mut deleted_paths = Vec::new();
        if !is_first_seed {
            for (pid, rel) in self.files.keys() {
                if pid == &pair.id && !present_keys.contains(&(pid.clone(), rel.clone())) {
                    if !self
                        .echo_suppress_deletes
                        .remove(&(pair.id.clone(), rel.clone()))
                    {
                        deleted_paths.push(rel.clone());
                    }
                }
            }
        }

        // Retain entries belonging to other pairs OR still present in this pair
        self.files.retain(|k, _| k.0 != pair.id || present_keys.contains(k));
        self.seeded_pairs.insert(pair.id.clone());

        SyncScanResult {
            to_send,
            deleted_paths,
        }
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

pub struct SyncRuntime {
    pairs: RwLock<Vec<SyncPairConfig>>,
    tracker: Mutex<SyncStateTracker>,
    activity_logs: RwLock<VecDeque<SyncActivityLog>>,
    on_activity: RwLock<Option<Arc<dyn Fn(Vec<SyncActivityLog>) + Send + Sync>>>,
    engine: TransferEngine,
    platform: NativePlatform,
}

impl SyncRuntime {
    pub fn new(
        initial_pairs: Vec<SyncPairConfig>,
        engine: TransferEngine,
        platform: NativePlatform,
    ) -> Self {
        Self {
            pairs: RwLock::new(initial_pairs),
            tracker: Mutex::new(SyncStateTracker::default()),
            activity_logs: RwLock::new(VecDeque::with_capacity(MAX_SYNC_ACTIVITY_LOGS)),
            on_activity: RwLock::new(None),
            engine,
            platform,
        }
    }

    fn has_enough_disk_space(&self, dir: &Path, min_free_gb: u64) -> bool {
        if min_free_gb == 0 {
            return true;
        }
        let min_bytes = min_free_gb.saturating_mul(1024 * 1024 * 1024);
        match self.platform.available_disk_bytes(dir) {
            Some(avail) => avail >= min_bytes,
            None => true,
        }
    }

    pub fn set_on_activity(&self, cb: Arc<dyn Fn(Vec<SyncActivityLog>) + Send + Sync>) {
        *self.on_activity.write().unwrap() = Some(cb);
    }

    pub fn record_activity(&self, pair_id: &str, action: &str, rel_path: &str, detail: String) {
        let snapshot = {
            let mut logs = self.activity_logs.write().unwrap();
            logs.push_front(SyncActivityLog {
                timestamp: now_unix(),
                pair_id: pair_id.to_string(),
                action: action.to_string(),
                rel_path: rel_path.to_string(),
                detail,
            });
            while logs.len() > MAX_SYNC_ACTIVITY_LOGS {
                logs.pop_back();
            }
            logs.iter().cloned().collect::<Vec<_>>()
        };
        if let Some(cb) = self.on_activity.read().unwrap().as_ref() {
            cb(snapshot);
        }
    }

    pub fn get_activity_logs(&self) -> Vec<SyncActivityLog> {
        self.activity_logs.read().unwrap().iter().cloned().collect()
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
        tracker
            .echo_suppress_deletes
            .retain(|(id, _)| active_ids.contains(id));
    }

    pub async fn run_scan(self: &Arc<Self>, target_pair_id: Option<&str>, force_all: bool) -> usize {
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
            if pair.sync_mode == "pull_only" {
                continue;
            }
            let Some(peer) = online_peers
                .iter()
                .find(|p| p.device_id == pair.peer_id && p.online && p.is_trusted)
            else {
                continue;
            };
            let peer_id = peer.device_id.clone();
            let peer_display = peer.alias.clone().unwrap_or_else(|| peer.device_name.clone());
            let root = PathBuf::from(&pair.local_dir);
            if !root.is_dir() {
                let _ = fs::create_dir_all(&root);
                continue;
            }

            let scan = {
                let mut tracker = self.tracker.lock().unwrap();
                tracker.scan_pair(&pair, force_all)
            };

            for (full_path, rel_path, base_hash_hex) in scan.to_send {
                let eng = self.engine.clone();
                let rt = self.clone();
                let pid = peer_id.clone();
                let pname = peer_display.clone();
                let pair_id = pair.id.clone();
                let root_c = root.clone();
                dispatched += 1;
                tokio::spawn(async move {
                    match eng
                        .send_sync_file(&pid, &pair_id, &root_c, &full_path, base_hash_hex)
                        .await
                    {
                        Ok(_) => {
                            rt.record_activity(
                                &pair_id,
                                "sent",
                                &rel_path,
                                format!("Đã gửi sang {}", pname),
                            );
                        }
                        Err(err) => {
                            tracing::debug!("Sync send_sync_file failed: {}", err);
                        }
                    }
                });
            }

            if pair.sync_deletes {
                for rel_path in scan.deleted_paths {
                    let eng = self.engine.clone();
                    let rt = self.clone();
                    let pid = peer_id.clone();
                    let pname = peer_display.clone();
                    let pair_id = pair.id.clone();
                    dispatched += 1;
                    tokio::spawn(async move {
                        match eng.send_sync_delete(&pid, &pair_id, &rel_path).await {
                            Ok(()) => {
                                rt.record_activity(
                                    &pair_id,
                                    "deleted",
                                    &rel_path,
                                    format!("Đã đồng bộ xóa sang {}", pname),
                                );
                            }
                            Err(err) => {
                                tracing::debug!("Sync send_sync_delete failed: {}", err);
                            }
                        }
                    });
                }
            }
        }

        dispatched
    }
}

impl SyncTargetHandler for SyncRuntime {
    fn resolve_dest_path(
        &self,
        pair_id: &str,
        peer_id: &str,
        rel_path: &str,
        _base_hash_hex: Option<&str>,
    ) -> Option<PathBuf> {
        let pair = {
            let guard = self.pairs.read().unwrap();
            guard
                .iter()
                .find(|p| p.enabled && p.id == pair_id && p.peer_id == peer_id)
                .cloned()
        }?;
        if pair.sync_mode == "push_only" {
            return None;
        }
        if is_sync_ignored(rel_path, &pair.ignore_patterns) {
            return None;
        }
        let local_root = PathBuf::from(&pair.local_dir);
        if !self.has_enough_disk_space(&local_root, pair.min_free_disk_gb) {
            self.record_activity(
                pair_id,
                "conflict",
                rel_path,
                format!("Tạm dừng nhận: ổ đĩa trống dưới {} GB", pair.min_free_disk_gb),
            );
            return None;
        }
        Some(local_root.join(rel_path))
    }

    fn on_sync_file_received(
        &self,
        pair_id: &str,
        rel_path: &str,
        _dest_path: &Path,
        blake3_hash: [u8; 32],
        delta_saved_bytes: u64,
    ) {
        {
            let mut tracker = self.tracker.lock().unwrap();
            tracker.record_echo_suppress(pair_id, rel_path, blake3_hash);
        }
        let peer_name = self
            .pairs
            .read()
            .unwrap()
            .iter()
            .find(|p| p.id == pair_id)
            .map(|p| p.peer_name.clone())
            .unwrap_or_else(|| "Peer".to_string());
        if delta_saved_bytes > 0 {
            let saved_mb = delta_saved_bytes as f64 / (1024.0 * 1024.0);
            self.record_activity(
                pair_id,
                "delta",
                rel_path,
                format!("Delta tiết kiệm {:.1} MB từ {}", saved_mb, peer_name),
            );
        } else {
            self.record_activity(
                pair_id,
                "received",
                rel_path,
                format!("Đã nhận từ {}", peer_name),
            );
        }
    }

    fn on_sync_conflict(&self, pair_id: &str, rel_path: &str, backup_path: &Path) {
        let backup_name = backup_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("conflict");
        self.record_activity(
            pair_id,
            "conflict",
            rel_path,
            format!("Đã giữ bản sao xung đột: {}", backup_name),
        );
    }

    fn on_sync_delete_received(&self, pair_id: &str, peer_id: &str, rel_path: &str) {
        let Ok(clean_rel) = sanitize_relative_path(rel_path) else {
            return;
        };
        let pair_opt = {
            let guard = self.pairs.read().unwrap();
            guard
                .iter()
                .find(|p| {
                    p.enabled
                        && p.sync_deletes
                        && p.sync_mode != "push_only"
                        && p.id == pair_id
                        && p.peer_id == peer_id
                })
                .cloned()
        };
        let Some(pair) = pair_opt else {
            return;
        };
        if is_sync_ignored(rel_path, &pair.ignore_patterns) {
            return;
        }

        {
            let mut tracker = self.tracker.lock().unwrap();
            tracker.record_delete_echo_suppress(pair_id, rel_path);
        }

        let target = PathBuf::from(&pair.local_dir).join(&clean_rel);
        if target.is_file() {
            if fs::remove_file(&target).is_ok() {
                self.record_activity(
                    pair_id,
                    "deleted",
                    rel_path,
                    format!("Đã xóa theo yêu cầu từ {}", pair.peer_name),
                );
            }
        }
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
    fn sync_tracker_detects_changes_deletes_and_suppresses_echo() {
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
            sync_deletes: true,
            sync_mode: "bidirectional".to_string(),
            min_free_disk_gb: 2,
        };

        let mut tracker = SyncStateTracker::default();
        // First scan seeds existing files without blasting on startup
        let seed_scan = tracker.scan_pair(&pair, false);
        assert!(seed_scan.to_send.is_empty());
        assert!(seed_scan.deleted_paths.is_empty());

        // Echo-suppressed write from remote peer is NOT sent back
        let incoming = dir.join("from_peer.txt");
        let payload = b"from-remote";
        fs::write(&incoming, payload).unwrap();
        let hash = *blake3::hash(payload).as_bytes();
        tracker.record_echo_suppress("p1", "from_peer.txt", hash);
        let after_echo = tracker.scan_pair(&pair, false);
        assert!(after_echo.to_send.is_empty());

        // Local modification triggers outbound sync with base hash
        let f_new = dir.join("local_edit.txt");
        fs::write(&f_new, b"hello").unwrap();
        let pending = tracker.scan_pair(&pair, false);
        assert_eq!(pending.to_send.len(), 1);
        assert_eq!(pending.to_send[0].1, "local_edit.txt");
        assert!(pending.to_send[0].2.is_none());

        // Updating an existing file captures previous base hash
        fs::write(&f_existing, b"v2-updated").unwrap();
        let edit_scan = tracker.scan_pair(&pair, false);
        assert_eq!(edit_scan.to_send.len(), 1);
        assert_eq!(edit_scan.to_send[0].1, "existing.txt");
        assert_eq!(
            edit_scan.to_send[0].2.as_deref(),
            Some(hex::encode(blake3::hash(b"v1").as_bytes()).as_str())
        );

        // Local deletion reports deleted_paths
        fs::remove_file(&f_new).unwrap();
        let del_scan = tracker.scan_pair(&pair, false);
        assert_eq!(del_scan.deleted_paths, vec!["local_edit.txt".to_string()]);

        // Echo-suppressed deletion from remote does NOT bounce back
        fs::remove_file(&incoming).unwrap();
        tracker.record_delete_echo_suppress("p1", "from_peer.txt");
        let echo_del_scan = tracker.scan_pair(&pair, false);
        assert!(echo_del_scan.deleted_paths.is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn sync_runtime_enforces_push_only_and_pull_only_modes() {
        let dir = std::env::temp_dir().join(format!("ljruidrop_syncmode_{}", Uuid::new_v4()));
        let sync_dir = dir.join("sync");
        fs::create_dir_all(&sync_dir).unwrap();

        let mut cfg = core_transfer::engine::EngineConfig::new(
            "SyncModeTest".into(),
            dir.join("data"),
            dir.join("dl"),
        );
        cfg.tcp_port = 0;
        cfg.enable_discovery = false;
        let engine = TransferEngine::start(cfg).await.unwrap();

        let push_pair = SyncPairConfig {
            id: "push-1".into(),
            local_dir: sync_dir.to_string_lossy().to_string(),
            peer_id: "peer-x".into(),
            peer_name: "PeerX".into(),
            enabled: true,
            ignore_patterns: default_sync_ignores(),
            sync_deletes: true,
            sync_mode: "push_only".into(),
            min_free_disk_gb: 0,
        };
        let pull_pair = SyncPairConfig {
            id: "pull-1".into(),
            local_dir: sync_dir.to_string_lossy().to_string(),
            peer_id: "peer-x".into(),
            peer_name: "PeerX".into(),
            enabled: true,
            ignore_patterns: default_sync_ignores(),
            sync_deletes: true,
            sync_mode: "pull_only".into(),
            min_free_disk_gb: 0,
        };

        let rt = Arc::new(SyncRuntime::new(
            vec![push_pair, pull_pair],
            engine.clone(),
            platform_bridge::native_platform(),
        ));

        // push_only blocks incoming writes from remote peer
        assert!(rt
            .resolve_dest_path("push-1", "peer-x", "incoming.txt", None)
            .is_none());
        // pull_only allows incoming writes from remote peer
        assert!(rt
            .resolve_dest_path("pull-1", "peer-x", "incoming.txt", None)
            .is_some());
        // pull_only never scans/pushes local files outbound
        fs::write(sync_dir.join("local.txt"), b"hello").unwrap();
        assert_eq!(rt.run_scan(Some("pull-1"), true).await, 0);

        engine.shutdown();
        let _ = fs::remove_dir_all(&dir);
    }
}
