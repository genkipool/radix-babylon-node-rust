#!/usr/bin/env bash
# Builds the files of a release of radixd, always the same ones for the same commit:
#   scripts/build/release.sh FOLDER [ARCH...]
# ARCH is x86_64 or aarch64; without it, both. It needs git and docker, and an x86_64 machine. It builds
# what is committed (HEAD), not what is only in the working folder. CACHE=FOLDER keeps the downloads
# and the compiled libraries there for the next build, as files of root; the files of a release are built
# without it.
set -euo pipefail

usage="usage: $0 FOLDER [x86_64|aarch64...]"
out=${1:?"$usage"}
shift
[ $# -gt 0 ] || set -- x86_64 aarch64
for arch; do
    case $arch in
    x86_64 | aarch64) ;;
    *) echo "not an architecture: $arch" >&2; exit 64 ;;
    esac
done

# Ubuntu 22.04, so that the program needs glibc 2.35 at most. By digest, never by name alone.
image=ubuntu:22.04@sha256:f8094bc50f643efc04935a4bc01e4050c7e117cfaefc6653c8215aa876f7762f

mkdir -p "$out"
out=$(cd "$out" && pwd)
cache=()
if [ -n "${CACHE:-}" ]; then
    mkdir -p "$CACHE"
    cache=(-v "$(cd "$CACHE" && pwd):/cache")
fi
# If this build fails, no file of an earlier one is left.
for arch; do rm -f "$out/radixd-$arch"; done

cd "$(dirname "${BASH_SOURCE[0]}")/../.."
commit=$(git rev-parse HEAD)
source=$(mktemp -d)
made=
client=
container=radixd-release-$$
# The client goes first: while it still downloads the image there is no container to remove, and it would
# start one later.
clean() {
    # From here on, neither another Ctrl-C nor closing the terminal stops the cleaning; `setsid` keeps
    # them from docker too.
    trap '' HUP INT QUIT TERM
    if [ -n "$client" ]; then
        kill -KILL "$client" 2>/dev/null || true
        wait "$client" 2>/dev/null || true
        # Docker may still be creating the container that the client asked for.
        sleep 1
        setsid -w docker rm -f "$container" >/dev/null 2>&1 || true
    fi
    rm -rf "$source" "$made"
    trap - EXIT
}
trap clean EXIT
# Each one calls `clean` itself: if a second signal arrives before `clean` ignores them, it cleans again
# instead of leaving it half done.
trap 'clean; exit 129' HUP
trap 'clean; exit 130' INT
trap 'clean; exit 131' QUIT
trap 'clean; exit 143' TERM
git archive --format=tar --output="$source/source.tar" "$commit"
chmod -R a+rX "$source"

for arch; do
    echo "building radixd-$arch from commit $commit in $image"
    # The file goes to FOLDER only once it is finished.
    made=$(mktemp -d "$out/.part.XXXXXX")
    # In the background, because the container ignores Ctrl-C: this way it ends `wait` at once, and `clean`
    # removes the container. tar -m: with the date of the commit, cargo would take an older commit for
    # what is already in CACHE.
    docker run --rm --name "$container" --platform linux/amd64 -e ARCH="$arch" \
        -e OWNER="$(id -u):$(id -g)" -v "$source:/source:ro" -v "$made:/out" "${cache[@]}" \
        "$image" bash -c 'mkdir /work && tar -xmf /source/source.tar -C /work && exec bash /work/scripts/build/radixd.sh' &
    client=$!
    wait "$client"
    client=
    mv "$made/radixd-$arch" "$out/"
    rm -rf "$made"
    (cd "$out" && sha256sum "radixd-$arch")
done
