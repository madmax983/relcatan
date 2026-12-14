//! `cargo xtask verus`: checks the kernel proofs in `verify/verus/` against
//! one pinned Verus release, downloading it on first use.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use crate::step::{Step, run_all};

/// The pinned Verus release (its GitHub tag). Bump deliberately: vstd's API
/// moves. `VERUS_RELEASE` overrides it.
pub const RELEASE: &str = "release/0.2026.11.02.8bf68ee";

/// The Rust toolchain [`RELEASE`] requires. `VERUS_RUST_TOOLCHAIN`
/// overrides it.
pub const RUST_TOOLCHAIN: &str = "1.99.1";

/// The proof file Verus checks (the crate root of the proofs).
pub const PROOF_ROOT: &str = "verify/verus/kernel.rs";

/// One escape hatch found in a proof file: a construct that makes Verus
/// trust a claim instead of proving it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hatch {
    /// The file it is in.
    pub file: PathBuf,
    /// Its 1-based line number.
    pub line: usize,
    /// The whole line.
    pub text: String,
}

/// Whether `c` can be part of a Rust identifier.
const fn is_ident(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// The byte offsets at which `word` starts in `line` on an identifier
/// boundary (no identifier character just before it).
fn word_starts<'a>(line: &'a str, word: &'a str) -> impl Iterator<Item = usize> + 'a {
    line.match_indices(word)
        .map(|(at, _)| at)
        .filter(move |&at| !line[..at].chars().next_back().is_some_and(is_ident))
}

/// `\bword\s*\(`: a call of `word`.
fn has_call(line: &str, word: &str) -> bool {
    word_starts(line, word).any(|at| line[at + word.len()..].trim_start().starts_with('('))
}

/// `\bword\b`: `word` as a whole identifier.
fn has_word(line: &str, word: &str) -> bool {
    word_starts(line, word).any(|at| !line[at + word.len()..].chars().next().is_some_and(is_ident))
}

/// Whether `line` holds an escape hatch: `assume(`, `admit(`,
/// `external_body`, `verifier::external`, `axiom` or
/// `#[verifier::truncate]` (the same set as relvar's `ESCAPE_HATCH`).
pub fn is_hatch(line: &str) -> bool {
    has_call(line, "assume")
        || has_call(line, "admit")
        || line.contains("external_body")
        || line.contains("verifier::external")
        || has_word(line, "axiom")
        || line.contains("#[verifier::truncate]")
}

/// Finds every escape-hatch line in `source`.
pub fn find_hatches(file: &Path, source: &str) -> Vec<Hatch> {
    source
        .lines()
        .enumerate()
        .filter(|(_, text)| is_hatch(text))
        .map(|(i, text)| Hatch {
            file: file.to_path_buf(),
            line: i + 1,
            text: text.to_owned(),
        })
        .collect()
}

/// Fails if any `.rs` file directly in `dir` has an escape hatch, or if
/// there are no proof files at all.
///
/// # Errors
///
/// Returns an error naming every hatch, or if a file cannot be read.
pub fn scan(dir: &Path) -> Result<()> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .with_context(|| format!("listing {}", dir.display()))?
        .map(|entry| entry.map(|e| e.path()))
        .collect::<std::io::Result<_>>()
        .with_context(|| format!("listing {}", dir.display()))?;
    files.retain(|p| p.extension().is_some_and(|ext| ext == "rs"));
    files.sort();
    if files.is_empty() {
        bail!("no proof files in {}", dir.display());
    }
    let mut hatches = Vec::new();
    for file in &files {
        let source =
            std::fs::read_to_string(file).with_context(|| format!("reading {}", file.display()))?;
        hatches.extend(find_hatches(file, &source));
    }
    if hatches.is_empty() {
        println!("no trusted escape hatches in {} proof file(s)", files.len());
        return Ok(());
    }
    for h in &hatches {
        // GitHub renders this as an annotation; elsewhere it is a plain line.
        println!(
            "::error file={},line={}::trusted escape hatch: {}",
            h.file.display(),
            h.line,
            h.text.trim()
        );
    }
    bail!(
        "{} trusted escape hatch(es) found in {}",
        hatches.len(),
        dir.display()
    )
}

/// The release asset's platform name, e.g. `x86-linux`.
///
/// # Errors
///
/// Returns an error on a platform Verus ships no binary for.
pub fn platform(os: &str, arch: &str) -> Result<&'static str> {
    Ok(match (os, arch) {
        ("linux", "x86_64") => "x86-linux",
        ("windows", "x86_64") => "x86-win",
        ("macos", "x86_64") => "x86-macos",
        ("macos", "aarch64") => "arm64-macos",
        _ => bail!("Verus ships no binary for {arch}-{os}; set VERUS to a local verus binary"),
    })
}

/// The version part of a release tag: `release/0.2026.11.02.8bf68ee` gives
/// `0.2026.11.02.8bf68ee`.
pub fn version(release: &str) -> &str {
    release.rsplit('/').next().unwrap_or(release)
}

/// The download URL of `release`'s zip for `platform`. The `/` in the tag
/// is percent-encoded, as GitHub's release download path needs.
pub fn download_url(release: &str, platform: &str) -> String {
    format!(
        "https://github.com/verus-lang/verus/releases/download/{}/verus-{}-{platform}.zip",
        release.replace('/', "%2F"),
        version(release),
    )
}

/// Where a downloaded release lives: `target/verus/<version>`, so `cargo
/// clean` drops it and each pin gets its own copy.
pub fn cache_dir(target_dir: &Path, release: &str) -> PathBuf {
    target_dir.join("verus").join(version(release))
}

/// The `verus` binary inside an extracted release.
pub fn binary(cache: &Path, platform: &str) -> PathBuf {
    let name = if platform.ends_with("-win") {
        "verus.exe"
    } else {
        "verus"
    };
    cache.join(format!("verus-{platform}")).join(name)
}

/// The settings a run uses: the pins unless overridden from the environment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// The release tag.
    pub release: String,
    /// The Rust toolchain that release needs.
    pub toolchain: String,
    /// A `verus` binary to use instead of downloading one.
    pub local_binary: Option<PathBuf>,
}

impl Config {
    /// Reads `VERUS_RELEASE`, `VERUS_RUST_TOOLCHAIN` and `VERUS` through
    /// `var` (a stand-in for [`std::env::var_os`] in tests). Empty values
    /// count as unset.
    pub fn from_vars(var: impl Fn(&str) -> Option<String>) -> Self {
        let set = |name: &str| var(name).filter(|v| !v.is_empty());
        Self {
            release: set("VERUS_RELEASE").unwrap_or_else(|| RELEASE.to_owned()),
            toolchain: set("VERUS_RUST_TOOLCHAIN").unwrap_or_else(|| RUST_TOOLCHAIN.to_owned()),
            local_binary: set("VERUS").map(PathBuf::from),
        }
    }

    /// Reads the configuration from the process environment.
    pub fn from_env() -> Self {
        Self::from_vars(|name| std::env::var(name).ok())
    }
}

/// The commands that download and extract `release` into `cache`.
pub fn install_steps(release: &str, platform: &str, cache: &Path) -> Vec<Step> {
    let zip = cache.join("verus.zip").to_string_lossy().into_owned();
    let dest = cache.to_string_lossy().into_owned();
    let url = download_url(release, platform);
    // curl ships with Linux, macOS and Windows 10+ runners and honours the
    // proxy settings of locked-down sandboxes.
    let download = Step::new(
        "curl",
        &[
            "--fail",
            "--location",
            "--silent",
            "--show-error",
            "--retry",
            "3",
            "--output",
            &zip,
            &url,
        ],
    );
    // `unzip` keeps the Unix modes that make `verus`, `rust_verify` and
    // `z3` executable; Windows' bundled `tar` (bsdtar) reads zip files.
    let extract = if platform.ends_with("-win") {
        Step::new("tar", &["-xf", &zip, "-C", &dest])
    } else {
        Step::new("unzip", &["-q", "-o", &zip, "-d", &dest])
    };
    vec![download, extract]
}

/// Downloads and extracts the release unless it is already in `cache`.
/// Returns the `verus` binary.
fn install(release: &str, platform: &str, cache: &Path, dry_run: bool) -> Result<PathBuf> {
    let verus = binary(cache, platform);
    if verus.is_file() {
        return Ok(verus);
    }
    if !dry_run {
        std::fs::create_dir_all(cache).with_context(|| format!("creating {}", cache.display()))?;
    }
    run_all(&install_steps(release, platform, cache), cache, dry_run)?;
    if dry_run {
        return Ok(verus);
    }
    // The zip is only a download artefact; the extracted tree is the cache.
    let _ = std::fs::remove_file(cache.join("verus.zip"));
    if !verus.is_file() {
        bail!(
            "{} has no {}",
            download_url(release, platform),
            verus.display()
        );
    }
    Ok(verus)
}

/// The commands that check the proofs with `verus`.
pub fn verify_steps(verus: &Path, toolchain: &str) -> Vec<Step> {
    let verus = verus.to_string_lossy();
    vec![
        Step::new(
            "rustup",
            &["toolchain", "install", toolchain, "--profile", "minimal"],
        ),
        Step::new(verus.as_ref(), &["--version"]).env("RUSTUP_TOOLCHAIN", toolchain),
        Step::new(
            verus.as_ref(),
            &[
                "--crate-type=lib",
                PROOF_ROOT,
                "--multiple-errors",
                "50",
                "--expand-errors",
            ],
        )
        // `cargo xtask` runs under the workspace toolchain; Verus needs its own.
        .env("RUSTUP_TOOLCHAIN", toolchain),
    ]
}

/// Scans for escape hatches, then installs Verus if needed and verifies.
///
/// # Errors
///
/// Returns an error if the scan finds a hatch, the download fails, or a
/// proof does not verify.
pub fn run(root: &Path, target_dir: &Path, dry_run: bool) -> Result<()> {
    scan(&root.join("verify").join("verus"))?;
    let config = Config::from_env();
    let verus = if let Some(local) = config.local_binary {
        local
    } else {
        let platform = platform(std::env::consts::OS, std::env::consts::ARCH)?;
        let cache = cache_dir(target_dir, &config.release);
        install(&config.release, platform, &cache, dry_run)?
    };
    run_all(&verify_steps(&verus, &config.toolchain), root, dry_run)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hatch_lines(source: &str) -> Vec<usize> {
        find_hatches(Path::new("p.rs"), source)
            .into_iter()
            .map(|h| h.line)
            .collect()
    }

    /// A fresh, empty directory under the system temp dir.
    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("xtask-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn every_escape_hatch_is_found() {
        for line in [
            "    assume(x > 0);",
            "    admit();",
            "#[verifier::external_body]",
            "#[verifier::external]",
            "pub axiom fn a();",
            "#[verifier::truncate]",
            "assume (x)",
            "{assume(false)}",
            "axiom",
        ] {
            assert_eq!(hatch_lines(line), [1], "{line}");
        }
    }

    #[test]
    fn ordinary_proof_text_is_not_a_hatch() {
        let source = "proof fn lemma(x: int)\n    requires x > 0,\n    ensures x >= 1,\n{\n    // we never assume anything\n    assert(x >= 1);\n}\nfn assumed(x: u8) {}\nfn my_assume(x: u8) {}\nlet axioms_used = 0;\nlet readmit = 1;";
        assert_eq!(hatch_lines(source), Vec::<usize>::new());
    }

    #[test]
    fn hatches_report_their_line_numbers() {
        assert_eq!(hatch_lines("ok\nadmit();\nok\nassume(false);"), [2, 4]);
    }

    #[test]
    fn scan_fails_on_a_hatch_and_passes_on_clean_proofs() {
        let dir = temp_dir("scan");
        std::fs::write(dir.join("a.rs"), "proof fn p() {}\n").expect("write");
        std::fs::write(dir.join("notes.txt"), "admit();\n").expect("write");
        scan(&dir).expect("clean proofs pass; other files are ignored");
        std::fs::write(dir.join("b.rs"), "proof fn q() { admit(); }\n").expect("write");
        let err = scan(&dir).expect_err("a hatch fails the scan");
        assert!(err.to_string().contains("1 trusted escape hatch"), "{err}");
        std::fs::remove_dir_all(&dir).expect("clean up");
    }

    #[test]
    fn scan_refuses_an_empty_or_missing_proof_directory() {
        let dir = temp_dir("empty");
        assert!(scan(&dir).is_err());
        assert!(scan(&dir.join("missing")).is_err());
        std::fs::remove_dir_all(&dir).expect("clean up");
    }

    #[test]
    fn the_repository_proofs_have_no_hatches() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        scan(&root.join("verify").join("verus")).expect("verify/verus is hatch-free");
    }

    #[test]
    fn platforms_map_to_release_asset_names() {
        assert_eq!(platform("linux", "x86_64").expect("linux"), "x86-linux");
        assert_eq!(platform("windows", "x86_64").expect("windows"), "x86-win");
        assert_eq!(
            platform("macos", "aarch64").expect("mac arm"),
            "arm64-macos"
        );
        assert_eq!(platform("macos", "x86_64").expect("mac intel"), "x86-macos");
        assert!(platform("linux", "aarch64").is_err());
    }

    #[test]
    fn version_is_the_tag_after_the_slash() {
        assert_eq!(version(RELEASE), "0.2026.11.02.8bf68ee");
        assert_eq!(version("0.1"), "0.1");
    }

    #[test]
    fn download_url_encodes_the_tag() {
        assert_eq!(
            download_url(RELEASE, "x86-linux"),
            "https://github.com/verus-lang/verus/releases/download/release%2F0.2026.11.02.8bf68ee/verus-0.2026.11.02.8bf68ee-x86-linux.zip"
        );
        assert_eq!(
            download_url(RELEASE, "arm64-macos"),
            "https://github.com/verus-lang/verus/releases/download/release%2F0.2026.11.02.8bf68ee/verus-0.2026.11.02.8bf68ee-arm64-macos.zip"
        );
    }

    #[test]
    fn binary_lives_in_the_versioned_cache() {
        let cache = cache_dir(Path::new("target"), RELEASE);
        assert_eq!(cache, Path::new("target/verus/0.2026.11.02.8bf68ee"));
        assert_eq!(
            binary(&cache, "x86-linux"),
            cache.join("verus-x86-linux").join("verus")
        );
        assert_eq!(
            binary(&cache, "x86-win"),
            cache.join("verus-x86-win").join("verus.exe")
        );
    }

    #[test]
    fn config_defaults_to_the_pins_and_reads_overrides() {
        let pinned = Config::from_vars(|_| None);
        assert_eq!(pinned.release, RELEASE);
        assert_eq!(pinned.toolchain, RUST_TOOLCHAIN);
        assert_eq!(pinned.local_binary, None);

        let custom = Config::from_vars(|name| match name {
            "VERUS" => Some("/opt/verus/verus".to_owned()),
            "VERUS_RELEASE" => Some("release/0.1".to_owned()),
            "VERUS_RUST_TOOLCHAIN" => Some(String::new()),
            _ => None,
        });
        assert_eq!(custom.release, "release/0.1");
        assert_eq!(custom.toolchain, RUST_TOOLCHAIN, "empty means unset");
        assert_eq!(custom.local_binary, Some(PathBuf::from("/opt/verus/verus")));
    }

    #[test]
    fn install_downloads_then_extracts_into_the_cache() {
        let cache = Path::new("/c");
        let lines: Vec<String> = install_steps(RELEASE, "x86-linux", cache)
            .iter()
            .map(ToString::to_string)
            .collect();
        let zip = cache.join("verus.zip");
        assert_eq!(
            lines,
            [
                format!(
                    "curl --fail --location --silent --show-error --retry 3 --output {} {}",
                    zip.display(),
                    download_url(RELEASE, "x86-linux")
                ),
                format!("unzip -q -o {} -d {}", zip.display(), cache.display()),
            ]
        );
        let windows = install_steps(RELEASE, "x86-win", cache);
        assert!(windows[1].to_string().starts_with("tar -xf"));
    }

    #[test]
    fn a_cached_release_is_not_downloaded_again() {
        let dir = temp_dir("cached");
        let verus = binary(&dir, "x86-linux");
        std::fs::create_dir_all(verus.parent().expect("parent")).expect("mkdir");
        std::fs::write(&verus, "").expect("write");
        // Not a dry run: a download would fail on the bogus release name.
        assert_eq!(
            install("release/none", "x86-linux", &dir, false).expect("cached"),
            verus
        );
        std::fs::remove_dir_all(&dir).expect("clean up");
    }

    #[test]
    fn verify_steps_install_the_toolchain_then_check_the_kernel() {
        let lines: Vec<String> = verify_steps(Path::new("/v/verus"), RUST_TOOLCHAIN)
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(
            lines,
            [
                "rustup toolchain install 1.99.1 --profile minimal",
                "RUSTUP_TOOLCHAIN=1.99.1 /v/verus --version",
                "RUSTUP_TOOLCHAIN=1.99.1 /v/verus --crate-type=lib verify/verus/kernel.rs --multiple-errors 50 --expand-errors",
            ]
        );
    }
}
