#!/usr/bin/env bash
# The part of release.sh that runs inside the container, in Ubuntu 22.04, so the program runs on
# Ubuntu 22.04+ and Debian 12+. Everything that can change the result is fixed here: the packages by the
# date of the archive, rustup by its checksum, the libraries by Cargo.lock, Rust by its version in
# rust-toolchain.toml (rustup checks it against the server of Rust), and the folders, because their
# names end up in the program. aarch64 is for ARM of 64 bits: it is cross-built, and checked under qemu-user
# with a few commands and the tests of the library.
set -euo pipefail
umask 022
export DEBIAN_FRONTEND=noninteractive LC_ALL=C.UTF-8 TZ=UTC SOURCE_DATE_EPOCH=315532800

packages_date=20261227T000000Z
rustup=1.29.0
rustup_sha256=4acc9acc76d5079515b46346a485974457b5a79893cfb01112423c89aeb5aa10

die() {
    echo "$ARCH: $*" >&2
    exit 1
}

packages() {
    echo "deb https://snapshot.ubuntu.com/ubuntu/$packages_date jammy main universe
deb https://snapshot.ubuntu.com/ubuntu/$packages_date jammy-updates main universe
deb https://snapshot.ubuntu.com/ubuntu/$packages_date jammy-security main universe" >/etc/apt/sources.list
    # The image has no certificates to check the server with, so they are the first thing to install.
    # What is installed is checked all the same: apt accepts only what Ubuntu has signed. But who
    # answers in place of the server can leave a list out, so they are asked for again with the
    # certificates. Without Error-Mode, a list that is missing is only a warning.
    local options=(-o Acquire::Retries=5 -o APT::Update::Error-Mode=any)
    local unchecked=("${options[@]}" -o Acquire::https::Verify-Peer=false)
    apt-get "${unchecked[@]}" update -qq
    apt-get "${unchecked[@]}" install -y -qq --no-install-recommends ca-certificates >/dev/null
    apt-get "${options[@]}" update -qq
    apt-get "${options[@]}" install -y -qq --no-install-recommends "$@" >/dev/null
}

rust() {
    export RUSTUP_HOME=/cache/rustup CARGO_HOME=/cache/cargo PATH=/cache/cargo/bin:$PATH
    if ! command -v rustup >/dev/null; then
        curl --proto =https --tlsv1.2 -sSf --retry 5 -o /tmp/rustup-init \
            "https://static.rust-lang.org/rustup/archive/$rustup/x86_64-unknown-linux-gnu/rustup-init"
        echo "$rustup_sha256  /tmp/rustup-init" | sha256sum --check --quiet
        chmod +x /tmp/rustup-init
        # Without the variable it warns about a settings file that it has just written itself.
        RUSTUP_INIT_SKIP_EXISTENCE_CHECKS=yes /tmp/rustup-init -y -q --no-modify-path --profile minimal --default-toolchain none >/dev/null
    fi
    RUSTUP_TOOLCHAIN=$(sed -n 's/^channel = "\(.*\)"/\1/p' rust-toolchain.toml)
    export RUSTUP_TOOLCHAIN
    rustup -q toolchain install "$RUSTUP_TOOLCHAIN" --profile minimal --target "$target" >/dev/null
    rustc --version
}

# Only what every system has: something else would be found here, where the tools are installed, and
# not on the machine of the node.
check() {
    local program=$1 name newest
    objdump -p "$program" | sed -n 's/^ *NEEDED *//p' >/tmp/needed
    while read -r name; do
        case $name in
        libstdc++.so.6 | libgcc_s.so.1 | libm.so.6 | libc.so.6 | ld-linux-*) ;;
        *) die "radixd needs $name, which a clean system may not have" ;;
        esac
    done </tmp/needed
    newest=$(objdump -T "$program" | sed -n 's/.*\(GLIBC_[0-9.]*\).*/\1/p' | sort -Vu | tail -n 1)
    [ -n "$newest" ] || die "radixd uses no function of glibc"
    [ "$(printf '%s\n' "$newest" GLIBC_2.35 | sort -V | tail -n 1)" = GLIBC_2.35 ] ||
        die "radixd needs $newest, newer than the one of Ubuntu 22.04"
    echo "newest glibc symbol: $newest"
    # Unquoted: without an emulator there is nothing to put before the program.
    $run "$program" version
    printf 'schema_version = 1\nnetwork = "stokenet"\nnode_type = "full"\n' >/tmp/r.toml
    $run "$program" config check /tmp/r.toml >/dev/null
}

cd /work
target=$ARCH-unknown-linux-gnu run=
# clang and libclang: the bindings of RocksDB, the index's store, are made at build time.
needed=(build-essential curl pkg-config clang libclang-dev)
if [ "$ARCH" = aarch64 ]; then
    needed+=(gcc-aarch64-linux-gnu g++-aarch64-linux-gnu libc6-dev-arm64-cross qemu-user)
    export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc
    # Not `-L`: it answers paths of the machine, `/` among them, from the folder it is given. The
    # loader goes where the programs look for it instead.
    run="qemu-aarch64 -E LD_LIBRARY_PATH=/usr/aarch64-linux-gnu/lib"
    export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUNNER=$run
fi
packages "${needed[@]}"
if [ "$ARCH" = aarch64 ]; then
    ln -sf /usr/aarch64-linux-gnu/lib/ld-linux-aarch64.so.1 /lib/ld-linux-aarch64.so.1
fi
rust
export CARGO_TARGET_DIR=/cache/target
cargo build --release --locked --target "$target" -p radix-babylon-node-rust
program=$CARGO_TARGET_DIR/$target/release/radixd
check "$program"
if [ "$ARCH" = aarch64 ]; then
    # The tests that start another copy of themselves start it the same way.
    TEST_RUNNER=$run cargo test --release --locked --target "$target" -p radix-babylon-node-rust --lib
fi
install -m 755 -o "${OWNER%:*}" -g "${OWNER#*:}" "$program" "/out/radixd-$ARCH"
