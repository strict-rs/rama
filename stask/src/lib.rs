//! Consumer-owned repository extension composition.
//!
//! Standard repository workflows execute through the installed `template`
//! binary. This crate compiles only the guarded local `x` registry.

use std::process::ExitCode;

pub mod extensions;

/// Run the guarded repository-specific extension surface.
#[must_use = "return the extension command's exit status from the process entry point"]
pub fn run() -> ExitCode {
    template_stask::run_with_extensions(extensions::commands())
}
