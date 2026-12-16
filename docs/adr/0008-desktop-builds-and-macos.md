# ADR 0008: Desktop builds for macOS, Windows and Linux

- Status: accepted
- Date: 2026-12-15

## Context

The window (`tuple-isles-gui`, [ADR 0006](0006-gpui-desktop-ui.md)) was
built and tested on Linux. A player on a Mac could not play it:

- **Building needed Xcode.** gpui 0.3 draws with Metal on macOS. By
  default its build script (`gpui_platform_apple`'s `build.rs`) compiles
  the Metal shaders with `xcrun metal` and `xcrun metallib`. Those tools
  ship only with the full Xcode (and, on recent Xcode, as a separately
  downloaded Metal toolchain), not with the Command Line Tools that
  `rustup` and most Rust users have. The build stopped with a
  `metal shader compilation failed` error.
- **There was nothing to download.** Playing meant installing Rust 1.100
  and building from source.
- **Nothing opened the window off Linux.** CI ran the test suite on
  Linux, macOS and Windows and it passed, but the tests use gpui's
  test platform, which needs no display and no GPU. Nobody checked that
  the real window starts on macOS or Windows.

## Decision

**Runtime shaders on macOS.** `isles-gui` turns on `gpui_platform`'s
`runtime_shaders` feature. gpui then embeds the shader source (stitched
with its generated header by the build script, with no external tool)
and compiles it with Metal's own compiler when the first window opens
(`MTLDevice newLibraryWithSource`, part of every macOS). The build needs
only `rustup` and the Command Line Tools. The feature only reaches
`gpui_platform_macos` and `gpui_platform_ios`, so it changes nothing on
Linux (Vulkan through wgpu) or Windows (Direct3D 11). The cost is one
shader compilation each time the window opens, before the first frame.

**A smoke check that opens the real window.** `tuple-isles-gui --smoke`
(parsed in `launch.rs`) opens the normal window on a seeded bots-only
game (seed 7, four bots, 50 ms between bot moves), waits until the board
has been painted and the bots' moves have added 12 lines to the log,
prints what it saw and quits with code 0. Anything else exits non-zero:
an engine fault, a window that cannot open (no GPU adapter, no surface),
120 seconds without success, or a window closed early. A watchdog
thread ends the process if gpui never gets that far. Failures end the
process directly rather than through gpui's quit, because on macOS
quitting the application exits from inside the event loop with code 0.

On Linux with neither `DISPLAY` nor `WAYLAND_DISPLAY`, gpui falls back to
a headless platform that lays out windows but draws nothing. The game,
smoke check or not, now refuses to start there with an error, so the
check cannot pass without a display and a player is told to use the
terminal game instead of getting an invisible window.

CI's test job runs the smoke check after the tests on all three systems:
on macOS directly (Metal; GitHub's macOS runners have a paravirtualised
Metal device and a logged-in session), on Windows directly (Direct3D 11; gpui
takes the first adapter that supports feature level 10.1 with compute
shaders, which on a runner without a GPU is Microsoft's WARP software
rasteriser), and on Linux under `xvfb-run` with Mesa's lavapipe software
Vulkan driver (`mesa-vulkan-drivers`). None of the three steps is
optional.

**Packaging lives in the xtask.** `cargo xtask package` builds release
binaries of the window and the terminal game (`--locked`, and
`--target-dir` set to the directory it then copies from, so a
`CARGO_BUILD_TARGET_DIR` or `build.target-dir` setting cannot split the
two) and packages them for the system it runs on, in `<target>/package/`:

| System | Archive | Holds |
|--------|---------|-------|
| macOS | `tuple-isles-VERSION-macos-ARCH.zip` (`universal` with `--universal`) | `Tuple Isles.app` (the window), `tuple-isles` |
| Windows | `tuple-isles-VERSION-windows-ARCH.zip` | `tuple-isles-gui.exe`, `tuple-isles.exe` |
| Linux | `tuple-isles-VERSION-linux-ARCH.tar.gz` | `tuple-isles-gui`, `tuple-isles` |

Each archive holds one folder with the programs, `README.md`, `LICENSE`
and `FIRST-RUN.txt` (how to start them on that system). The plan is
data (`package::Op`: commands, directories, copies, written files), as
`step.rs` is for the other tasks: unit tests on
Linux compare the plan for each system with the expected commands, and
check the `Info.plist`, the archive names and the first-run notes;
`--dry-run` prints the plan. Only running it needs the system.

On macOS the bundle is `Contents/Info.plist` (`CFBundleExecutable`
`tuple-isles-gui`, `CFBundleIdentifier` `io.github.madmax983.tuple-isles`,
`CFBundleName` "Tuple Isles", `CFBundleShortVersionString` the workspace
version, `LSMinimumSystemVersion` 12.0 as gpui's Metal renderer requires,
`NSHighResolutionCapable`), `Contents/PkgInfo` and
`Contents/MacOS/tuple-isles-gui`. The binaries are built with
`MACOSX_DEPLOYMENT_TARGET=12.0` to match. `--universal` builds
`aarch64-apple-darwin` and `x86_64-apple-darwin` and joins each program
with `lipo`, so one download runs on Apple Silicon and Intel Macs. The
archive is made with `ditto -c -k --keepParent`, which keeps the bundle's
permissions and signature. Windows archives are made with PowerShell's
`Compress-Archive`, Linux ones with `tar`; the xtask stays free of
dependencies beyond `anyhow`.

**Ad-hoc signing, no notarisation.** On macOS the app and the terminal
game are signed ad hoc (`codesign --force --deep -s -`) and the bundle's
signature is verified. Apple Silicon refuses to run unsigned code, and a
`lipo` output must be signed again. Notarisation would let the app open
without a warning, but it needs a paid Apple Developer account, a
Developer ID certificate and an app-specific password stored as CI
secrets; this project has none. A downloaded app is therefore
quarantined, and the first launch needs right-click > Open (on macOS 15
and later: try once, then System Settings > Privacy & Security > Open
Anyway) or `xattr -dr com.apple.quarantine "Tuple Isles.app"`. The
README and `FIRST-RUN.txt` say so. Windows builds are unsigned too;
SmartScreen asks for More info > Run anyway.

**A Mac app's menu and arguments.** gpui installs no application menu,
so without one a Mac window has no *Quit* item and Cmd-Q does nothing.
`isles_gui::menu::install` adds a *Tuple Isles* menu with *Quit Tuple
Isles*, bound to Cmd-Q (Ctrl-Q on Linux and Windows). Finder may start
an app with a `-psn_…` process serial number argument (notably on a
quarantined first launch); the argument parser drops it instead of
refusing it as unknown, which would quit before the window opened with
the error on a stderr nobody sees.

**Windows GUI program.** Release builds of `tuple-isles-gui` use the
Windows GUI subsystem, so starting it from Explorer opens no console
window beside the game. Debug builds keep the console.

**Release workflow.** `.github/workflows/release.yml` runs
`cargo xtask package` on `macos-latest` (`--universal`), `windows-2022`
and `ubuntu-24.04`, runs the smoke check on the packaged program (the
bundle's binary on macOS) and uploads the archives as workflow
artifacts on every push to `main`, on pull requests that touch the
packaging and on manual runs. A pushed `v*` tag that matches the
workspace version also creates the GitHub Release of that tag (if
needed) and attaches the archives with `gh release upload`, the only job
with `contents: write`.

## Consequences

- `cargo run -p isles-gui` works on any Mac with `rustup` (Rust 1.100 or
  newer, see ADR 0006) and the Command Line Tools; Xcode is not needed.
  Windows still compiles gpui's Direct3D shaders at build time, with the
  Windows SDK's `fxc.exe`; the Visual Studio C++ build tools that
  `rustup-init` installs include it.
- Every CI run proves the window opens, draws and plays on the three
  systems, with software renderers where the runner has no GPU; a
  renderer that only fails on real hardware would not be caught.
- Players can download a build from a release or from a CI run's
  artifacts instead of building it. The first launch on macOS needs the
  Gatekeeper step until the project notarises its builds; adding that
  later is a change to `package.rs` and the release workflow only.
- Linux archives are built on Ubuntu 24.04 and may not start where glibc
  is older than its 2.39; the window also needs a Vulkan driver.
- Started from a terminal on Windows, a release `tuple-isles-gui` prints
  nothing (`--help` included); `cargo run`, bash and CI pass it their
  output handles, and the terminal game is a console program as before.
- If gpui changes how it builds Metal shaders (or drops
  `runtime_shaders`), the macOS build breaks again; CI's macOS jobs and
  the release workflow catch it.
