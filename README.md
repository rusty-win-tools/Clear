<p align="center"><img src="docs/images/banner.svg" width="100%" alt="Clear space map illustration: videos take up 45 GiB of a 100 GiB folder"></p>
<h1 align="center"><img src="docs/images/icon.svg" width="40" height="40" align="middle" alt=""> Clear</h1>
<p align="center">See where your disk space went and decide what to keep, one file at a time.</p>
<p align="center"><a href="https://github.com/rusty-win-tools/Clear/releases/latest">Windows downloads</a> &middot; <a href="#read-the-map">Space map</a> &middot; <a href="#before-you-recycle">File safety</a> &middot; <a href="#build-from-source">Build</a></p>

Clear is a native Rust storage explorer for Windows 10 and 11. It scans a
folder or drive on demand. Scanning is read-only, needs no indexing service
and can be cancelled at any time.

## Get Clear

Sign in with repository access and download the portable ZIP for
[Intel or AMD (x64)](https://github.com/rusty-win-tools/Clear/releases/latest/download/Clear-windows-x64.zip)
or [Windows on Arm (ARM64)](https://github.com/rusty-win-tools/Clear/releases/latest/download/Clear-windows-arm64.zip).
Extract it and open `Clear.exe`. The [latest release](https://github.com/rusty-win-tools/Clear/releases/latest)
also includes standalone executables and `SHA256SUMS.txt`.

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

## Build from source

Install [stable Rust](https://rustup.rs) with rustfmt and Clippy, Visual Studio
C++ desktop tools for your CPU and the Windows SDK. Run `.\release.ps1` in
PowerShell to check formatting, run tests and Clippy, and verify the native
executable in `dist\Clear-windows-<arch>.zip`. The UI crate is included.

For a cross-build, install the matching MSVC libraries and Rust target, then
pass `-Architecture arm64` or `-Architecture x64`. Cross-builds compile tests
without running them. GitHub Actions checks pull requests and `main` on both
native architectures. Passing `main` builds publish a versioned GitHub Release.
[Microsoft Store packaging and submission](https://github.com/rusty-win-tools/Clear/blob/main/store/README.md)
use the same verified binaries.
