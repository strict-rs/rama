### Rama’s `upgrade` stage

- While `template.config.toml` selects `stage = "upgrade"`, Rama’s `Cargo.toml` and `clippy.toml` govern the product crates and their tests. These rules take precedence over the shared lint and test conventions below. The independent `stask` workspace keeps its own lint policy.
- Use `just clippy` in place of `just lint` for Rama. It checks the workspace with all targets and features, the interpreter and native relay harnesses, and the separate fuzz crate.
- Carry upstream README changes into `docs/fragments/README.md/`. Run `just gen-md` and review the generated files before committing.
- For an authorized release, use `cargo publish -p <crate> --registry cargo-upgrade`. Bare `just publish` selects the whole workspace and leaves the registry unspecified. Publish each Rama dependency before its consumers, including versioned development dependencies. Keep private test fixtures path-only.
