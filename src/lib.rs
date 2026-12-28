//! Declarative, validated themes for [Atto Studio](https://github.com/atto-studio).
//!
//! Themes are data, never executable code. This crate owns:
//!
//! * a versioned JSON schema for colors, typography and optional preview
//!   assets;
//! * strict `#RRGGBB` color parsing and WCAG 2.x relative-luminance contrast
//!   checks for text, syntax and UI roles;
//! * light/dark background sanity checks;
//! * bounded asset loading that rejects traversal, symlink escapes, unsupported
//!   extensions and oversized files.
//!
//! Rendering is deliberately out of scope. Validation returns the parsed theme
//! plus explicit per-role contrast measurements so evidence can be recorded.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

use std::collections::BTreeSet;
use std::fmt;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Theme schema version understood by this build.
pub const SCHEMA_VERSION: u32 = 1;
/// Maximum theme JSON size (256 KiB).
pub const MAX_THEME_BYTES: usize = 256 * 1024;
/// Maximum preview assets per theme.
pub const MAX_ASSETS: usize = 16;
/// Maximum size of one asset (1 MiB).
pub const MAX_ASSET_BYTES: u64 = 1024 * 1024;
/// Maximum total asset size (4 MiB).
pub const MAX_TOTAL_ASSET_BYTES: u64 = 4 * 1024 * 1024;
/// Minimum contrast for normal text roles (WCAG AA).
pub const TEXT_CONTRAST_MIN: f64 = 4.5;
/// Minimum contrast for large text / UI components (WCAG AA).
pub const UI_CONTRAST_MIN: f64 = 3.0;

/// Structured theme errors.
#[derive(Debug, Clone, PartialEq)]
pub enum ThemeError {
    /// Invalid caller field.
    InvalidInput {
        /// Field name.
        field: &'static str,
    },
    /// Malformed JSON or schema mismatch.
    Schema {
        /// Stable reason label.
        reason: &'static str,
    },
    /// A color was not strict `#RRGGBB`.
    InvalidColor,
    /// Typography values were out of range.
    InvalidTypography,
    /// A theme id or name was malformed.
    InvalidIdentity,
    /// The mode does not match the background luminance.
    ModeMismatch,
    /// A contrast requirement failed.
    Contrast {
        /// Role label.
        role: &'static str,
        /// Measured ratio scaled by 1000 for deterministic comparison.
        ratio_milli: u64,
        /// Required ratio scaled by 1000.
        required_milli: u64,
    },
    /// A relative asset path was unsafe.
    UnsafePath,
    /// An asset extension is not an allowed image type.
    UnsupportedAsset,
    /// An asset is missing, unreadable or not a regular file.
    AssetMissing,
    /// An asset size bound was exceeded.
    AssetTooLarge,
    /// A bounded resource limit was exceeded.
    LimitExceeded {
        /// Limit value.
        limit: usize,
    },
    /// Filesystem failure.
    Io {
        /// Stable operation label.
        operation: &'static str,
    },
}

impl ThemeError {
    /// Stable machine-readable code.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::InvalidInput { .. } => "THEME_INVALID_INPUT",
            Self::Schema { .. } => "THEME_SCHEMA",
            Self::InvalidColor => "THEME_INVALID_COLOR",
            Self::InvalidTypography => "THEME_INVALID_TYPOGRAPHY",
            Self::InvalidIdentity => "THEME_INVALID_IDENTITY",
            Self::ModeMismatch => "THEME_MODE_MISMATCH",
            Self::Contrast { .. } => "THEME_CONTRAST",
            Self::UnsafePath => "THEME_UNSAFE_PATH",
            Self::UnsupportedAsset => "THEME_UNSUPPORTED_ASSET",
            Self::AssetMissing => "THEME_ASSET_MISSING",
            Self::AssetTooLarge => "THEME_ASSET_TOO_LARGE",
            Self::LimitExceeded { .. } => "THEME_LIMIT_EXCEEDED",
            Self::Io { .. } => "THEME_IO",
        }
    }
}

impl fmt::Display for ThemeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidInput { field } => write!(f, "{}: invalid field {field}", self.code()),
            Self::Schema { reason } => write!(f, "{}: {reason}", self.code()),
            Self::Contrast {
                role,
                ratio_milli,
                required_milli,
            } => write!(
                f,
                "{}: role {role} has contrast {}.{:03} below {}.{:03}",
                self.code(),
                ratio_milli / 1000,
                ratio_milli % 1000,
                required_milli / 1000,
                required_milli % 1000
            ),
            Self::LimitExceeded { limit } => write!(f, "{}: limit {limit}", self.code()),
            Self::Io { operation } => write!(f, "{}: I/O during {operation}", self.code()),
            other => f.write_str(match other {
                Self::InvalidColor => "THEME_INVALID_COLOR: colors must be #RRGGBB",
                Self::InvalidTypography => "THEME_INVALID_TYPOGRAPHY: typography out of range",
                Self::InvalidIdentity => "THEME_INVALID_IDENTITY: invalid id or name",
                Self::ModeMismatch => {
                    "THEME_MODE_MISMATCH: mode does not match background luminance"
                }
                Self::UnsafePath => "THEME_UNSAFE_PATH: asset path escapes theme directory",
                Self::UnsupportedAsset => "THEME_UNSUPPORTED_ASSET: unsupported asset type",
                Self::AssetMissing => "THEME_ASSET_MISSING: asset missing or not a regular file",
                Self::AssetTooLarge => "THEME_ASSET_TOO_LARGE: asset size bound exceeded",
                Self::InvalidInput { .. }
                | Self::Schema { .. }
                | Self::Contrast { .. }
                | Self::LimitExceeded { .. }
                | Self::Io { .. } => "THEME error",
            }),
        }
    }
}

impl std::error::Error for ThemeError {}

/// A strict opaque `#RRGGBB` color.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Color {
    /// Red channel.
    pub r: u8,
    /// Green channel.
    pub g: u8,
    /// Blue channel.
    pub b: u8,
}

impl Color {
    /// Construct a color from channels.
    #[must_use]
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    /// Parse strict uppercase-or-lowercase `#RRGGBB`.
    ///
    /// # Errors
    ///
    /// Returns [`ThemeError::InvalidColor`] for malformed values.
    pub fn parse(input: &str) -> Result<Self, ThemeError> {
        let bytes = input.as_bytes();
        if bytes.len() != 7 || bytes[0] != b'#' {
            return Err(ThemeError::InvalidColor);
        }
        let r = hex_pair(bytes[1], bytes[2])?;
        let g = hex_pair(bytes[3], bytes[4])?;
        let b = hex_pair(bytes[5], bytes[6])?;
        Ok(Self { r, g, b })
    }

    /// WCAG 2.x relative luminance in `[0, 1]`.
    #[must_use]
    pub fn relative_luminance(self) -> f64 {
        fn channel(value: u8) -> f64 {
            let value = f64::from(value) / 255.0;
            if value <= 0.039_28 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        }
        0.2126 * channel(self.r) + 0.7152 * channel(self.g) + 0.0722 * channel(self.b)
    }
}

fn hex_pair(high: u8, low: u8) -> Result<u8, ThemeError> {
    let high = nibble(high).ok_or(ThemeError::InvalidColor)?;
    let low = nibble(low).ok_or(ThemeError::InvalidColor)?;
    Ok((high << 4) | low)
}

fn nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

impl fmt::Display for Color {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }
}

impl FromStr for Color {
    type Err = ThemeError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl Serialize for Color {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Color {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Self::parse(&raw).map_err(D::Error::custom)
    }
}

/// WCAG contrast ratio between two colors (1.0 ..= 21.0).
#[must_use]
pub fn contrast_ratio(foreground: Color, background: Color) -> f64 {
    let first = foreground.relative_luminance();
    let second = background.relative_luminance();
    let (lighter, darker) = if first >= second {
        (first, second)
    } else {
        (second, first)
    };
    (lighter + 0.05) / (darker + 0.05)
}

/// Light or dark theme mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// Light background.
    Light,
    /// Dark background.
    Dark,
}

/// Typography settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Typography {
    /// UI font family list.
    pub ui_font: String,
    /// Monospace font family list.
    pub mono_font: String,
    /// Base font size in points (8.0 ..= 32.0).
    pub font_size: f64,
    /// Line height multiplier (1.0 ..= 3.0).
    pub line_height: f64,
    /// Font weight (100 ..= 900, multiple of 100).
    pub weight: u16,
}

impl Typography {
    /// Validate typography bounds and font labels.
    ///
    /// # Errors
    ///
    /// Returns [`ThemeError::InvalidTypography`] for out-of-range values.
    pub fn validate(&self) -> Result<(), ThemeError> {
        let valid_font = |font: &str| {
            !font.trim().is_empty()
                && font.len() <= 128
                && !font
                    .chars()
                    .any(|ch| ch.is_control() || ch == ';' || ch == '{' || ch == '}')
        };
        if !valid_font(&self.ui_font) || !valid_font(&self.mono_font) {
            return Err(ThemeError::InvalidTypography);
        }
        if !(8.0..=32.0).contains(&self.font_size) || !self.font_size.is_finite() {
            return Err(ThemeError::InvalidTypography);
        }
        if !(1.0..=3.0).contains(&self.line_height) || !self.line_height.is_finite() {
            return Err(ThemeError::InvalidTypography);
        }
        if !(100..=900).contains(&self.weight) || self.weight % 100 != 0 {
            return Err(ThemeError::InvalidTypography);
        }
        Ok(())
    }
}

/// Syntax highlighting palette.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SyntaxPalette {
    /// Keywords and control flow.
    pub keyword: Color,
    /// String literals.
    pub string: Color,
    /// Comments.
    pub comment: Color,
    /// Function and method names.
    pub function: Color,
    /// Type names.
    pub type_name: Color,
    /// Numeric literals.
    pub number: Color,
    /// Operators and punctuation.
    pub operator: Color,
    /// Constants and enum variants.
    pub constant: Color,
    /// Variables and parameters.
    pub variable: Color,
}

/// UI color palette.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UiPalette {
    /// Editor background.
    pub background: Color,
    /// Primary text.
    pub foreground: Color,
    /// Secondary/muted text.
    pub muted: Color,
    /// Accent color.
    pub accent: Color,
    /// Selection background.
    pub selection: Color,
    /// Cursor color.
    pub cursor: Color,
    /// Current-line highlight background.
    pub line_highlight: Color,
    /// Error text.
    pub error: Color,
    /// Warning text.
    pub warning: Color,
    /// Success text.
    pub success: Color,
    /// Informational text.
    pub info: Color,
}

/// A validated theme document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Theme {
    /// Schema version (must be 1).
    pub schema_version: u32,
    /// Lowercase kebab-case theme id.
    pub id: String,
    /// Human-readable name.
    pub name: String,
    /// Light or dark.
    pub mode: Mode,
    /// Typography settings.
    pub typography: Typography,
    /// UI colors.
    pub ui: UiPalette,
    /// Syntax colors.
    pub syntax: SyntaxPalette,
    /// Optional preview asset paths relative to the theme file.
    #[serde(default)]
    pub assets: Vec<String>,
}

fn validate_id(id: &str) -> Result<(), ThemeError> {
    if id.is_empty()
        || id.len() > 48
        || id.starts_with('-')
        || id.ends_with('-')
        || id.contains("--")
        || !id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return Err(ThemeError::InvalidIdentity);
    }
    Ok(())
}

fn validate_name(name: &str) -> Result<(), ThemeError> {
    if name.trim().is_empty() || name.len() > 128 || name.chars().any(char::is_control) {
        return Err(ThemeError::InvalidIdentity);
    }
    Ok(())
}

/// Validate a relative asset path without traversal.
///
/// # Errors
///
/// Returns [`ThemeError::UnsafePath`] for absolute, traversing or non-portable
/// paths.
pub fn validate_asset_path(path: &str) -> Result<(), ThemeError> {
    if path.is_empty() || path.len() > 128 || !path.is_ascii() {
        return Err(ThemeError::UnsafePath);
    }
    if path.starts_with('/') || path.contains('\\') || path.contains(':') || path.contains('\0') {
        return Err(ThemeError::UnsafePath);
    }
    for part in path.split('/') {
        if part.is_empty()
            || part == "."
            || part == ".."
            || !part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        {
            return Err(ThemeError::UnsafePath);
        }
    }
    Ok(())
}

fn is_allowed_asset(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    [".png", ".jpg", ".jpeg", ".webp"]
        .iter()
        .any(|extension| lower.ends_with(extension))
}

/// One measured contrast check.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContrastCheck {
    /// Role label such as `foreground` or `syntax.keyword`.
    pub role: String,
    /// Foreground color.
    pub foreground: Color,
    /// Background color used for the check.
    pub background: Color,
    /// Measured WCAG ratio.
    pub ratio: f64,
    /// Required minimum ratio.
    pub required: f64,
    /// Whether the requirement passed.
    pub passed: bool,
}

/// Result of validating a theme.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThemeValidation {
    /// Validated theme.
    pub theme: Theme,
    /// Per-role contrast measurements.
    pub contrasts: Vec<ContrastCheck>,
    /// Loaded preview assets with sizes and SHA-256 digests.
    pub assets: Vec<AssetInfo>,
}

/// Loaded preview asset metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssetInfo {
    /// Relative path.
    pub path: String,
    /// Byte size.
    pub size: u64,
    /// Lowercase hex SHA-256.
    pub sha256: String,
}

impl Theme {
    /// Validate schema, identity, typography, mode luminance and WCAG
    /// contrast.
    ///
    /// # Errors
    ///
    /// Returns the first validation failure. All contrast roles are checked.
    pub fn validate(&self) -> Result<Vec<ContrastCheck>, ThemeError> {
        if self.schema_version != SCHEMA_VERSION {
            return Err(ThemeError::Schema {
                reason: "unsupported schema version",
            });
        }
        validate_id(&self.id)?;
        validate_name(&self.name)?;
        self.typography.validate()?;
        if self.assets.len() > MAX_ASSETS {
            return Err(ThemeError::LimitExceeded { limit: MAX_ASSETS });
        }
        let mut seen = BTreeSet::new();
        for asset in &self.assets {
            validate_asset_path(asset)?;
            if !is_allowed_asset(asset) {
                return Err(ThemeError::UnsupportedAsset);
            }
            if !seen.insert(asset.as_str()) {
                return Err(ThemeError::Schema {
                    reason: "duplicate asset path",
                });
            }
        }

        let background = self.ui.background;
        let luminance = background.relative_luminance();
        match self.mode {
            Mode::Light if luminance < 0.5 => return Err(ThemeError::ModeMismatch),
            Mode::Dark if luminance > 0.2 => return Err(ThemeError::ModeMismatch),
            _ => {}
        }

        let mut checks = Vec::new();
        let text_roles: Vec<(&str, Color)> = vec![
            ("foreground", self.ui.foreground),
            ("muted", self.ui.muted),
            ("error", self.ui.error),
            ("warning", self.ui.warning),
            ("success", self.ui.success),
            ("info", self.ui.info),
            ("syntax.keyword", self.syntax.keyword),
            ("syntax.string", self.syntax.string),
            ("syntax.comment", self.syntax.comment),
            ("syntax.function", self.syntax.function),
            ("syntax.type_name", self.syntax.type_name),
            ("syntax.number", self.syntax.number),
            ("syntax.operator", self.syntax.operator),
            ("syntax.constant", self.syntax.constant),
            ("syntax.variable", self.syntax.variable),
        ];
        for (role, color) in text_roles {
            checks.push(contrast_check(role, color, background, TEXT_CONTRAST_MIN)?);
        }
        for (role, color) in [("accent", self.ui.accent), ("cursor", self.ui.cursor)] {
            checks.push(contrast_check(role, color, background, UI_CONTRAST_MIN)?);
        }
        Ok(checks)
    }

    /// Serialize to pretty JSON.
    ///
    /// # Errors
    ///
    /// Returns validation or serialization errors.
    pub fn to_json(&self) -> Result<String, ThemeError> {
        self.validate()?;
        serde_json::to_string_pretty(self).map_err(|_| ThemeError::Schema {
            reason: "serialization failed",
        })
    }
}

fn contrast_check(
    role: &'static str,
    foreground: Color,
    background: Color,
    required: f64,
) -> Result<ContrastCheck, ThemeError> {
    let ratio = contrast_ratio(foreground, background);
    let passed = ratio + 1e-9 >= required;
    if !passed {
        return Err(ThemeError::Contrast {
            role,
            ratio_milli: (ratio * 1000.0).floor() as u64,
            required_milli: (required * 1000.0).round() as u64,
        });
    }
    Ok(ContrastCheck {
        role: role.to_owned(),
        foreground,
        background,
        ratio,
        required,
        passed,
    })
}

/// Parse and validate a theme JSON document without touching assets.
///
/// # Errors
///
/// Returns schema or validation errors.
pub fn parse_theme(text: &str) -> Result<(Theme, Vec<ContrastCheck>), ThemeError> {
    if text.len() > MAX_THEME_BYTES {
        return Err(ThemeError::LimitExceeded {
            limit: MAX_THEME_BYTES,
        });
    }
    let theme: Theme = serde_json::from_str(text).map_err(|_| ThemeError::Schema {
        reason: "theme is not valid JSON or does not match the schema",
    })?;
    let checks = theme.validate()?;
    Ok((theme, checks))
}

/// Load and validate a theme file and all declared preview assets.
///
/// Assets must be regular files inside the theme file's directory; symlink
/// escapes, traversal, unsupported extensions and oversized files are
/// rejected.
///
/// # Errors
///
/// Returns schema, validation, path or I/O errors.
pub fn load_theme(path: &Path) -> Result<ThemeValidation, ThemeError> {
    let metadata = fs::symlink_metadata(path).map_err(|_| ThemeError::Io {
        operation: "inspect theme file",
    })?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(ThemeError::Schema {
            reason: "theme path must be a regular file",
        });
    }
    if metadata.len() > MAX_THEME_BYTES as u64 {
        return Err(ThemeError::LimitExceeded {
            limit: MAX_THEME_BYTES,
        });
    }
    let bytes = read_bounded(path, MAX_THEME_BYTES as u64, "theme file")?;
    let text = std::str::from_utf8(&bytes).map_err(|_| ThemeError::Schema {
        reason: "theme must be UTF-8",
    })?;
    let (theme, contrasts) = parse_theme(text)?;
    let root = path.parent().ok_or(ThemeError::Io {
        operation: "resolve theme directory",
    })?;
    let canonical_root = fs::canonicalize(root).map_err(|_| ThemeError::Io {
        operation: "resolve theme directory",
    })?;
    let mut assets = Vec::with_capacity(theme.assets.len());
    let mut total = 0u64;
    for relative in &theme.assets {
        validate_asset_path(relative)?;
        if !is_allowed_asset(relative) {
            return Err(ThemeError::UnsupportedAsset);
        }
        let mut current = root.to_path_buf();
        for component in relative.split('/') {
            current.push(component);
            let entry = fs::symlink_metadata(&current).map_err(|_| ThemeError::AssetMissing)?;
            if entry.file_type().is_symlink() {
                return Err(ThemeError::UnsafePath);
            }
        }
        let canonical = fs::canonicalize(&current).map_err(|_| ThemeError::AssetMissing)?;
        if !canonical.starts_with(&canonical_root) {
            return Err(ThemeError::UnsafePath);
        }
        let info = fs::metadata(&canonical).map_err(|_| ThemeError::AssetMissing)?;
        if !info.is_file() {
            return Err(ThemeError::AssetMissing);
        }
        if info.len() > MAX_ASSET_BYTES {
            return Err(ThemeError::AssetTooLarge);
        }
        let bytes = read_bounded(&canonical, MAX_ASSET_BYTES, "asset")?;
        total = total
            .checked_add(u64::try_from(bytes.len()).unwrap_or(u64::MAX))
            .ok_or(ThemeError::AssetTooLarge)?;
        if total > MAX_TOTAL_ASSET_BYTES {
            return Err(ThemeError::AssetTooLarge);
        }
        assets.push(AssetInfo {
            path: relative.clone(),
            size: u64::try_from(bytes.len()).unwrap_or(u64::MAX),
            sha256: sha256_hex(&bytes),
        });
    }
    Ok(ThemeValidation {
        theme,
        contrasts,
        assets,
    })
}

fn read_bounded(path: &Path, limit: u64, label: &'static str) -> Result<Vec<u8>, ThemeError> {
    let file = File::open(path).map_err(|_| ThemeError::Io { operation: label })?;
    let mut buffer = Vec::new();
    file.take(limit.saturating_add(1))
        .read_to_end(&mut buffer)
        .map_err(|_| ThemeError::Io { operation: label })?;
    if u64::try_from(buffer.len()).unwrap_or(u64::MAX) > limit {
        return Err(ThemeError::LimitExceeded {
            limit: usize::try_from(limit).unwrap_or(usize::MAX),
        });
    }
    Ok(buffer)
}

fn sha256_hex(bytes: &[u8]) -> String {
    // Minimal SHA-256 implementation to keep the theme crate dependency-light.
    // (Validated against the standard test vectors in tests.)
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut state: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut data = bytes.to_vec();
    let bit_len = u64::try_from(bytes.len())
        .unwrap_or(u64::MAX)
        .saturating_mul(8);
    data.push(0x80);
    while data.len() % 64 != 56 {
        data.push(0);
    }
    data.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in data.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (index, word) in chunk.chunks_exact(4).enumerate() {
            w[index] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for index in 16..64 {
            let s0 = w[index - 15].rotate_right(7)
                ^ w[index - 15].rotate_right(18)
                ^ (w[index - 15] >> 3);
            let s1 = w[index - 2].rotate_right(17)
                ^ w[index - 2].rotate_right(19)
                ^ (w[index - 2] >> 10);
            w[index] = w[index - 16]
                .wrapping_add(s0)
                .wrapping_add(w[index - 7])
                .wrapping_add(s1);
        }
        let mut a = state[0];
        let mut b = state[1];
        let mut c = state[2];
        let mut d = state[3];
        let mut e = state[4];
        let mut f = state[5];
        let mut g = state[6];
        let mut h = state[7];
        for index in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[index])
                .wrapping_add(w[index]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        state[4] = state[4].wrapping_add(e);
        state[5] = state[5].wrapping_add(f);
        state[6] = state[6].wrapping_add(g);
        state[7] = state[7].wrapping_add(h);
    }
    let mut out = String::with_capacity(64);
    for word in state {
        use fmt::Write as _;
        let _ = write!(out, "{word:08x}");
    }
    out
}

/// Canonical absolute path for a validated theme file (helper for tooling).
///
/// # Errors
///
/// Returns I/O errors when the path cannot be resolved.
pub fn canonical_theme_path(path: &Path) -> Result<PathBuf, ThemeError> {
    fs::canonicalize(path).map_err(|_| ThemeError::Io {
        operation: "canonicalize theme path",
    })
}
