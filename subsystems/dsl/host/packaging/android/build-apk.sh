#!/usr/bin/env bash
# Makes the app that starts DSL's kernel on Android:
#
#   build-apk.sh <apk> <x86_64|arm64> <kernel's program> <guest process's program> <vmlinux> <first files>
#
# It takes the Android SDK in $ANDROID_HOME (a platform and the build tools, the newest it has) and a JDK. The app is
# signed with the key in $DSL_KEYSTORE, whose password is in $DSL_KEYSTORE_PASSWORD. Without one it is not signed, and
# no device takes it.
set -euo pipefail

usage="usage: build-apk.sh <apk> <x86_64|arm64> <dsl-kernel> <dsl-process> <vmlinux> <first files>"
apk="$(realpath -m "${1:?$usage}")"
case "${2:?$usage}" in
    x86_64) abi=x86_64 ;;
    arm64) abi=arm64-v8a ;;
    *) echo "$usage" >&2; exit 2 ;;
esac
kernel="$(realpath "${3:?$usage}")" process="$(realpath "${4:?$usage}")"
image="$(realpath "${5:?$usage}")" files="$(realpath "${6:?$usage}")"
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
sdk="${ANDROID_HOME:?the Android SDK is not said}"

newest() { find "$1" -mindepth 1 -maxdepth 1 -name "$2" | sort -V | tail -1; }
# A platform with a letter or a part in its name is a preview or an extension of another.
platform="$(find "$sdk/platforms" -mindepth 1 -maxdepth 1 -regex '.*/android-[0-9.]+' | sort -V | tail -1)"
tools="$(newest "$sdk/build-tools" '[0-9]*')"
[[ -n "$platform" && -n "$tools" ]] || { echo "the SDK has no platform or no build tools" >&2; exit 1; }
target="${platform##*-}" target="${target%%.*}"

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/classes" "$work/app/lib/$abi" "$work/app/assets"
cp "$kernel" "$work/app/lib/$abi/libdsl-kernel.so"
cp "$process" "$work/app/lib/$abi/libdsl-process.so"
cp "$image" "$work/app/lib/$abi/libdsl-vmlinux.so"
cp "$files" "$work/app/assets/dsl-first-files.cpio"

javac -nowarn -source 17 -target 17 -classpath "$platform/android.jar" -d "$work/classes" "$here/StartActivity.java"
"$tools/d8" --release --min-api 34 --lib "$platform/android.jar" --output "$work/app" \
    "$work"/classes/org/thisisthepy/dsl/*.class
"$tools/aapt2" link -o "$work/unaligned.apk" -I "$platform/android.jar" --manifest "$here/AndroidManifest.xml" \
    --min-sdk-version 34 --target-sdk-version "$target"
(cd "$work/app" && zip -q -r "$work/unaligned.apk" classes.dex lib assets)
mkdir -p "$(dirname "$apk")"
"$tools/zipalign" -f 4 "$work/unaligned.apk" "$apk"
if [[ -n "${DSL_KEYSTORE:-}" ]]; then
    "$tools/apksigner" sign --ks "$DSL_KEYSTORE" --ks-pass env:DSL_KEYSTORE_PASSWORD "$apk"
fi
echo "$apk: for Android 14 and later, made for API $target"
