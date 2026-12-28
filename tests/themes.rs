//! Integration tests for theme schema validation, WCAG contrast, asset safety
//! and the CLI.

use std::path::{Path, PathBuf};

use atto_studio_themes::{
    contrast_ratio, load_theme, parse_theme, Color, Mode, Theme, ThemeError, Typography,
    MAX_ASSET_BYTES, MAX_THEME_BYTES, TEXT_CONTRAST_MIN,
};

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures/themes")
}

fn light_theme() -> Theme {
    let text = std::fs::read_to_string(fixtures().join("atto-light.json")).expect("read light");
    serde_json::from_str(&text).expect("parse light")
}

fn temp_theme(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "atto-themes-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(dir.join("assets")).expect("create dir");
    let theme = light_theme();
    std::fs::write(
        dir.join("theme.json"),
        serde_json::to_string_pretty(&theme).expect("serialize"),
    )
    .expect("write theme");
    std::fs::copy(
        fixtures().join("assets/pixel.png"),
        dir.join("assets/pixel.png"),
    )
    .expect("copy asset");
    dir
}

#[test]
fn color_parsing_and_contrast_match_wcag() {
    let black = Color::parse("#000000").expect("black");
    let white = Color::parse("#ffffff").expect("white");
    assert!((contrast_ratio(black, white) - 21.0).abs() < 1e-9);
    assert!((contrast_ratio(white, black) - 21.0).abs() < 1e-9);
    assert!((contrast_ratio(white, white) - 1.0).abs() < 1e-9);
    // #777777 on white is a classic near-4.5 boundary.
    let grey = Color::parse("#777777").expect("grey");
    let ratio = contrast_ratio(grey, white);
    assert!(ratio > 4.4 && ratio < 4.6, "{ratio}");
    // Channel accessors and normalization.
    let mixed = Color::parse("#Aa10Ff").expect("mixed case");
    assert_eq!(mixed, Color::rgb(0xaa, 0x10, 0xff));
    assert_eq!(mixed.to_string(), "#aa10ff");
    assert_eq!(
        serde_json::to_string(&mixed).expect("serialize"),
        "\"#aa10ff\""
    );
    let decoded: Color = serde_json::from_str("\"#aa10ff\"").expect("deserialize");
    assert_eq!(decoded, mixed);

    for bad in [
        "",
        "#",
        "#fff",
        "#ffff",
        "#fffff",
        "#fffffff",
        "ffffff",
        "#gggggg",
        " #ffffff",
        "#fffffz",
        "#ffffffff",
    ] {
        assert_eq!(
            Color::parse(bad).expect_err("bad color"),
            ThemeError::InvalidColor,
            "{bad}"
        );
    }
}

#[test]
fn valid_light_and_dark_themes_pass_contrast_requirements() {
    let light = load_theme(&fixtures().join("atto-light.json")).expect("light");
    assert_eq!(light.theme.id, "atto-light");
    assert_eq!(light.theme.mode, Mode::Light);
    assert_eq!(light.assets.len(), 1);
    assert_eq!(light.assets[0].path, "assets/pixel.png");
    assert!(light.assets[0].size > 0);
    assert_eq!(light.assets[0].sha256.len(), 64);
    assert_eq!(light.contrasts.len(), 17);
    for check in &light.contrasts {
        assert!(check.passed, "{}", check.role);
        assert!(check.ratio >= check.required, "{}", check.role);
        assert!(check.required == TEXT_CONTRAST_MIN || check.required == 3.0);
    }

    let dark = load_theme(&fixtures().join("atto-dark.json")).expect("dark");
    assert_eq!(dark.theme.mode, Mode::Dark);
    assert!(dark.assets.is_empty());
    assert_eq!(dark.theme.typography.font_size, 14.0);
    assert!(dark.contrasts.iter().all(|check| check.passed));
    assert!(dark.theme.ui.background.relative_luminance() < 0.2);
    assert!(light.theme.ui.background.relative_luminance() > 0.5);

    // Serialization round-trips and revalidates.
    let json = light.theme.to_json().expect("json");
    let (parsed, checks) = parse_theme(&json).expect("parse");
    assert_eq!(parsed, light.theme);
    assert_eq!(checks.len(), light.contrasts.len());
}

#[test]
fn contrast_and_schema_failures_are_structured() {
    assert_eq!(
        load_theme(&fixtures().join("invalid-low-contrast.json"))
            .expect_err("contrast")
            .code(),
        "THEME_CONTRAST"
    );
    assert_eq!(
        load_theme(&fixtures().join("invalid-schema.json"))
            .expect_err("schema")
            .code(),
        "THEME_SCHEMA"
    );
    assert_eq!(
        load_theme(&fixtures().join("invalid-mode.json"))
            .expect_err("mode")
            .code(),
        "THEME_MODE_MISMATCH"
    );

    let base = light_theme();
    let cases: Vec<(Theme, &str)> = {
        let mut cases = Vec::new();
        let mut bad = base.clone();
        bad.schema_version = 2;
        cases.push((bad, "THEME_SCHEMA"));
        let mut bad = base.clone();
        bad.id = "Bad Id".to_owned();
        cases.push((bad, "THEME_INVALID_IDENTITY"));
        let mut bad = base.clone();
        bad.name = String::new();
        cases.push((bad, "THEME_INVALID_IDENTITY"));
        let mut bad = base.clone();
        bad.typography = Typography {
            ui_font: "Inter".to_owned(),
            mono_font: "Mono".to_owned(),
            font_size: 7.9,
            line_height: 1.5,
            weight: 400,
        };
        cases.push((bad, "THEME_INVALID_TYPOGRAPHY"));
        let mut bad = base.clone();
        bad.typography.font_size = 32.1;
        cases.push((bad, "THEME_INVALID_TYPOGRAPHY"));
        let mut bad = base.clone();
        bad.typography.line_height = 0.9;
        cases.push((bad, "THEME_INVALID_TYPOGRAPHY"));
        let mut bad = base.clone();
        bad.typography.weight = 450;
        cases.push((bad, "THEME_INVALID_TYPOGRAPHY"));
        let mut bad = base.clone();
        bad.typography.ui_font = "Inter; url(evil)".to_owned();
        cases.push((bad, "THEME_INVALID_TYPOGRAPHY"));
        let mut bad = base.clone();
        bad.assets = vec!["../escape.png".to_owned()];
        cases.push((bad, "THEME_UNSAFE_PATH"));
        let mut bad = base.clone();
        bad.assets = vec!["/abs.png".to_owned()];
        cases.push((bad, "THEME_UNSAFE_PATH"));
        let mut bad = base.clone();
        bad.assets = vec!["assets/evil.sh".to_owned()];
        cases.push((bad, "THEME_UNSUPPORTED_ASSET"));
        let mut bad = base.clone();
        bad.assets = vec!["assets/pixel.png".to_owned(), "assets/pixel.png".to_owned()];
        cases.push((bad, "THEME_SCHEMA"));
        let mut bad = base.clone();
        bad.assets = (0..17)
            .map(|index| format!("assets/pixel-{index}.png"))
            .collect();
        cases.push((bad, "THEME_LIMIT_EXCEEDED"));
        cases
    };
    for (theme, code) in cases {
        assert_eq!(theme.validate().expect_err("invalid theme").code(), code);
    }

    // Malformed and unknown-field JSON fail closed.
    assert_eq!(
        parse_theme("{not json").expect_err("json").code(),
        "THEME_SCHEMA"
    );
    let light = std::fs::read_to_string(fixtures().join("atto-light.json")).expect("read");
    let unknown = light.replacen("{", "{\"unknown\":true,", 1);
    assert_eq!(
        parse_theme(&unknown).expect_err("unknown").code(),
        "THEME_SCHEMA"
    );
    // Oversized JSON is rejected before parsing.
    let oversized = format!("{}{}", " ".repeat(MAX_THEME_BYTES), light);
    assert_eq!(
        parse_theme(&oversized).expect_err("large").code(),
        "THEME_LIMIT_EXCEEDED"
    );
}

#[test]
fn asset_loading_rejects_missing_escaping_and_oversized_files() {
    // Missing asset.
    let dir = temp_theme("missing");
    std::fs::remove_file(dir.join("assets/pixel.png")).expect("remove");
    assert_eq!(
        load_theme(&dir.join("theme.json"))
            .expect_err("missing")
            .code(),
        "THEME_ASSET_MISSING"
    );
    let _ = std::fs::remove_dir_all(&dir);

    // Asset is a directory.
    let dir = temp_theme("dir");
    std::fs::remove_file(dir.join("assets/pixel.png")).expect("remove");
    std::fs::create_dir(dir.join("assets/pixel.png")).expect("mkdir");
    assert_eq!(
        load_theme(&dir.join("theme.json")).expect_err("dir").code(),
        "THEME_ASSET_MISSING"
    );
    let _ = std::fs::remove_dir_all(&dir);

    // Oversized asset is rejected before reading.
    let dir = temp_theme("large");
    let file = std::fs::File::create(dir.join("assets/pixel.png")).expect("create");
    file.set_len(MAX_ASSET_BYTES + 1).expect("set len");
    assert_eq!(
        load_theme(&dir.join("theme.json"))
            .expect_err("large")
            .code(),
        "THEME_ASSET_TOO_LARGE"
    );
    let _ = std::fs::remove_dir_all(&dir);

    // Symlinked asset escaping the theme directory is rejected.
    #[cfg(unix)]
    {
        let dir = temp_theme("symlink");
        let outside =
            std::env::temp_dir().join(format!("atto-theme-outside-{}", std::process::id()));
        std::fs::write(&outside, b"outside").expect("outside");
        std::fs::remove_file(dir.join("assets/pixel.png")).expect("remove");
        std::os::unix::fs::symlink(&outside, dir.join("assets/pixel.png")).expect("symlink");
        assert_eq!(
            load_theme(&dir.join("theme.json"))
                .expect_err("symlink")
                .code(),
            "THEME_UNSAFE_PATH"
        );
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_file(&outside);
    }

    // A theme file that is itself a symlink is rejected.
    #[cfg(unix)]
    {
        let dir = temp_theme("theme-symlink");
        let link = dir.join("link.json");
        std::os::unix::fs::symlink(dir.join("theme.json"), &link).expect("symlink");
        assert_eq!(
            load_theme(&link).expect_err("theme symlink").code(),
            "THEME_SCHEMA"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    // Asset digest matches a known SHA-256 test vector.
    let dir = temp_theme("digest");
    std::fs::write(dir.join("assets/pixel.png"), b"abc").expect("write abc");
    let validation = load_theme(&dir.join("theme.json")).expect("load");
    assert_eq!(
        validation.assets[0].sha256,
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    let _ = std::fs::remove_dir_all(&dir);

    // A missing theme file is a structured I/O error.
    assert_eq!(
        load_theme(Path::new("/nonexistent/atto-theme.json"))
            .expect_err("missing theme")
            .code(),
        "THEME_IO"
    );
}

#[test]
fn cli_validates_previews_and_computes_contrast() {
    let bin = env!("CARGO_BIN_EXE_atto-theme");
    let light = fixtures().join("atto-light.json");
    let ok = std::process::Command::new(bin)
        .args(["validate", light.to_str().expect("path")])
        .output()
        .expect("validate");
    assert!(ok.status.success(), "{ok:?}");
    assert!(String::from_utf8_lossy(&ok.stdout).contains("OK id=atto-light"));

    let json = std::process::Command::new(bin)
        .args(["validate", light.to_str().expect("path"), "--json"])
        .output()
        .expect("json");
    assert!(json.status.success());
    let value: serde_json::Value = serde_json::from_slice(&json.stdout).expect("json");
    assert_eq!(value["theme"]["id"], "atto-light");
    assert_eq!(value["assets"][0]["path"], "assets/pixel.png");
    assert_eq!(value["contrasts"].as_array().expect("contrasts").len(), 17);

    let preview = std::process::Command::new(bin)
        .args(["preview", light.to_str().expect("path")])
        .output()
        .expect("preview");
    assert!(preview.status.success());
    let preview_text = String::from_utf8_lossy(&preview.stdout);
    assert!(preview_text.contains("theme Atto Light (Light)"));
    assert!(preview_text.contains("syntax.keyword"));
    assert!(preview_text.contains("ratio"));

    let contrast = std::process::Command::new(bin)
        .args(["contrast", "#000000", "#ffffff"])
        .output()
        .expect("contrast");
    assert!(contrast.status.success());
    assert_eq!(String::from_utf8_lossy(&contrast.stdout).trim(), "21.000");

    let invalid = std::process::Command::new(bin)
        .args([
            "validate",
            fixtures()
                .join("invalid-low-contrast.json")
                .to_str()
                .expect("path"),
        ])
        .output()
        .expect("invalid");
    assert_eq!(invalid.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("THEME_CONTRAST"));

    for args in [
        vec![],
        vec!["nonsense"],
        vec!["validate"],
        vec!["validate", "a", "b"],
        vec!["contrast", "#fff"],
        vec!["preview"],
    ] {
        let output = std::process::Command::new(bin)
            .args(&args)
            .output()
            .expect("usage");
        assert_eq!(output.status.code(), Some(2), "{args:?}");
    }
}
