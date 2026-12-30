//! Compiled ClassicKit palettes layered over the framework's Classic controls.
use std::sync::{Arc, LazyLock};

use craft::theme::{ColorToken, Rgba, ThemeDef, ThemeId, builtins};
use egui::Color32;

use crate::theme::Appearance;
use crate::theme_shared::{self as shared, Palette};

static CLASSIC: LazyLock<Option<Arc<ThemeDef>>> = LazyLock::new(|| make(shared::CLASSIC, "fin.classic", "Classic"));
static PINK: LazyLock<Option<Arc<ThemeDef>>> = LazyLock::new(|| make(shared::PINK, "fin.pink", "Pink"));

pub(crate) fn palette(theme: Appearance) -> Option<Palette> {
    match theme {
        Appearance::Classic => Some(shared::CLASSIC),
        Appearance::Pink => Some(shared::PINK),
        _ => None,
    }
}

pub(crate) fn definition(theme: Appearance) -> Option<Arc<ThemeDef>> {
    match theme {
        Appearance::Classic => CLASSIC.clone(),
        Appearance::Pink => PINK.clone(),
        _ => None,
    }
}

pub(crate) fn color(rgb: u32) -> Color32 {
    Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

fn make(p: Palette, id: &str, name: &str) -> Option<Arc<ThemeDef>> {
    let mut theme = builtins().iter().find(|t| t.id.as_str() == "craft.classic")?.clone();
    theme.id = ThemeId::parse(id).ok()?;
    theme.name = name.into();
    let rgba = |c| Rgba::rgb((c >> 16) as u8, (c >> 8) as u8, c as u8);
    theme.seeds.accent = rgba(p.selection);
    theme.seeds.neutral = rgba(p.face);
    for (path, value) in [
        ("surface.background", p.face),
        ("surface.chrome", p.face),
        ("surface.panel", p.face),
        ("surface.raised", p.face),
        ("surface.control", p.face),
        ("surface.sunken", p.input),
        ("surface.title", p.navy),
        ("surface.canvas", p.workspace),
        ("surface.page", p.input),
        ("surface.knob", p.face),
        ("text.normal", p.ink),
        ("text.muted", p.muted),
        ("text.faint", p.muted),
        ("text.disabled", p.muted),
        ("text.on_accent", p.title_ink),
        ("text.on_selected", p.title_ink),
        ("text.on_strong", p.ink),
        ("accent.solid", p.selection),
        ("accent.strong", p.face),
        ("accent.strong_hover", p.row),
        ("accent.strong_pressed", p.selected_surface),
        ("state.hover", p.row),
        ("state.pressed", p.selected_surface),
        ("state.selected", p.selection),
        ("state.selected_hover", p.selection),
        ("edge.light", p.light),
        ("edge.dark", p.dark),
        ("line.border", p.shadow),
        ("line.divider", p.shadow),
        ("line.control_edge", p.dark),
    ] {
        if let Some(token) = ColorToken::from_path(path) {
            theme.pins.light.refs.remove(&token);
            theme.pins.light.colors.insert(token, rgba(value));
        }
    }
    Some(Arc::new(theme))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn saved_fork_themes_survive() {
        for theme in [Appearance::Classic, Appearance::Pink] {
            let saved = serde_json::to_string(&theme).unwrap();
            assert_eq!(serde_json::from_str::<Appearance>(&saved).unwrap(), theme);
            assert!(definition(theme).is_some());
        }
        assert_eq!(Appearance::default(), Appearance::Classic);
    }
    #[test]
    fn classic_palette_contrast() {
        use craft::theme::contrast_ratio;
        let rgb = |c: u32| Rgba::rgb((c >> 16) as u8, (c >> 8) as u8, c as u8);
        const TEXT_CONTRAST: f64 = 4.5;
        const CONTROL_CONTRAST: f64 = 3.0;
        for p in [shared::CLASSIC, shared::PINK] {
            for surface in [p.face, p.input, p.ruler_face] {
                assert!(contrast_ratio(rgb(p.ink), rgb(surface)) >= TEXT_CONTRAST);
                assert!(contrast_ratio(rgb(p.muted), rgb(surface)) >= TEXT_CONTRAST);
            }
            let mid = color(p.navy).lerp_to_gamma(color(p.blue), p.caption_blend / 100.0);
            let mid = Rgba::rgb(mid.r(), mid.g(), mid.b());
            assert!(contrast_ratio(rgb(p.title_ink), mid) >= TEXT_CONTRAST);
            assert!(contrast_ratio(rgb(p.title_ink), rgb(p.selection)) >= TEXT_CONTRAST);
            assert!(contrast_ratio(rgb(p.dark), rgb(p.face)) >= CONTROL_CONTRAST);
        }
    }
}
