//! How HyperTask looks: rustyfiles' palette, its light/dark/black choice, accent, window material and theme folder.

pub mod accent;
pub mod kit;
pub mod palette;
pub mod resolve;
pub mod rf_settings;
pub mod theme_folder;
pub mod watch;

use gpui_kit::component::theme::{Theme, ThemeMode};
use gpui_kit::{App, Window, WindowAppearance};

pub use resolve::{Look, Sources, resolve};

pub fn is_dark(appearance: WindowAppearance) -> bool {
    matches!(
        appearance,
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    )
}

/// Puts a look on the window and on gpui-kit's components.
pub fn apply(look: &Look, rf: &rf_settings::RfLook, window: &mut Window, cx: &mut App) {
    let mode = if look.palette.dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    // switching the mode loads gpui-kit's registered theme for it, so the colours go on in a second step
    Theme::change(mode, None, cx);
    Theme::update(cx, |t| kit::apply_to_kit(look, &mut t.colors));
    apply_font(rf, window, cx);
    window.set_background_appearance(look.material);
}

/// rustyfiles' font and text size, so HyperTask writes as the file manager next to it does (the font chosen in its
/// Settings, else Windows 11's Segoe UI Variable). Switching the theme's mode loads gpui-kit's theme again, so this goes
/// on after it every time.
pub fn apply_font(rf: &rf_settings::RfLook, window: &mut Window, cx: &mut App) {
    static SEGOE_VARIABLE: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
        let windir = std::env::var_os("WINDIR").unwrap_or_else(|| r"C:\Windows".into());
        std::path::Path::new(&windir).join(r"Fonts\SegUIVar.ttf").exists()
    });
    let rem = rf.rem();
    let font = rf.ui_font(*SEGOE_VARIABLE);
    Theme::update(cx, |t| {
        if let Some(f) = font {
            t.font_family = f.into();
        }
        t.font_size = gpui_kit::px(rem);
    });
    window.set_rem_size(gpui_kit::px(rem));
}
