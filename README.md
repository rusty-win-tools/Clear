<p align="center"><img src="docs/images/banner.svg" width="100%" alt="Clear space map illustration: videos take up 45 GiB of a 100 GiB folder"></p>
<h1 align="center"><img src="docs/images/icon.svg" width="40" height="40" align="middle" alt=""> Rusty Clear</h1>
<p align="center">
  <a href="https://github.com/rusty-win-tools/Clear/actions/workflows/windows.yml"><img src="https://github.com/rusty-win-tools/Clear/actions/workflows/windows.yml/badge.svg?branch=main" alt="Windows CI and release"></a>
  <a href="https://github.com/rusty-win-tools/Clear/actions/workflows/security.yml"><img src="https://github.com/rusty-win-tools/Clear/actions/workflows/security.yml/badge.svg?branch=main" alt="Repository security"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue" alt="MIT license"></a>
</p>
<p align="center">See where your disk space went and decide what to keep, one file at a time.</p>
<p align="center"><a href="#windows-downloads">Install</a> &middot; <a href="#read-the-map">Read the map</a> &middot; <a href="#before-you-recycle">Before you recycle</a> &middot; <a href="#scan-limits-and-privacy">Privacy</a> &middot; <a href="#build-from-source">Build</a> &middot; <a href="https://github.com/rusty-win-tools/Clear/blob/main/docs/images/icon.ico?raw=true">Windows icon</a></p>

Clear is a native Rust storage explorer for Windows 10 and 11. It scans a
folder or drive on demand. Scanning is read-only, needs no indexing service
and can be cancelled at any time.

## Windows downloads

Choose the download that matches **Settings > System > About > System type**. No GitHub account is required.

| Your PC | Installer | Portable |
| --- | --- | --- |
| Intel or AMD (x64) | [Install x64](https://github.com/rusty-win-tools/Clear/releases/latest/download/Clear-windows-x64.msi) | [x64 ZIP](https://github.com/rusty-win-tools/Clear/releases/latest/download/Clear-windows-x64.zip) |
| Windows on Arm (ARM64) | [Install ARM64](https://github.com/rusty-win-tools/Clear/releases/latest/download/Clear-windows-arm64.msi) | [ARM64 ZIP](https://github.com/rusty-win-tools/Clear/releases/latest/download/Clear-windows-arm64.zip) |

- **Installer:** Close the app before updating. Run the MSI, then open **Rusty Clear** from Start. It installs for your account only. Uninstall in **Settings > Apps** without removing your data or portable copies.
- **Portable:** Extract the **entire ZIP** into a new folder and run `Clear.exe`. Keep `rusty-clear-engine.exe`, the runtime, resources and subfolders together.

Both formats contain the WinUI 3 app, its local Rust engine, .NET and the Windows App SDK.
`Clear.exe` alone is not a portable copy. To check the download in PowerShell, run
`Get-FileHash .\Clear-windows-x64.msi -Algorithm SHA256`, replacing the filename with your MSI or ZIP.
Compare the hash with the entry in [SHA256SUMS.txt](https://github.com/rusty-win-tools/Clear/releases/latest/download/SHA256SUMS.txt) from the same release.

Start with **Scan folder** or drop a folder onto the window. For a whole drive,
use **Drives**. You can also start a scan from PowerShell:

```powershell
.\Clear.exe "$HOME\Downloads"
```

## Read the map

**Space map** gives each folder a rectangle proportional to the bytes inside.
Open a large block to drill down, or use the table to compare precise sizes.
**Large files** ranks individual files across the entire scan, regardless of
how deeply they are nested.

**Duplicates** starts with files of equal length. Choose a minimum of 1, 10 or
100 MiB. Clear checks file identities, compares a prefix, then computes a full
BLAKE3 hash for remaining candidates. It skips protected files and additional
hard links. Two identical files can still be needed in different places.
Right-click a result to locate it in Explorer.

| Control | Action |
| --- | --- |
| <kbd>Ctrl</kbd> + <kbd>F</kbd> | Filter the current folder or file list by name. |
| <kbd>Ctrl</kbd> + <kbd>B</kbd> | Collapse or expand the sidebar. |
| **Review** | See the whole selection, including files hidden by a filter. |

## Before you recycle

Select up to 500 individual files and review their paths. Clear checks paths,
attributes, lengths and timestamps again before asking Windows to move files
to the Recycle Bin. Only eligible files on local fixed disks can be selected.
Folders, read-only files, protected system paths, network shares and removable
drives are excluded.

**Clear never empties the Recycle Bin.** Cancel any Windows prompt for permanent
deletion. You can restore recycled files from the bin. Space used by those
files is generally not freed until the bin is emptied.

## Scan limits and privacy

Scan data stays in memory. Clear skips reparse points, offline placeholders,
unavailable files, system volume metadata and the Recycle Bin. It marks results
as partial at 2 million entries or 128 MiB of names. Totals use file lengths.
Compression, sparse files and hard links can change the space you recover.

## App updates

**App updates > Check for updates** compares this copy with the latest stable release on GitHub.
Turn on **Check automatically** for daily checks while the app is open and an in-app notice for each new version.
Checks are optional and off by default. They request only this app's public release address, never upload
your files or install anything. Check preferences and results are saved locally.

## Worksets and offline guide

Open **Worksets** from the sidebar or press **Ctrl+Alt+J**. Search page names,
saved worksets and the built-in guide. Press Enter to open the first matching page.
Choose **Build**, add pages in the order you use them, rearrange the steps and
save a named workset. Reopen it under **Saved** and choose a step to go there.
Press **Ctrl+Alt+J** again to pick up at the next step. A step changes the view;
it never automatically runs a command. Up to 24 worksets are stored locally in
`worksets.txt` alongside appearance settings.

To reuse inputs, drop them into the app first. **Attach last drop** adds up to
64 local paths to a draft. Saving records the paths in plain text, not the files
or unsaved changes. Review the list and use **Open inputs in this view** to send
it through the normal drop handler. Existing format and item limits still apply.
Removing a workset never removes source files.

## WinUI 3 and local builds

The Windows downloads use WinUI 3 and a local Rust engine. Settings and
Worksets live in `%LOCALAPPDATA%\Rusty\Clear.WinUI`, separate from the classic app.

For a framework-dependent build, use the .NET 10 SDK, Windows App Runtime 2, stable Rust
for MSVC, Visual C++ tools and the Windows SDK:

```powershell
dotnet build .\winui\RustyClear.csproj -c Release -r win-x64 -p:Platform=x64
cargo test --locked --release --manifest-path .\winui\engine\Cargo.toml
```

Open `Clear.exe` in the build output. Keep `rusty-clear-engine.exe` and
the other output files beside it. Press **Ctrl+Alt+J** for Worksets and help.

For a self-contained build, run `.\release.ps1` from the repository root.
It checks the Rust engine, publishes the WinUI project and verifies the ZIP
under `dist`. The root Cargo project also contains the classic interface.
GitHub Actions builds x64 and ARM64, checks the installers against the ZIPs,
and publishes both formats and checksums only for the PR merge at the tip of `main`.

## Build from source

Install [stable Rust](https://rustup.rs) with rustfmt and Clippy, Visual Studio
C++ desktop tools for your CPU and the Windows SDK. Run `.\release.ps1` in
PowerShell to check formatting, run tests and Clippy, and verify the complete
WinUI package in `dist\Clear-windows-<arch>.zip`. The UI crate is included.

For a cross-build, install the matching MSVC libraries and Rust target, then
pass `-Architecture arm64` or `-Architecture x64`. Cross-builds compile tests
without running them. GitHub Actions checks pull requests and `main` on both
native architectures. Passing PR merges to `main` publish a versioned GitHub Release.
[Microsoft Store packaging and submission](https://github.com/rusty-win-tools/Clear/blob/main/store/README.md)
are paused.

### Build the Windows installer

From the repository root in PowerShell 7.3 or later, with the .NET 10 SDK:

```powershell
.\release.ps1 -Architecture x64
.\installer\build.ps1 -Architecture x64
```

Use `arm64` in both commands for Windows on Arm. The installer script restores WiX 5.0.2
in a temporary folder and checks every installed file against the ZIP before writing
the MSI to `dist`.
