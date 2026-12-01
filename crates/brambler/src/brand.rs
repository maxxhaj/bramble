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
    ("brand/ico/agy.svg", include_bytes!("../assets/brand/ico/agy.svg")),
    ("brand/ico/claude.svg", include_bytes!("../assets/brand/ico/claude.svg")),
    ("brand/ico/direwolf.svg", include_bytes!("../assets/brand/ico/direwolf.svg")),
    ("brand/ico/files.svg", include_bytes!("../assets/brand/ico/files.svg")),
    ("brand/ico/git.svg", include_bytes!("../assets/brand/ico/git.svg")),
    ("brand/ico/home.svg", include_bytes!("../assets/brand/ico/home.svg")),
    ("brand/ico/live.svg", include_bytes!("../assets/brand/ico/live.svg")),
    ("brand/ico/procs.svg", include_bytes!("../assets/brand/ico/procs.svg")),
    ("brand/ico/search.svg", include_bytes!("../assets/brand/ico/search.svg")),
    ("brand/ico/services.svg", include_bytes!("../assets/brand/ico/services.svg")),
    ("brand/ico/sessions.svg", include_bytes!("../assets/brand/ico/sessions.svg")),
    ("brand/ico/shell.svg", include_bytes!("../assets/brand/ico/shell.svg")),
    ("brand/ico/team.svg", include_bytes!("../assets/brand/ico/team.svg")),
    ("brand/ico/web.svg", include_bytes!("../assets/brand/ico/web.svg")),
    ("brand/ico/client.svg", include_bytes!("../assets/brand/ico/client.svg")),
    ("brand/ico/wolf-howl.svg", include_bytes!("../assets/brand/ico/wolf-howl.svg")),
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

/// The wolf version of a plain icon name: the familiar symbol with the wolf in
/// it. Tiny controls (close, zoom, chevrons, arrows) stay plain.
pub fn wolf_for(name: &str) -> Option<&'static str> {
    Some(match name {
        "bot" => "claude",
        "sparkles" => "agy",
        "terminal" => "shell",
        "layout-grid" => "home",
        "square-terminal" => "live",
        "folder-open" | "folder" => "files",
        "git-branch" => "git",
        "globe" => "web",
        "braces" => "client",
        "cpu" => "procs",
        "server-cog" => "services",
        "users" => "team",
        "search" => "search",
        "panel-left" => "sessions",
        _ => return None,
    })
}

/// Claude and agy keep their own colours so they read at a glance.
pub fn own_color(name: &str) -> Option<u32> {
    match name {
        "bot" => Some(0xd97757),
        "sparkles" => Some(0xf0d9a0),
        _ => None,
    }
}
