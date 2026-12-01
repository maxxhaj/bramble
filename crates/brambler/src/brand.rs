//! Wolf icons and artwork, embedded; everything else comes from the bundled
//! icon set. See assets/brand/ATTRIBUTION.md.

use gpui_kit::{AssetSource, SharedString};

const ART: &[(&str, &[u8])] = &[
    ("brand/art-boot.svg", include_bytes!("../assets/brand/art-boot.svg")),
    ("brand/art-files.svg", include_bytes!("../assets/brand/art-files.svg")),
    ("brand/art-home.svg", include_bytes!("../assets/brand/art-home.svg")),
    ("brand/art-live.svg", include_bytes!("../assets/brand/art-live.svg")),
    ("brand/art-procs.svg", include_bytes!("../assets/brand/art-procs.svg")),
    ("brand/art-units.svg", include_bytes!("../assets/brand/art-units.svg")),
    ("brand/ico/beast-eye.svg", include_bytes!("../assets/brand/ico/beast-eye.svg")),
    ("brand/ico/cave-entrance.svg", include_bytes!("../assets/brand/ico/cave-entrance.svg")),
    ("brand/ico/claw-slashes.svg", include_bytes!("../assets/brand/ico/claw-slashes.svg")),
    ("brand/ico/claws.svg", include_bytes!("../assets/brand/ico/claws.svg")),
    ("brand/ico/direwolf.svg", include_bytes!("../assets/brand/ico/direwolf.svg")),
    ("brand/ico/fangs.svg", include_bytes!("../assets/brand/ico/fangs.svg")),
    ("brand/ico/fox-head.svg", include_bytes!("../assets/brand/ico/fox-head.svg")),
    ("brand/ico/grasping-claws.svg", include_bytes!("../assets/brand/ico/grasping-claws.svg")),
    ("brand/ico/moon-claws.svg", include_bytes!("../assets/brand/ico/moon-claws.svg")),
    ("brand/ico/paw-front.svg", include_bytes!("../assets/brand/ico/paw-front.svg")),
    ("brand/ico/paw-print.svg", include_bytes!("../assets/brand/ico/paw-print.svg")),
    ("brand/ico/wolf-head.svg", include_bytes!("../assets/brand/ico/wolf-head.svg")),
    ("brand/ico/wolf-howl.svg", include_bytes!("../assets/brand/ico/wolf-howl.svg")),
    ("brand/ico/wolf-trap.svg", include_bytes!("../assets/brand/ico/wolf-trap.svg")),
];

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui_kit::Result<Option<std::borrow::Cow<'static, [u8]>>> {
        match ART.iter().find(|a| a.0 == path) {
            Some(a) => Ok(Some(a.1.into())),
            None => gpui_kit::assets::AllAssets.load(path),
        }
    }
    fn list(&self, path: &str) -> gpui_kit::Result<Vec<SharedString>> {
        gpui_kit::assets::AllAssets.list(path)
    }
}

/// The wolf-family glyph standing in for a plain icon name. Tiny controls
/// (close, zoom, chevrons, arrows) stay plain so they remain readable.
pub fn wolf_for(name: &str) -> Option<&'static str> {
    Some(match name {
        "layout-grid" => "wolf-howl",
        "square-terminal" => "beast-eye",
        "folder-open" | "folder" => "cave-entrance",
        "cpu" => "paw-print",
        "server-cog" => "claws",
        "bot" => "wolf-head",
        "sparkles" => "fox-head",
        "terminal" => "claw-slashes",
        "users" => "direwolf",
        "panel-left" => "paw-front",
        "external-link" => "wolf-trap",
        "shield" => "fangs",
        "search" => "beast-eye",
        "git-branch" => "grasping-claws",
        _ => return None,
    })
}
