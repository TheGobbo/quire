include!(concat!(env!("OUT_DIR"), "/embedded_ui_gen.rs"));

/// Returns `true` when `web/dist` was present at compile time and embedded into the binary.
pub fn has_ui() -> bool {
    !ASSETS.is_empty()
}

/// Looks up an exact static UI asset by leading-slash URL path (e.g. `"/assets/index-abc.js"`).
pub fn lookup(path: &str) -> Option<&'static EmbeddedAsset> {
    ASSETS.iter().find(|a| a.path == path)
}

/// Returns the embedded Studio SPA entry document (`/studio.html`, falling back to `/index.html`), if built.
pub fn spa_index() -> Option<&'static EmbeddedAsset> {
    lookup("/studio.html").or_else(|| lookup("/index.html"))
}

/// Hashed Vite assets under `/assets/` are safe to cache immutably.
pub fn is_immutable_asset(path: &str) -> bool {
    path.starts_with("/assets/")
}
