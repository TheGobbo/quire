#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(
    not(verus_keep_ghost),
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "snake_case")
)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum DuplexMode {
    /// Standard automatic duplex: interleaved Front 1, Back 1, Front 2, Back 2, …
    #[default]
    Duplex,
    /// Single-sided / manual duplex: all Fronts first, then all Backs (optionally reversed).
    ManualDuplex,
    /// Emit only Front sides (first pass of a two-file manual duplex print).
    FrontsOnly,
    /// Emit only Back sides (second pass of a two-file manual duplex print).
    BacksOnly,
}

impl DuplexMode {
    /// Keep separate print passes distinct on disk, including after extracting signature ZIPs.
    pub const fn filename_suffix(self) -> &'static str {
        match self {
            Self::Duplex => "",
            Self::ManualDuplex => "-manual",
            Self::FrontsOnly => "-fronts",
            Self::BacksOnly => "-backs",
        }
    }
}
