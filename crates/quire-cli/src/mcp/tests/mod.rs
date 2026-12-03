mod contracts;
mod library;
mod pdf;
mod schema;
mod tools;
mod validation;

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use base64::Engine as _;

use crate::host::HostServices;

fn temp_mcp_host(tag: &str) -> (PathBuf, Arc<HostServices>) {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!("quire-mcp-{tag}-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let host = Arc::new(HostServices::with_data_root(root.clone()));
    (root, host)
}

fn encode_base64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}
