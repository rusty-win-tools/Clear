# Clear

Run `Clear.exe` on Windows 10/11 x64. Choose a drive, drop a folder, or pass a folder path on the command line. No indexing service is installed. Cancel a scan at any time. **Ctrl+B** collapses the rail, **Ctrl+F** filters names.

**Space map** sizes rectangles by logical bytes. Choose a folder to drill down, or use the table below the map. **Large files** ranks the entire tree. Right-click a row to locate it. **Duplicates** compares same-size files using a prefix filter, Windows file identities and a full BLAKE3 hash; choose a 1, 10 or 100 MiB minimum. It skips protected files and additional hard links. Matching content is a suggestion, not permission to remove it.

Select individual files and check **Review**. The confirmation includes every selected path, even if a filter is active. Clear rechecks paths, sizes and timestamps before asking the Windows shell to recycle them. No folders, network drives, removable media, read-only files or protected system paths are eligible. Clear never empties the Recycle Bin. Cancel any Windows prompt for permanent deletion. Restore from the Recycle Bin if needed.

Scans skip reparse points, offline placeholders, unavailable files, system volume metadata and the Recycle Bin. A partial scan is flagged at 2 million entries or 128 MiB of names. Folder totals count paths, not allocated clusters: compression, sparse files and hard links can make actual reclaimed space different. Scan data stays in memory.

Build with stable Rust MSVC x64, Visual Studio C++ Build Tools and a Windows SDK. `.\release.ps1` checks the source, runs tests and packages `dist\Clear-windows-x64.zip`. The tokenized UI is included.
