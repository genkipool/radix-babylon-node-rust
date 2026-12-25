#!/usr/bin/env bash
# Release build of radixd inside Ubuntu 22.04, so the binary needs glibc 2.35 at most and runs on
# Ubuntu 22.04+ and Debian 12+. ARCH=aarch64 cross-builds for ARM (Raspberry Pi 4/5 with a
# 64-bit system, ARM servers) and checks the result under qemu-user: a few commands and the
# library's tests.
#
# From the repository root:
#   docker run --rm -e ARCH=aarch64 -v "$PWD":/src:ro -v radixd-build:/cache \
#     -v "$PWD/target/dist":/out ubuntu:22.04 bash /src/scripts/build/radixd.sh
set -euo pipefail
ARCH=${ARCH:-x86_64}
export DEBIAN_FRONTEND=noninteractive
# clang and libclang: the bindings of RocksDB, the index's store, are made at build time.
packages=(build-essential curl ca-certificates pkg-config clang libclang-dev)
case "$ARCH" in
x86_64) target=x86_64-unknown-linux-gnu ;;
aarch64)
    target=aarch64-unknown-linux-gnu
    packages+=(gcc-aarch64-linux-gnu g++-aarch64-linux-gnu libc6-dev-arm64-cross qemu-user)
    export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc
    # Not `-L`: it answers paths of the machine, `/` among them, from the folder it is given. The
    # loader goes where the programs look for it instead.
    export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUNNER="qemu-aarch64 -E LD_LIBRARY_PATH=/usr/aarch64-linux-gnu/lib"
    ;;
*) echo "ARCH must be x86_64 or aarch64" >&2; exit 64 ;;
esac
apt-get update -qq
apt-get install -y -qq --no-install-recommends "${packages[@]}" >/dev/null
if [ "$ARCH" = aarch64 ]; then
    ln -sf /usr/aarch64-linux-gnu/lib/ld-linux-aarch64.so.1 /lib/ld-linux-aarch64.so.1
fi
export RUSTUP_HOME=/cache/rustup CARGO_HOME=/cache/cargo PATH=/cache/cargo/bin:$PATH
command -v rustup >/dev/null || {
    curl --proto =https --tlsv1.2 -sSf https://sh.rustup.rs -o /tmp/rustup.sh
    sh /tmp/rustup.sh -y --no-modify-path --default-toolchain none --profile minimal >/dev/null
}
cp -r /src /work && cd /work && rm -rf target
rustup target add "$target" >/dev/null 2>&1
export CARGO_TARGET_DIR=/cache/target
cargo build --release --target "$target" -p radix-babylon-node-rust
out=/out/radixd-$ARCH
cp "$CARGO_TARGET_DIR/$target/release/radixd" "$out"
sha256sum "$out"
if [ "$ARCH" = aarch64 ]; then
    run="$CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUNNER"
    $run "$out" version
    printf 'schema_version = 1\nnetwork = "stokenet"\nnode_type = "full"\n' >/tmp/r.toml
    $run "$out" config check /tmp/r.toml >/dev/null
    # The tests that start another copy of themselves start it the same way.
    TEST_RUNNER=$run cargo test --release --target "$target" -p radix-babylon-node-rust --lib
fi
