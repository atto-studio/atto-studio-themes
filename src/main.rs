//! `atto-theme` command line validation and preview tool.

use std::path::Path;
use std::process::ExitCode;

use atto_studio_themes::{contrast_ratio, load_theme, Color, ThemeError};

const USAGE: &str =
    "usage: atto-theme <validate|preview> <theme.json> [--json] | atto-theme contrast <fg> <bg>";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(output) => {
            println!("{output}");
            ExitCode::SUCCESS
        }
        Err(Outcome::Invalid(error)) => {
            eprintln!("INVALID: {error}");
            ExitCode::from(1)
        }
        Err(Outcome::Usage(message)) => {
            eprintln!("error[usage]: {message}");
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    }
}

enum Outcome {
    Invalid(ThemeError),
    Usage(&'static str),
}

fn run(args: &[String]) -> Result<String, Outcome> {
    let command = args
        .first()
        .map(String::as_str)
        .ok_or(Outcome::Usage("missing subcommand"))?;
    match command {
        "validate" => {
            let path = args.get(1).ok_or(Outcome::Usage("missing theme path"))?;
            let json = args.get(2).map(String::as_str) == Some("--json");
            if args.len() > 3 || (args.len() == 3 && !json) {
                return Err(Outcome::Usage("unexpected arguments"));
            }
            let validation = load_theme(Path::new(path)).map_err(Outcome::Invalid)?;
            if json {
                serde_json::to_string_pretty(&validation)
                    .map_err(|_| Outcome::Usage("serialization failed"))
            } else {
                Ok(format!(
                    "OK id={} mode={:?} contrasts={} assets={}",
                    validation.theme.id,
                    validation.theme.mode,
                    validation.contrasts.len(),
                    validation.assets.len()
                ))
            }
        }
        "preview" => {
            let path = args.get(1).ok_or(Outcome::Usage("missing theme path"))?;
            if args.len() > 2 {
                return Err(Outcome::Usage("unexpected arguments"));
            }
            let validation = load_theme(Path::new(path)).map_err(Outcome::Invalid)?;
            let mut out = String::new();
            out.push_str(&format!(
                "theme {} ({:?})\n",
                validation.theme.name, validation.theme.mode
            ));
            for check in &validation.contrasts {
                out.push_str(&format!(
                    "  {:<20} {} on {} ratio {:.2} (required {:.1})\n",
                    check.role, check.foreground, check.background, check.ratio, check.required
                ));
            }
            out.push_str(&format!(
                "  assets: {}\n",
                validation
                    .assets
                    .iter()
                    .map(|asset| format!("{} ({} bytes, {})", asset.path, asset.size, asset.sha256))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
            Ok(out.trim_end().to_owned())
        }
        "contrast" => {
            if args.len() != 3 {
                return Err(Outcome::Usage("contrast requires <fg> <bg>"));
            }
            let fg = Color::parse(&args[1]).map_err(Outcome::Invalid)?;
            let bg = Color::parse(&args[2]).map_err(Outcome::Invalid)?;
            Ok(format!("{:.3}", contrast_ratio(fg, bg)))
        }
        _ => Err(Outcome::Usage("unknown subcommand")),
    }
}
