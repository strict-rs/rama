#!/usr/bin/env python3
"""Reject dependency leaks between crypto provider profiles."""
from pathlib import Path
import subprocess
import re

ROOT = Path(__file__).resolve().parent.parent
AWS_LC = {"aws-lc-rs", "aws-lc-sys", "aws-lc-fips-sys"}
BORING = {"boring", "boring-sys", "rama-boring", "rama-boring-sys", "rama-tls-boring"}
OPENSSL = {"openssl", "openssl-sys", "openssl-src", "rustls-openssl"}
FORBIDDEN = AWS_LC | OPENSSL | {"ring", "rustls", "rama-tls-rustls"}


def check(arguments, subtree=None, features="boring", forbidden=FORBIDDEN, label="Boring",
          edges="normal,build,dev", required=()):
    feature_args = ["--features", features] if features else []
    result = subprocess.check_output(
        ["cargo", "tree", *arguments, "--no-default-features", *feature_args,
         "--edges", edges, "--prefix", "depth", "--format", "{p}", "--locked", "--no-dedupe"],
        cwd=ROOT, text=True,
    )
    packages = set()
    selected_depth = None
    found = subtree is None
    for line in result.splitlines():
        depth, package = re.match(r"^(\d+)(\S+)", line).groups()
        depth = int(depth)
        if selected_depth is not None and depth <= selected_depth:
            selected_depth = None
        if package == subtree:
            selected_depth = depth
            found = True
        if subtree is None or selected_depth is not None:
            packages.add(package)
    if not found:
        raise RuntimeError(f"{arguments}: missing dependency subtree {subtree}")
    unexpected = sorted(packages & forbidden)
    if unexpected:
        raise RuntimeError(f"{arguments}: {label} build includes {unexpected}")
    missing = sorted(set(required) - packages)
    if missing:
        raise RuntimeError(f"{arguments}: {label} build is missing {missing}")
    print(f"{label} isolation verified: {' '.join(arguments)}")


def check_external_provider():
    check(
        ["--manifest-path", "rama-quic/e2e/gnutls-interop/Cargo.toml"],
        features=None,
        forbidden=FORBIDDEN | BORING,
        label="External GnuTLS provider",
    )


if __name__ == "__main__":
    import argparse

    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--external-only", action="store_true")
    options = parser.parse_args()
    check_external_provider()
    if options.external_only:
        raise SystemExit(0)
    check(["--package", "rama"], features="quic,rustls-openssl",
          forbidden=AWS_LC | BORING | {"ring", "rcgen"}, label="OpenSSL consumer",
          edges="normal,build", required={"openssl", "rustls-openssl"})
    check(["--package", "rama"], features="quic,rustls-aws-lc",
          forbidden=OPENSSL | BORING | {"ring"}, label="AWS-LC consumer",
          edges="normal,build", required={"aws-lc-rs"})
    check(["--package", "rama-crypto"], features=None,
          forbidden=FORBIDDEN | BORING, label="RustCrypto primitives", edges="normal,build",
          required={"hmac", "sha2"})
    for package in ("rama-crypto", "rama-quic"):
        check(["--package", package])
    for package in ("rama", "rama-examples"):
        check(["--package", package], features="quic,boring")
    for project in ("interop-common", "interop-runner", "aioquic-interop", "quiche-interop", "http-interop"):
        check(["--manifest-path", f"rama-quic/e2e/{project}/Cargo.toml"])
    # Quinn's independent peer intentionally uses Rustls with AWS-LC. Inspect only Rama's subtree.
    check(["--manifest-path", "rama-quic/e2e/quinn-interop/Cargo.toml"], subtree="rama")
