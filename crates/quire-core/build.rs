//! Emits `QUIRE_CALVER`, the ISO CalVer form of the Cargo package version
//! (`YYYY.M.D` -> `YYYY.MM.DD`, `YYYY.M.D+N` -> `YYYY.MM.DD.N`).

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let full = std::env::var("CARGO_PKG_VERSION").expect("CARGO_PKG_VERSION");
    let y: u32 = std::env::var("CARGO_PKG_VERSION_MAJOR")
        .expect("CARGO_PKG_VERSION_MAJOR")
        .parse()
        .expect("valid major");
    let m: u32 = std::env::var("CARGO_PKG_VERSION_MINOR")
        .expect("CARGO_PKG_VERSION_MINOR")
        .parse()
        .expect("valid minor");
    let d: u32 = std::env::var("CARGO_PKG_VERSION_PATCH")
        .expect("CARGO_PKG_VERSION_PATCH")
        .parse()
        .expect("valid patch");
    assert!(
        (1000..=9999).contains(&y) && (1..=12).contains(&m) && (1..=31).contains(&d),
        "workspace version `{full}` must have date components YYYY.M.D"
    );
    let calver = match full.split_once('+') {
        None => format!("{y:04}.{m:02}.{d:02}"),
        Some((_, suffix)) => {
            let n: u32 = suffix
                .parse()
                .ok()
                .filter(|&n| n >= 2 && !suffix.starts_with('0'))
                .unwrap_or_else(|| {
                    panic!("workspace version `{full}` hotfix suffix must be `+N` (N >= 2)")
                });
            format!("{y:04}.{m:02}.{d:02}.{n}")
        }
    };
    println!("cargo:rustc-env=QUIRE_CALVER={calver}");
}
