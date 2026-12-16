//! `cargo xtask package`: release builds of the window (`tuple-isles-gui`)
//! and the terminal game (`tuple-isles`), packaged for the computer it
//! runs on.
//!
//! - **macOS**: `Tuple Isles.app` (the window, with an `Info.plist`) and the
//!   terminal game, both ad-hoc signed so Apple Silicon runs them, zipped
//!   with `ditto`. `--universal` builds `aarch64` and `x86_64` and joins
//!   each binary with `lipo`, so one download runs on every Mac.
//! - **Windows**: the two `.exe`s in a `.zip`.
//! - **Linux**: the two binaries in a `.tar.gz`.
//!
//! Each archive holds one folder, named like the archive, with the
//! programs, `README.md`, `LICENSE` and `FIRST-RUN.txt` (how to start the
//! game on that system). They are written to `<target>/package/`.
//!
//! Everything that does not depend on the host (the plan of operations,
//! `Info.plist`, the archive's name, the first-run notes) is pure and
//! tested on any system; only [`Op::run`] touches the disk.

use std::fmt;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use crate::step::Step;

/// The window's binary.
pub const GUI_BIN: &str = "tuple-isles-gui";

/// The terminal game's binary.
pub const CLI_BIN: &str = "tuple-isles";

/// The macOS application bundle's name.
pub const APP_NAME: &str = "Tuple Isles";

/// The bundle identifier (reverse DNS of the repository's home).
pub const BUNDLE_ID: &str = "io.github.madmax983.tuple-isles";

/// The oldest macOS the window supports: gpui 0.3's Metal renderer targets
/// macOS 12.
pub const MACOS_MIN: &str = "12.0";

/// The two Mac architectures a universal build joins.
pub const MAC_TARGETS: [&str; 2] = ["aarch64-apple-darwin", "x86_64-apple-darwin"];

/// The files copied from the repository into every archive.
const DOCS: [&str; 2] = ["README.md", "LICENSE"];

/// An operating system the game is packaged for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum System {
    /// macOS: an app bundle in a `.zip`.
    MacOs,
    /// Windows: `.exe`s in a `.zip`.
    Windows,
    /// Linux (and other Unixes): binaries in a `.tar.gz`.
    Linux,
}

impl System {
    /// The system this xtask runs on.
    pub fn host() -> Self {
        match std::env::consts::OS {
            "macos" => Self::MacOs,
            "windows" => Self::Windows,
            _ => Self::Linux,
        }
    }

    /// The name used in archive names.
    pub const fn slug(self) -> &'static str {
        match self {
            Self::MacOs => "macos",
            Self::Windows => "windows",
            Self::Linux => "linux",
        }
    }

    /// The suffix of an executable's file name.
    pub const fn exe(self) -> &'static str {
        match self {
            Self::Windows => ".exe",
            Self::MacOs | Self::Linux => "",
        }
    }

    /// The archive's extension.
    pub const fn archive_ext(self) -> &'static str {
        match self {
            Self::MacOs | Self::Windows => "zip",
            Self::Linux => "tar.gz",
        }
    }
}

/// What to package, and where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    /// The system packaged for (the host).
    pub os: System,
    /// The host's architecture (`std::env::consts::ARCH`).
    pub arch: String,
    /// macOS only: build both Mac architectures and join them.
    pub universal: bool,
    /// The workspace version (`[workspace.package] version`).
    pub version: String,
    /// The repository root.
    pub root: PathBuf,
    /// Cargo's target directory.
    pub target: PathBuf,
}

/// One operation of the packaging plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Op {
    /// Run a command.
    Run(Step),
    /// Delete a file or directory if it exists.
    Remove(PathBuf),
    /// Create a directory and its parents.
    MakeDir(PathBuf),
    /// Copy a file (keeping its permissions, so binaries stay executable).
    Copy(PathBuf, PathBuf),
    /// Write a text file.
    Write(PathBuf, String),
}

impl Op {
    /// Carries out the operation in `root`, echoing it first.
    ///
    /// # Errors
    ///
    /// The failing command or file operation, with the path involved.
    pub fn run(&self, root: &Path) -> Result<()> {
        match self {
            Self::Run(step) => step.run(root),
            Self::Remove(path) => {
                eprintln!("$ {self}");
                if path.is_dir() {
                    std::fs::remove_dir_all(path)
                } else if path.exists() {
                    std::fs::remove_file(path)
                } else {
                    Ok(())
                }
                .with_context(|| format!("could not remove {}", path.display()))
            }
            Self::MakeDir(path) => {
                eprintln!("$ {self}");
                std::fs::create_dir_all(path)
                    .with_context(|| format!("could not create {}", path.display()))
            }
            Self::Copy(from, to) => {
                eprintln!("$ {self}");
                std::fs::copy(from, to).map(drop).with_context(|| {
                    format!("could not copy {} to {}", from.display(), to.display())
                })
            }
            Self::Write(path, text) => {
                eprintln!("$ {self}");
                std::fs::write(path, text)
                    .with_context(|| format!("could not write {}", path.display()))
            }
        }
    }
}

impl fmt::Display for Op {
    /// Renders the operation as a shell line.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Run(step) => write!(f, "{step}"),
            Self::Remove(path) => write!(f, "rm -rf {}", quoted(path)),
            Self::MakeDir(path) => write!(f, "mkdir -p {}", quoted(path)),
            Self::Copy(from, to) => write!(f, "cp {} {}", quoted(from), quoted(to)),
            Self::Write(path, _) => write!(f, "write {}", quoted(path)),
        }
    }
}

/// A path for a shell line, single-quoted when it holds a space.
fn quoted(path: &Path) -> String {
    let text = path.display().to_string();
    if text.contains(' ') {
        format!("'{text}'")
    } else {
        text
    }
}

/// The workspace version from the root `Cargo.toml`'s
/// `[workspace.package]` table.
///
/// # Errors
///
/// When the table or its `version` is missing.
pub fn workspace_version(cargo_toml: &str) -> Result<String> {
    let mut in_table = false;
    for line in cargo_toml.lines().map(str::trim) {
        if line.starts_with('[') {
            in_table = line == "[workspace.package]";
            continue;
        }
        if !in_table {
            continue;
        }
        if let Some((key, value)) = line.split_once('=')
            && key.trim() == "version"
        {
            let version = value.trim().trim_matches('"');
            if version.is_empty() {
                break;
            }
            return Ok(version.to_owned());
        }
    }
    bail!("no version in the [workspace.package] table of Cargo.toml")
}

/// The macOS bundle's `Info.plist`.
pub fn info_plist(version: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleDevelopmentRegion</key>
	<string>en</string>
	<key>CFBundleDisplayName</key>
	<string>{APP_NAME}</string>
	<key>CFBundleExecutable</key>
	<string>{GUI_BIN}</string>
	<key>CFBundleIdentifier</key>
	<string>{BUNDLE_ID}</string>
	<key>CFBundleInfoDictionaryVersion</key>
	<string>6.0</string>
	<key>CFBundleName</key>
	<string>{APP_NAME}</string>
	<key>CFBundlePackageType</key>
	<string>APPL</string>
	<key>CFBundleShortVersionString</key>
	<string>{version}</string>
	<key>CFBundleVersion</key>
	<string>{version}</string>
	<key>LSApplicationCategoryType</key>
	<string>public.app-category.board-games</string>
	<key>LSMinimumSystemVersion</key>
	<string>{MACOS_MIN}</string>
	<key>NSHighResolutionCapable</key>
	<true/>
</dict>
</plist>
"#
    )
}

/// What `FIRST-RUN.txt` says on `os`.
pub fn first_run(os: System) -> String {
    let body = match os {
        System::MacOs => format!(
            "Drag \"{APP_NAME}.app\" to Applications (or anywhere) and open it.\n\
             \n\
             The app is not notarised by Apple, so the first time macOS says it\n\
             cannot check it for malicious software. Either:\n\
             \n\
             - right-click (or Control-click) \"{APP_NAME}.app\", choose Open, then\n\
             \x20 Open again in the dialog (on macOS 15 and later: try to open it\n\
             \x20 once, then System Settings > Privacy & Security > Open Anyway); or\n\
             - in Terminal, in the folder that holds it:\n\
             \x20     xattr -dr com.apple.quarantine \"{APP_NAME}.app\" {CLI_BIN}\n\
             \n\
             After that it opens with a double-click. The terminal game:\n\
             \x20   ./{CLI_BIN}\n\
             and the window with options, e.g. a bots-only game:\n\
             \x20   \"{APP_NAME}.app/Contents/MacOS/{GUI_BIN}\" watch\n"
        ),
        System::Windows => format!(
            "Double-click {GUI_BIN}.exe to play in a window. Windows SmartScreen\n\
             may warn that the program is unrecognised (it is not signed):\n\
             choose More info, then Run anyway.\n\
             \n\
             The terminal game, in PowerShell or cmd in this folder:\n\
             \x20   .\\{CLI_BIN}.exe\n"
        ),
        System::Linux => format!(
            "Play in a window:\n\
             \x20   ./{GUI_BIN}\n\
             It needs a Vulkan driver (on Debian and Ubuntu: mesa-vulkan-drivers)\n\
             and an X11 or Wayland session.\n\
             \n\
             The terminal game:\n\
             \x20   ./{CLI_BIN}\n"
        ),
    };
    format!(
        "Tuple Isles\n===========\n\n{body}\nBoth programs take the same options; add --help to list them.\nThe rules: https://github.com/madmax983/relcatan/blob/main/docs/rules.md\n"
    )
}

impl Package {
    /// The archive's folder and file name without its extension, e.g.
    /// `tuple-isles-0.1.0-macos-universal`.
    pub fn stem(&self) -> String {
        let arch = if self.universal && self.os == System::MacOs {
            "universal"
        } else {
            self.arch.as_str()
        };
        format!("tuple-isles-{}-{}-{arch}", self.version, self.os.slug())
    }

    /// Where archives are written.
    pub fn dist(&self) -> PathBuf {
        self.target.join("package")
    }

    /// The archive this plan produces.
    pub fn archive(&self) -> PathBuf {
        self.dist()
            .join(format!("{}.{}", self.stem(), self.os.archive_ext()))
    }

    /// The Rust targets to build: the host's, or both Mac architectures.
    fn targets(&self) -> Vec<Option<&'static str>> {
        if self.universal && self.os == System::MacOs {
            MAC_TARGETS.iter().copied().map(Some).collect()
        } else {
            vec![None]
        }
    }

    /// Where cargo puts `bin` built for `target`.
    fn built(&self, target: Option<&str>, bin: &str) -> PathBuf {
        let dir = target.map_or_else(|| self.target.clone(), |t| self.target.join(t));
        dir.join("release").join(format!("{bin}{}", self.os.exe()))
    }

    /// The release builds of both programs.
    fn build_steps(&self) -> Vec<Op> {
        let mut ops = Vec::new();
        if self.universal && self.os == System::MacOs {
            let mut args = vec!["target", "add"];
            args.extend(MAC_TARGETS);
            ops.push(Op::Run(Step::new("rustup", &args)));
        }
        // Named explicitly, so the build writes where the copy and `lipo`
        // read whatever `CARGO_BUILD_TARGET_DIR` or `build.target-dir` say.
        let target_dir = self.target.to_string_lossy();
        for target in self.targets() {
            let mut args = vec![
                "build",
                "--release",
                "--locked",
                "--target-dir",
                &target_dir,
                "-p",
                "isles-gui",
                "-p",
                "isles-cli",
                "--bins",
            ];
            if let Some(target) = target {
                args.extend(["--target", target]);
            }
            let step = Step::cargo(&args);
            // The binaries' minimum macOS matches the bundle's.
            ops.push(Op::Run(if self.os == System::MacOs {
                step.env("MACOSX_DEPLOYMENT_TARGET", MACOS_MIN)
            } else {
                step
            }));
        }
        ops
    }

    /// Puts `bin` at `to`: copied from the one build, or joined from both
    /// Mac architectures with `lipo`.
    fn place(&self, bin: &str, to: &Path) -> Op {
        let built: Vec<PathBuf> = self
            .targets()
            .into_iter()
            .map(|t| self.built(t, bin))
            .collect();
        if let [one] = built.as_slice() {
            return Op::Copy(one.clone(), to.to_path_buf());
        }
        let to = to.display().to_string();
        let built: Vec<String> = built.iter().map(|p| p.display().to_string()).collect();
        let mut args = vec!["-create", "-output", to.as_str()];
        args.extend(built.iter().map(String::as_str));
        Op::Run(Step::new("lipo", &args))
    }

    /// Every operation, in order: build, lay out the folder, sign (macOS),
    /// archive.
    pub fn plan(&self) -> Vec<Op> {
        let dist = self.dist();
        let folder = dist.join(self.stem());
        let archive = self.archive();
        let mut ops = self.build_steps();
        ops.push(Op::Remove(folder.clone()));
        ops.push(Op::Remove(archive.clone()));
        let exe = self.os.exe();
        let cli = folder.join(format!("{CLI_BIN}{exe}"));
        match self.os {
            System::MacOs => {
                let app = folder.join(format!("{APP_NAME}.app"));
                let contents = app.join("Contents");
                let gui = contents.join("MacOS").join(GUI_BIN);
                ops.push(Op::MakeDir(contents.join("MacOS")));
                ops.push(Op::Write(
                    contents.join("Info.plist"),
                    info_plist(&self.version),
                ));
                ops.push(Op::Write(contents.join("PkgInfo"), "APPL????".to_owned()));
                ops.push(self.place(GUI_BIN, &gui));
                ops.push(self.place(CLI_BIN, &cli));
            }
            System::Windows | System::Linux => {
                ops.push(Op::MakeDir(folder.clone()));
                ops.push(self.place(GUI_BIN, &folder.join(format!("{GUI_BIN}{exe}"))));
                ops.push(self.place(CLI_BIN, &cli));
            }
        }
        for doc in DOCS {
            ops.push(Op::Copy(self.root.join(doc), folder.join(doc)));
        }
        ops.push(Op::Write(folder.join("FIRST-RUN.txt"), first_run(self.os)));
        let folder_s = folder.display().to_string();
        let archive_s = archive.display().to_string();
        match self.os {
            System::MacOs => {
                let app = folder.join(format!("{APP_NAME}.app")).display().to_string();
                let cli = cli.display().to_string();
                // Ad-hoc signatures: Apple Silicon refuses to run unsigned
                // code, and lipo's output needs signing again.
                ops.push(Op::Run(Step::new(
                    "codesign",
                    &["--force", "--deep", "-s", "-", &app],
                )));
                ops.push(Op::Run(Step::new(
                    "codesign",
                    &["--force", "-s", "-", &cli],
                )));
                ops.push(Op::Run(Step::new(
                    "codesign",
                    &["--verify", "--deep", "--strict", &app],
                )));
                ops.push(Op::Run(Step::new(
                    "ditto",
                    &["-c", "-k", "--keepParent", &folder_s, &archive_s],
                )));
            }
            System::Windows => {
                let script = format!(
                    "Compress-Archive -Path '{folder_s}' -DestinationPath '{archive_s}' -Force"
                );
                ops.push(Op::Run(Step::new(
                    "powershell",
                    &["-NoProfile", "-NonInteractive", "-Command", &script],
                )));
            }
            System::Linux => {
                let dist = dist.display().to_string();
                let stem = self.stem();
                ops.push(Op::Run(Step::new(
                    "tar",
                    &["-czf", &archive_s, "-C", &dist, &stem],
                )));
            }
        }
        ops
    }
}

/// Carries out (or, with `dry_run`, prints) the plan, then names the archive.
///
/// # Errors
///
/// `--universal` off macOS, or the first failing operation.
pub fn run(package: &Package, dry_run: bool) -> Result<()> {
    if package.universal && package.os != System::MacOs {
        bail!("--universal builds a macOS app for both Mac architectures; run it on a Mac");
    }
    for op in package.plan() {
        if dry_run {
            println!("{op}");
        } else {
            op.run(&package.root)?;
        }
    }
    if !dry_run {
        println!("{}", package.archive().display());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn package(os: System, universal: bool) -> Package {
        Package {
            os,
            arch: "x86_64".to_owned(),
            universal,
            version: "0.1.0".to_owned(),
            root: PathBuf::from("/w"),
            target: PathBuf::from("/w/target"),
        }
    }

    /// The plan as text, with `/` for every path separator: on Windows
    /// `Path::join` writes a backslash, and the expected plans are written once.
    fn lines(package: &Package) -> Vec<String> {
        package
            .plan()
            .iter()
            .map(|op| op.to_string().replace('\\', "/"))
            .collect()
    }

    #[test]
    fn reads_the_workspace_version() {
        let toml = "[workspace]\nmembers = []\n\n[workspace.package]\nversion = \"1.2.3\"\nedition = \"2024\"\n\n[dependencies]\nversion = \"9\"\n";
        assert_eq!(workspace_version(toml).expect("version"), "1.2.3");
        assert!(workspace_version("[package]\nversion = \"1.0.0\"\n").is_err());
        assert!(workspace_version("[workspace.package]\nversion = \"\"\n").is_err());
    }

    #[test]
    fn the_real_workspace_has_a_version() {
        let toml =
            std::fs::read_to_string(crate::workspace_root().join("Cargo.toml")).expect("read");
        assert_ne!(workspace_version(&toml).expect("version"), "");
    }

    #[test]
    fn info_plist_names_the_binary_bundle_and_version() {
        let plist = info_plist("0.4.2");
        for wanted in [
            "<key>CFBundleExecutable</key>\n\t<string>tuple-isles-gui</string>",
            "<key>CFBundleIdentifier</key>\n\t<string>io.github.madmax983.tuple-isles</string>",
            "<key>CFBundleName</key>\n\t<string>Tuple Isles</string>",
            "<key>CFBundleShortVersionString</key>\n\t<string>0.4.2</string>",
            "<key>CFBundlePackageType</key>\n\t<string>APPL</string>",
            "<key>LSMinimumSystemVersion</key>\n\t<string>12.0</string>",
            "<key>NSHighResolutionCapable</key>\n\t<true/>",
        ] {
            assert!(plist.contains(wanted), "missing {wanted:?} in\n{plist}");
        }
        assert!(plist.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n"));
        assert_eq!(
            plist.matches("<key>").count(),
            plist.matches("</key>").count()
        );
        assert_eq!(plist.matches("<string>").count(), 11);
        assert!(plist.trim_end().ends_with("</plist>"));
    }

    #[test]
    fn archives_are_named_for_version_system_and_architecture() {
        assert_eq!(
            package(System::MacOs, true).archive(),
            Path::new("/w/target/package/tuple-isles-0.1.0-macos-universal.zip")
        );
        assert_eq!(
            package(System::MacOs, false).stem(),
            "tuple-isles-0.1.0-macos-x86_64"
        );
        assert_eq!(
            package(System::Windows, false).archive(),
            Path::new("/w/target/package/tuple-isles-0.1.0-windows-x86_64.zip")
        );
        assert_eq!(
            package(System::Linux, false).archive(),
            Path::new("/w/target/package/tuple-isles-0.1.0-linux-x86_64.tar.gz")
        );
    }

    #[test]
    fn regression_package_builds_into_the_directory_it_copies_from() {
        // The build once took cargo's own target directory (which
        // `CARGO_BUILD_TARGET_DIR` or `build.target-dir` may move) while the
        // copy read `CARGO_TARGET_DIR` or `<root>/target`.
        for (os, universal) in [
            (System::Linux, false),
            (System::Windows, false),
            (System::MacOs, false),
            (System::MacOs, true),
        ] {
            let mut p = package(os, universal);
            p.target = PathBuf::from("/elsewhere");
            for op in p.plan() {
                if let Op::Run(step) = op {
                    let line = step.to_string();
                    if line.contains("cargo build") {
                        assert!(line.contains("--target-dir /elsewhere "), "{line}");
                    }
                }
            }
        }
    }

    #[test]
    fn linux_builds_both_programs_and_tars_them_with_the_docs() {
        let dir = "/w/target/package/tuple-isles-0.1.0-linux-x86_64";
        assert_eq!(
            lines(&package(System::Linux, false)),
            [
                "cargo build --release --locked --target-dir /w/target -p isles-gui -p isles-cli \
                 --bins"
                    .to_owned(),
                format!("rm -rf {dir}"),
                format!("rm -rf {dir}.tar.gz"),
                format!("mkdir -p {dir}"),
                format!("cp /w/target/release/tuple-isles-gui {dir}/tuple-isles-gui"),
                format!("cp /w/target/release/tuple-isles {dir}/tuple-isles"),
                format!("cp /w/README.md {dir}/README.md"),
                format!("cp /w/LICENSE {dir}/LICENSE"),
                format!("write {dir}/FIRST-RUN.txt"),
                format!(
                    "tar -czf {dir}.tar.gz -C /w/target/package tuple-isles-0.1.0-linux-x86_64"
                ),
            ]
        );
    }

    #[test]
    fn windows_zips_the_exes_with_powershell() {
        let dir = "/w/target/package/tuple-isles-0.1.0-windows-x86_64";
        let lines = lines(&package(System::Windows, false));
        assert!(lines.contains(&format!(
            "cp /w/target/release/tuple-isles-gui.exe {dir}/tuple-isles-gui.exe"
        )));
        assert!(lines.contains(&format!(
            "cp /w/target/release/tuple-isles.exe {dir}/tuple-isles.exe"
        )));
        assert_eq!(
            lines.last().expect("an archive step"),
            &format!(
                "powershell -NoProfile -NonInteractive -Command \
                 'Compress-Archive -Path '{dir}' -DestinationPath '{dir}.zip' -Force'"
            )
        );
    }

    #[test]
    fn macos_universal_builds_both_architectures_joins_signs_and_zips_an_app() {
        let dir = "/w/target/package/tuple-isles-0.1.0-macos-universal";
        let app = format!("{dir}/Tuple Isles.app");
        assert_eq!(
            lines(&package(System::MacOs, true)),
            [
                "rustup target add aarch64-apple-darwin x86_64-apple-darwin".to_owned(),
                "MACOSX_DEPLOYMENT_TARGET=12.0 cargo build --release --locked --target-dir /w/target \
                 -p isles-gui \
                 -p isles-cli --bins --target aarch64-apple-darwin"
                    .to_owned(),
                "MACOSX_DEPLOYMENT_TARGET=12.0 cargo build --release --locked --target-dir /w/target \
                 -p isles-gui \
                 -p isles-cli --bins --target x86_64-apple-darwin"
                    .to_owned(),
                format!("rm -rf {dir}"),
                format!("rm -rf {dir}.zip"),
                format!("mkdir -p '{app}/Contents/MacOS'"),
                format!("write '{app}/Contents/Info.plist'"),
                format!("write '{app}/Contents/PkgInfo'"),
                format!(
                    "lipo -create -output '{app}/Contents/MacOS/tuple-isles-gui' \
                     /w/target/aarch64-apple-darwin/release/tuple-isles-gui \
                     /w/target/x86_64-apple-darwin/release/tuple-isles-gui"
                ),
                format!(
                    "lipo -create -output {dir}/tuple-isles \
                     /w/target/aarch64-apple-darwin/release/tuple-isles \
                     /w/target/x86_64-apple-darwin/release/tuple-isles"
                ),
                format!("cp /w/README.md {dir}/README.md"),
                format!("cp /w/LICENSE {dir}/LICENSE"),
                format!("write {dir}/FIRST-RUN.txt"),
                format!("codesign --force --deep -s - '{app}'"),
                format!("codesign --force -s - {dir}/tuple-isles"),
                format!("codesign --verify --deep --strict '{app}'"),
                format!("ditto -c -k --keepParent {dir} {dir}.zip"),
            ]
        );
    }

    #[test]
    fn macos_for_the_host_architecture_copies_instead_of_joining() {
        let lines = lines(&package(System::MacOs, false));
        assert!(lines[0].starts_with("MACOSX_DEPLOYMENT_TARGET=12.0 cargo build"));
        assert!(!lines[0].contains("--target "));
        assert!(lines.iter().all(|l| !l.starts_with("lipo")));
        assert!(lines.iter().any(|l| {
            l.starts_with("cp /w/target/release/tuple-isles-gui ")
                && l.ends_with("Tuple Isles.app/Contents/MacOS/tuple-isles-gui'")
        }));
    }

    #[test]
    fn universal_is_refused_off_macos() {
        let err = run(&package(System::Linux, true), true).expect_err("not a Mac");
        assert!(err.to_string().contains("macOS"), "{err}");
    }

    #[test]
    fn first_run_notes_explain_each_system() {
        let mac = first_run(System::MacOs);
        assert!(mac.contains("xattr -dr com.apple.quarantine \"Tuple Isles.app\""));
        assert!(mac.contains("Open"));
        assert!(first_run(System::Windows).contains("Run anyway"));
        assert!(first_run(System::Linux).contains("mesa-vulkan-drivers"));
        for os in [System::MacOs, System::Windows, System::Linux] {
            assert!(first_run(os).contains("--help"));
        }
    }

    #[test]
    fn the_plan_runs_its_file_operations() {
        let tmp = std::env::temp_dir().join(format!("xtask-package-{}", std::process::id()));
        let file = tmp.join("a").join("note.txt");
        let copy = tmp.join("a").join("copy.txt");
        for op in [
            Op::Remove(tmp.clone()),
            Op::MakeDir(tmp.join("a")),
            Op::Write(file.clone(), "hello".to_owned()),
            Op::Copy(file.clone(), copy.clone()),
            Op::Remove(file.clone()),
        ] {
            op.run(&tmp).expect("op");
        }
        assert!(!file.exists());
        assert_eq!(std::fs::read_to_string(&copy).expect("copy"), "hello");
        Op::Remove(tmp.clone())
            .run(Path::new("."))
            .expect("clean up");
        assert!(!tmp.exists());
        assert!(
            Op::Copy(file, copy)
                .run(Path::new("."))
                .expect_err("nothing to copy")
                .to_string()
                .contains("could not copy")
        );
    }

    #[test]
    fn the_host_is_one_of_the_three_systems() {
        let os = System::host();
        assert!(matches!(
            os,
            System::MacOs | System::Windows | System::Linux
        ));
        assert_eq!(cfg!(windows), os == System::Windows);
        assert_eq!(cfg!(target_os = "macos"), os == System::MacOs);
    }
}
