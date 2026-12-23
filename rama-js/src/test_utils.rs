use std::fs::File;
use std::path::Path;
use std::sync::OnceLock;

use crate::JsBackend;

pub(crate) static CACHE_ROOT: OnceLock<&Path> = OnceLock::new();

/// Reuse compiled components across test processes in a trusted Cargo target directory.
///
/// Call with `env!("CARGO_TARGET_TMPDIR")` before the first engine use in a test
/// binary. The first directory applies to the whole process. Each engine still
/// initializes lazily, and each runtime gets its own store and guest state.
pub fn use_compilation_cache(root: &'static str) {
    CACHE_ROOT.get_or_init(|| Path::new(root));
}

// Wasmtime publishes an entry atomically, but concurrent processes can all miss
// it first. Serialize only initialization of the same backend and fuel mode.
pub(crate) fn compilation_lock(
    dir: &Path,
    backend: JsBackend,
    metered: bool,
) -> std::io::Result<File> {
    let file = File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join(format!("{backend:?}-{metered}.lock")))?;
    file.lock()?;
    Ok(file)
}
