pub mod scan {
    use crate as pulse_ui;

    pub fn validate_root(path: &Path) -> io::Result<()> {
        let mut parents: Vec<_> = path.ancestors().collect();
        parents.reverse();
        for part in parents {
            let info = fs::symlink_metadata(part)?;
            if !info.is_dir() || info.file_attributes() & (SKIP | FILE_ATTRIBUTE_UNPINNED) != 0 {
                return Err(io::Error::other(
                    "Choose a resident local folder without links or placeholders.",
                ));
            }
        }
        Ok(())
    }

    include!(r"..\..\..\src\scan.rs");
}

#[path = r"..\..\..\src\storage.rs"]
pub mod storage;

pub fn bytes(n: u64) -> String {
    let mut size = n as f64;
    for unit in ["B", "KiB", "MiB", "GiB", "TiB", "PiB"] {
        if size < 1024. || unit == "PiB" {
            return format!("{size:.1} {unit}");
        }
        size /= 1024.;
    }
    unreachable!()
}
