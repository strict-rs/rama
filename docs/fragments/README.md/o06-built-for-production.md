## Built for production

Production deployments have shaped Rama from the start. Whether a service runs
on an endpoint device, at a gateway, or on a server, we design its network stack
to bound resource use and avoid unnecessary copies on hot paths. We track
protocol performance with benchmarks such as the [QUIC benchmark suite](./rama-quic/e2e/bench/).

- **Deployment targets.** Linux, macOS, and Windows are tier 1 platforms. CI also checks Android and iOS targets. The minimum supported Rust version is `1.100.1`.
- **Dependency audits.** We use [cargo vet](https://github.com/mozilla/cargo-vet) to audit third-party dependencies.
