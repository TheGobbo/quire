use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use quire_core::typeset::FontRegistry;

/// The four Liberation Serif faces, embedded once. The engine registers them below, and the
/// embedded Studio UI serves the same bytes at `/fonts/LiberationSerif-*.ttf` (`build.rs`).
pub(crate) static LIBERATION_SERIF_REGULAR: &[u8] =
    include_bytes!("../../../../web/public/fonts/LiberationSerif-Regular.ttf");
pub(crate) static LIBERATION_SERIF_ITALIC: &[u8] =
    include_bytes!("../../../../web/public/fonts/LiberationSerif-Italic.ttf");
pub(crate) static LIBERATION_SERIF_BOLD: &[u8] =
    include_bytes!("../../../../web/public/fonts/LiberationSerif-Bold.ttf");
pub(crate) static LIBERATION_SERIF_BOLD_ITALIC: &[u8] =
    include_bytes!("../../../../web/public/fonts/LiberationSerif-BoldItalic.ttf");

/// Minimal open-source Latin book serif bundled with Quire so every platform (Windows, macOS,
/// NixOS, Alpine, minimal containers) always has the default `"Liberation Serif"` family available
/// out of the box, matching Browser WASM mode (`FOUNDATION.md` §3).
pub(super) const BUNDLED_LIBERATION_SERIF: &[&[u8]] = &[
    LIBERATION_SERIF_REGULAR,
    LIBERATION_SERIF_ITALIC,
    LIBERATION_SERIF_BOLD,
    LIBERATION_SERIF_BOLD_ITALIC,
];

pub fn shared_system_fonts() -> Arc<FontRegistry> {
    static SYSTEM_FONTS: OnceLock<Arc<FontRegistry>> = OnceLock::new();
    Arc::clone(SYSTEM_FONTS.get_or_init(|| Arc::new(discover_system_fonts())))
}

fn discover_windows_system_fonts(reg: &mut FontRegistry) {
    let win_dir = env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".to_string());
    let fonts_dir = PathBuf::from(win_dir).join("Fonts");
    if !fonts_dir.is_dir() {
        return;
    }

    for name in [
        "georgia.ttf",
        "georgiai.ttf",
        "georgiab.ttf",
        "georgiaz.ttf",
        "times.ttf",
        "timesi.ttf",
        "timesbd.ttf",
        "timesbi.ttf",
        "cambria.ttc",
        "cambriai.ttf",
        "cambriab.ttf",
        "cambriaz.ttf",
    ] {
        let p = fonts_dir.join(name);
        if let Some(s) = p.to_str() {
            load_font_if_exists(reg, s);
        }
    }

    let script_groups: &[&[&[&str]]] = &[
        // Arabic / Hebrew / general RTL
        &[
            &["arial.ttf", "arialbd.ttf"],
            &["tahoma.ttf", "tahomabd.ttf"],
        ],
        &[&["david.ttf", "davidbd.ttf"]],
        // South & Southeast Asian scripts
        &[
            &["Nirmala.ttf", "NirmalaB.ttf"],
            &["nirmala.ttf", "nirmalab.ttf"],
        ],
        &[&["leelawui.ttf", "leelauib.ttf"]],
        // CJK (Japanese, Simplified Chinese, Korean)
        &[
            &["yumin.ttf", "yumindb.ttf"],
            &["simsun.ttc"],
            &["msmincho.ttc"],
            &["malgun.ttf", "malgunbd.ttf"],
        ],
    ];
    for group in script_groups {
        for family_files in *group {
            let mut found = 0usize;
            for name in *family_files {
                let p = fonts_dir.join(name);
                if let Some(s) = p.to_str() {
                    found += load_font_if_exists(reg, s);
                }
            }
            if found > 0 {
                break;
            }
        }
    }
}

fn discover_system_fonts() -> FontRegistry {
    let mut reg = FontRegistry::new();

    // Primary Latin book serif + wide Unicode fallback (covers Latin, Polish, polytonic Greek, Cyrillic).
    let base_serifs = [
        "/usr/share/fonts/truetype/liberation/LiberationSerif-Regular.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSerif-Italic.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSerif-Bold.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSerif-BoldItalic.ttf",
        "/usr/share/fonts/liberation-serif/LiberationSerif-Regular.ttf",
        "/usr/share/fonts/liberation-serif/LiberationSerif-Italic.ttf",
        "/usr/share/fonts/liberation-serif/LiberationSerif-Bold.ttf",
        "/usr/share/fonts/liberation-serif/LiberationSerif-BoldItalic.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSerif.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSerif-Italic.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSerif-Bold.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSerif-BoldItalic.ttf",
        "/usr/share/fonts/dejavu-serif-fonts/DejaVuSerif.ttf",
        "/usr/share/fonts/dejavu-serif-fonts/DejaVuSerif-Italic.ttf",
        "/usr/share/fonts/dejavu-serif-fonts/DejaVuSerif-Bold.ttf",
        "/usr/share/fonts/dejavu-serif-fonts/DejaVuSerif-BoldItalic.ttf",
        "/System/Library/Fonts/Supplemental/Georgia.ttf",
        "/System/Library/Fonts/Supplemental/Georgia Italic.ttf",
        "/System/Library/Fonts/Supplemental/Georgia Bold.ttf",
        "/System/Library/Fonts/Supplemental/Georgia Bold Italic.ttf",
    ];
    for candidate in base_serifs {
        load_font_if_exists(&mut reg, candidate);
    }

    // Per-script multilingual book fonts (stop within each script group once the preferred
    // serif/book family is found so startup stays fast and RAM stays lean).
    let script_groups: &[&[&[&str]]] = &[
        // Arabic / Persian / Urdu
        &[
            &[
                "/usr/share/fonts/truetype/noto/NotoNaskhArabic-Regular.ttf",
                "/usr/share/fonts/truetype/noto/NotoNaskhArabic-Bold.ttf",
            ],
            &[
                "/usr/share/fonts/noto/NotoNaskhArabic-Regular.ttf",
                "/usr/share/fonts/noto/NotoNaskhArabic-Bold.ttf",
            ],
            &[
                "/usr/share/fonts/truetype/noto/NotoSansArabic-Regular.ttf",
                "/usr/share/fonts/truetype/noto/NotoSansArabic-Bold.ttf",
            ],
            &["/System/Library/Fonts/GeezaPro.ttc"],
        ],
        // Hebrew
        &[
            &[
                "/usr/share/fonts/truetype/noto/NotoSerifHebrew-Regular.ttf",
                "/usr/share/fonts/truetype/noto/NotoSerifHebrew-Bold.ttf",
            ],
            &[
                "/usr/share/fonts/noto/NotoSerifHebrew-Regular.ttf",
                "/usr/share/fonts/noto/NotoSerifHebrew-Bold.ttf",
            ],
            &[
                "/usr/share/fonts/truetype/noto/NotoSansHebrew-Regular.ttf",
                "/usr/share/fonts/truetype/noto/NotoSansHebrew-Bold.ttf",
            ],
            &["/System/Library/Fonts/Supplemental/NewPeninimMT.ttc"],
        ],
        // Bengali
        &[
            &[
                "/usr/share/fonts/truetype/noto/NotoSerifBengali-Regular.ttf",
                "/usr/share/fonts/truetype/noto/NotoSerifBengali-Bold.ttf",
            ],
            &[
                "/usr/share/fonts/noto/NotoSerifBengali-Regular.ttf",
                "/usr/share/fonts/noto/NotoSerifBengali-Bold.ttf",
            ],
            &[
                "/usr/share/fonts/truetype/noto/NotoSansBengali-Regular.ttf",
                "/usr/share/fonts/truetype/noto/NotoSansBengali-Bold.ttf",
            ],
            &["/System/Library/Fonts/KohinoorBangla.ttc"],
        ],
        // Thai
        &[
            &[
                "/usr/share/fonts/truetype/noto/NotoSerifThai-Regular.ttf",
                "/usr/share/fonts/truetype/noto/NotoSerifThai-Bold.ttf",
            ],
            &[
                "/usr/share/fonts/noto/NotoSerifThai-Regular.ttf",
                "/usr/share/fonts/noto/NotoSerifThai-Bold.ttf",
            ],
            &[
                "/usr/share/fonts/truetype/noto/NotoLoopedThai-Regular.ttf",
                "/usr/share/fonts/truetype/noto/NotoLoopedThai-Bold.ttf",
            ],
            &[
                "/usr/share/fonts/truetype/noto/NotoSansThai-Regular.ttf",
                "/usr/share/fonts/truetype/noto/NotoSansThai-Bold.ttf",
            ],
            &["/System/Library/Fonts/Thonburi.ttc"],
        ],
        // Devanagari
        &[
            &[
                "/usr/share/fonts/truetype/noto/NotoSerifDevanagari-Regular.ttf",
                "/usr/share/fonts/truetype/noto/NotoSerifDevanagari-Bold.ttf",
            ],
            &[
                "/usr/share/fonts/noto/NotoSerifDevanagari-Regular.ttf",
                "/usr/share/fonts/noto/NotoSerifDevanagari-Bold.ttf",
            ],
        ],
        // CJK (Japanese, Simplified/Traditional Chinese, Korean)
        &[
            &[
                "/usr/share/fonts/opentype/noto/NotoSerifCJK-Regular.ttc",
                "/usr/share/fonts/opentype/noto/NotoSerifCJK-Bold.ttc",
            ],
            &[
                "/usr/share/fonts/noto-cjk/NotoSerifCJK-Regular.ttc",
                "/usr/share/fonts/noto-cjk/NotoSerifCJK-Bold.ttc",
            ],
            &[
                "/usr/share/fonts/google-noto-serif-cjk-fonts/NotoSerifCJK-Regular.ttc",
                "/usr/share/fonts/google-noto-serif-cjk-fonts/NotoSerifCJK-Bold.ttc",
            ],
            &[
                "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
                "/usr/share/fonts/opentype/noto/NotoSansCJK-Bold.ttc",
            ],
            &[
                "/System/Library/Fonts/Hiragino Mincho ProN.ttc",
                "/System/Library/Fonts/AppleSDGothicNeo.ttc",
            ],
        ],
        // CJK Extension B (SIP Plane 2: rare historical / classical / Jōyō Ext-B ideographs)
        &[
            &["/usr/share/fonts/truetype/hanazono/HanaMinB.ttf"],
            &["/usr/share/fonts/opentype/hanazono/HanaMinB.ttf"],
            &["/usr/share/fonts/hanazono/HanaMinB.ttf"],
            &["/usr/share/fonts/TTF/HanaMinB.ttf"],
            &["/usr/share/fonts/truetype/plangothic/PlangothicP2-Regular.ttf"],
            &["/usr/share/fonts/opentype/plangothic/PlangothicP2-Regular.otf"],
            &["/usr/share/fonts/truetype/babelstone/BabelStoneHan.ttf"],
            &["/usr/share/fonts/truetype/cjk-extb/TW-Sung-Ext-B.ttf"],
            &["/usr/share/fonts/opentype/ipamj/ipamjm.ttf"],
            &["/usr/share/fonts/truetype/jigmo/Jigmo2.ttf"],
        ],
    ];

    for group in script_groups {
        for family_files in *group {
            let mut found = 0usize;
            for path in *family_files {
                found += load_font_if_exists(&mut reg, path);
            }
            if found > 0 {
                break;
            }
        }
    }

    discover_windows_system_fonts(&mut reg);

    // Ensure the default `"Liberation Serif"` book family is always present even on Windows,
    // macOS, NixOS, or minimal Linux environments lacking system Liberation Serif.
    let has_liberation_serif = reg
        .families()
        .iter()
        .any(|f| f.eq_ignore_ascii_case("Liberation Serif"));
    if !has_liberation_serif {
        for bytes in BUNDLED_LIBERATION_SERIF {
            reg.add_font_bytes(bytes.to_vec());
        }
    }

    reg
}

fn load_font_if_exists(reg: &mut FontRegistry, path: &str) -> usize {
    let p = Path::new(path);
    if p.exists()
        && let Ok(bytes) = fs::read(p)
    {
        let fname = p
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("system-font.ttf");
        // Liberation Serif is bundled in every Quire runtime (Native and Browser WASM), so treat
        // system Liberation Serif files as bundled (never re-embedded into `.quire` archives).
        if fname.to_ascii_lowercase().starts_with("liberationserif") {
            reg.add_font_bytes(bytes)
        } else {
            reg.add_system_font_bytes(fname, bytes)
        }
    } else {
        0
    }
}
