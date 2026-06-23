use std::fs;
use std::path::PathBuf;

use crate::config::{cache_dir, history_dir};
use crate::models::UsageSnapshot;

/// 缓存某厂商的最新快照（失败时回退用）
pub fn write_cache(snapshot: &UsageSnapshot) {
    let path = cache_dir().join(format!("{:?}.json", snapshot.vendor));
    if let Ok(s) = serde_json::to_string_pretty(snapshot) {
        let _ = fs::write(path, s);
    }
}

/// 读取缓存快照
pub fn read_cache(vendor: &crate::models::Vendor) -> Option<UsageSnapshot> {
    let path = cache_dir().join(format!("{vendor:?}.json"));
    let s = fs::read_to_string(path).ok()?;
    let mut snap: UsageSnapshot = serde_json::from_str(&s).ok()?;
    // 标记为过期缓存
    snap.status = crate::models::Status::Stale;
    Some(snap)
}

/// 追加一条历史快照值（每个指标一条 JSONL，便于趋势图）
/// 文件名：history/{vendor}_{metric_key}.jsonl，每行 { ts, value }
pub fn append_history(vendor: &crate::models::Vendor, metric_key: &str, value: f64) {
    let dir = history_dir();
    let path = dir.join(format!("{vendor:?}_{metric_key}.jsonl"));
    let ts = chrono::Utc::now().timestamp();
    let line = serde_json::json!({ "ts": ts, "value": value }).to_string();
    // 追加写
    use std::io::Write;
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(f, "{line}");
    }
    // 简单修剪：超过 1000 行时截断保留最近 500 行
    prune_history(&path, 1000, 500);
}

/// 读取某指标最近 N 条历史值
pub fn read_history(vendor: &crate::models::Vendor, metric_key: &str, n: usize) -> Vec<f64> {
    let path: PathBuf = history_dir().join(format!("{vendor:?}_{metric_key}.jsonl"));
    let s = match fs::read_to_string(&path) {
        Ok(s) => s,
        Err(_) => return vec![],
    };
    let values: Vec<f64> = s
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter_map(|v| v.get("value").and_then(|x| x.as_f64()))
        .collect();
    let start = values.len().saturating_sub(n);
    values[start..].to_vec()
}

fn prune_history(path: &PathBuf, max: usize, keep: usize) {
    let s = match fs::read_to_string(path) {
        Ok(s) => s,
        Err(_) => return,
    };
    let lines: Vec<&str> = s.lines().collect();
    if lines.len() < max {
        return;
    }
    let start = lines.len().saturating_sub(keep);
    let kept = lines[start..].join("\n") + "\n";
    let _ = fs::write(path, kept);
}
