#!/bin/bash
set -euo pipefail

repo_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
vendor_dir="${RTC_TAILCAT_SOURCE:-$repo_dir/.tools/tailcat}"
revision=b9491c13c63925af4119aca70bd21b1691ff3d5b

if [[ ! -d "$vendor_dir/.git" ]]; then
    mkdir -p "$(dirname "$vendor_dir")"
    git clone https://github.com/tailscale/tailcat.git "$vendor_dir"
fi

git -C "$vendor_dir" fetch origin "$revision"
git -C "$vendor_dir" checkout --detach "$revision"

# The three C functions this project needs are not upstream yet: apply the pinned
# patch before building, and fail loudly if it no longer applies.
git -C "$vendor_dir" apply --check "$repo_dir/patches/0001-libtailcat-add-peer-key-remove-client-and-disconnect.patch" 2>/dev/null \
    && git -C "$vendor_dir" apply "$repo_dir/patches/0001-libtailcat-add-peer-key-remove-client-and-disconnect.patch"

actual="$(git -C "$vendor_dir" rev-parse HEAD)"
[[ "$actual" == "$revision" ]] || {
    echo "Unexpected Tailcat revision: $actual" >&2
    exit 1
}

target="${1:-linux}"
output_dir="${2:-$repo_dir/dist/remote}"

mkdir -p "$output_dir"
output_dir="$(cd "$output_dir" && pwd)"

goos=linux
case "$target" in
    linux)
        arch="$(go env GOARCH)"
        ;;
    linux-amd64)
        arch=amd64
        ;;
    linux-arm64)
        arch=arm64
        ;;
    arm64-v8a | x86_64)
        # Android ABIs: bionic needs the NDK's clang, and 16 KB pages are required.
        sdk_dir="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}"
        ndk_dir="${ANDROID_NDK_HOME:-$sdk_dir/ndk/28.2.13676358}"
        goos=android
        if [[ "$target" == arm64-v8a ]]; then
            arch=arm64
            compiler=aarch64-linux-android26-clang
        else
            arch=amd64
            compiler=x86_64-linux-android26-clang
        fi
        export CC="$ndk_dir/toolchains/llvm/prebuilt/linux-x86_64/bin/$compiler"
        [[ -x "$CC" ]] || { echo "Android NDK clang not found: $CC" >&2; exit 1; }
        export CGO_LDFLAGS='-Wl,-z,max-page-size=16384'
        ;;
    *)
        echo 'Use linux | linux-amd64 | linux-arm64 | arm64-v8a | x86_64' >&2
        exit 1
        ;;
esac

tags="$(tr -d '\n' < "$vendor_dir/build-tags.txt")"

export GOOS="$goos"
export GOARCH="$arch"
export CGO_ENABLED=1
export GOMAXPROCS=2

if [[ "$goos" == linux && "$arch" != "$(go env GOARCH)" ]]; then
    : "${CC:?Set CC to the target Linux C compiler for cross-compilation}"
    export CC
fi

(
    cd "$vendor_dir"

    if [[ "$goos" == linux && "$arch" == "$(GOOS=linux go env GOARCH)" ]]; then
        go test -p 2 ./cmd/libtailcat/...
    fi

    go build \
        -p 2 \
        -tags "$tags" \
        -buildmode=c-shared \
        -ldflags='-s -w' \
        -o "$output_dir/libtailcat.so" \
        ./cmd/libtailcat
)

cp "$vendor_dir/LICENSE" "$output_dir/TAILCAT-LICENSE"

echo "Built $output_dir/libtailcat.so ($arch)"
