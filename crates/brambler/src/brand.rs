//! Wolf icons and artwork, embedded; everything else comes from the bundled
//! icon set. See assets/brand/ATTRIBUTION.md.

use gpui_kit::{AssetSource, SharedString};

const ART: &[(&str, &[u8])] = &[
    ("brand/art-boot.svg", include_bytes!("../assets/brand/art-boot.svg")),
    ("brand/art-files.svg", include_bytes!("../assets/brand/art-files.svg")),
    ("brand/art-git.svg", include_bytes!("../assets/brand/art-git.svg")),
    ("brand/art-home.svg", include_bytes!("../assets/brand/art-home.svg")),
    ("brand/art-live.svg", include_bytes!("../assets/brand/art-live.svg")),
    ("brand/art-procs.svg", include_bytes!("../assets/brand/art-procs.svg")),
    ("brand/art-units.svg", include_bytes!("../assets/brand/art-units.svg")),
    ("brand/art-web.svg", include_bytes!("../assets/brand/art-web.svg")),
    ("brand/ico/wolf-howl.svg", include_bytes!("../assets/brand/ico/wolf-howl.svg")),
];

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui_kit::Result<Option<std::borrow::Cow<'static, [u8]>>> {
        match ART.iter().chain(crate::cod::FILES.iter()).find(|a| a.0 == path) {
            Some(a) => Ok(Some(a.1.into())),
            None => gpui_kit::assets::AllAssets.load(path),
        }
    }
    fn list(&self, path: &str) -> gpui_kit::Result<Vec<SharedString>> {
        gpui_kit::assets::AllAssets.list(path)
    }
}

/// Claude and agy keep their own colours so they read at a glance.
pub fn own_color(name: &str) -> Option<u32> {
    match name {
        "bot" => Some(0xd97757),
        "sparkles" => Some(0xf0d9a0),
        _ => None,
    }
}
