//! Additive contract tests for `atto-studio-themes` (public API only).

use atto_studio_themes::{
    contrast_ratio, validate_asset_path, Color, ThemeError, TEXT_CONTRAST_MIN, UI_CONTRAST_MIN,
};

#[test]
fn color_parsing_is_strict_hex() {
    let black = Color::parse("#000000").expect("black");
    assert_eq!((black.r, black.g, black.b), (0, 0, 0));
    assert_eq!(
        Color::parse("#FF8000").expect("orange").to_string(),
        "#ff8000"
    );
    assert_eq!(Color::rgb(1, 2, 3).to_string(), "#010203");
    for bad in ["000000", "#00000", "#0000000", "#gggggg", "#12 456", ""] {
        assert!(Color::parse(bad).is_err(), "{bad:?} must be rejected");
    }
}

#[test]
fn contrast_ratio_is_symmetric_and_bounded() {
    let black = Color::rgb(0, 0, 0);
    let white = Color::rgb(255, 255, 255);
    let ratio = contrast_ratio(black, white);
    assert!((ratio - 21.0).abs() < 1e-9, "{ratio}");
    assert!((contrast_ratio(white, black) - ratio).abs() < 1e-12);
    assert!((contrast_ratio(black, black) - 1.0).abs() < 1e-12);
    assert!(ratio >= TEXT_CONTRAST_MIN);
    assert_eq!(TEXT_CONTRAST_MIN, 4.5);
    assert_eq!(UI_CONTRAST_MIN, 3.0);
    assert_eq!(black.relative_luminance(), 0.0);
    assert!((white.relative_luminance() - 1.0).abs() < 1e-9);
}

#[test]
fn asset_paths_reject_traversal_and_unsafe_forms() {
    assert!(validate_asset_path("assets/logo.png").is_ok());
    assert!(validate_asset_path("logo.webp").is_ok());
    for bad in [
        "../logo.png",
        "/logo.png",
        "a//b.png",
        "a/./b.png",
        "a\\b.png",
        "a:b.png",
        "",
        "a b.png",
    ] {
        assert!(
            validate_asset_path(bad).is_err(),
            "{bad:?} must be rejected"
        );
    }
}

#[test]
fn parse_theme_rejects_oversize_and_malformed_json() {
    assert!(matches!(
        atto_studio_themes::parse_theme(&" ".repeat(256 * 1024 + 1)),
        Err(ThemeError::LimitExceeded { .. })
    ));
    assert!(atto_studio_themes::parse_theme("not json").is_err());
    assert!(atto_studio_themes::parse_theme("{}").is_err());
}

#[test]
fn load_theme_rejects_missing_file() {
    assert!(
        atto_studio_themes::load_theme(std::path::Path::new("/definitely/missing/theme.json"))
            .is_err()
    );
}
