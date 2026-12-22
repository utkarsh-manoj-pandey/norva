// ============================================================================
// NORVA: Native Open-source Rust-based Virtual Access
// File: src/main.rs
// Description: Application entrypoint.
// ============================================================================

use norva::{NorvaBrowser, NorvaConfig};

const HELP: &str = "NORVA Browser - Native Open-source Rust-based Virtual Access
Usage: norva [OPTIONS] [URL or search]

Options:
  -s, --secure, --incognito   Private-only session, nothing kept on disk
  -h, --help                  Show this help
  -V, --version               Show the version";

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut secure_mode = false;
    let mut initial: Option<String> = None;

    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--secure" | "--incognito" | "-s" => secure_mode = true,
            "--help" | "-h" => {
                println!("{HELP}");
                return Ok(());
            }
            "--version" | "-V" => {
                println!("norva {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            other if !other.starts_with('-') => initial = Some(to_address(other)),
            other => eprintln!("norva: ignoring unknown option {other}"),
        }
    }

    NorvaBrowser::new(NorvaConfig::init(secure_mode), initial).run()
}

/// A path to an existing file, as a file manager passes it, becomes a `file://`
/// address; everything else is left for the address bar rules.
fn to_address(argument: &str) -> String {
    std::fs::canonicalize(argument)
        .ok()
        .filter(|path| path.is_file())
        .and_then(|path| url::Url::from_file_path(path).ok())
        .map_or_else(|| argument.to_string(), Into::into)
}
