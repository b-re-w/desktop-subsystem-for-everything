#!/usr/bin/env bash
# Starts DSL's kernel in an ordinary app on a running Android, and checks that it was one:
#
#   android-first-start.sh <apk> <log>
#
# The app is installed and opened as a user's is. Nothing here is run by adb's own shell, which is no app and has other
# rights. What the app says is in Android's log under the tag DSL.
set -euo pipefail

apk="${1:?usage: android-first-start.sh <apk> <log>}" log="${2:?usage: android-first-start.sh <apk> <log>}"
package=org.thisisthepy.dsl

adb uninstall "$package" > /dev/null 2>&1 || true
adb install --no-streaming "$apk"
if adb shell dumpsys package "$package" | grep -E '^ *(pkgF|f)lags=.*DEBUGGABLE'; then
    echo "::error::the app is a debuggable one, which Android gives more"
    exit 1
fi
adb logcat -c
adb shell am start -W -n "$package/.StartActivity"
# The log is read until the line that is the kernel's last, or for five minutes.
timeout 300 adb logcat -v raw -s DSL:I | sed -u '/^the kernel.s process \(ended with\|could not be run\)/q' | tee "$log" || true

failed=0
holds() {
    if grep -qE "$1" "$log"; then echo "ok    $2"; else echo "::error::$2: not so"; failed=1; fi
}
holds "^the app: u:r:untrusted_app:.*Seccomp: 2" "the app is an ordinary one"
holds "^the kernel's process: u:r:untrusted_app:.*Seccomp: 2" "the kernel's process is a program of that app"
holds "Linux version .*dsx@" "the guest's kernel runs"
holds "Run /init as init process" "the kernel came up"
holds "hosted: ended with every file system written" "the guest's first program ran and powered off"
holds "^the kernel's process ended with 0$" "the kernel's process ended well"
if [ "$failed" = 1 ]; then
    echo "--- what Android said"
    adb logcat -d -v brief '*:W' | grep -iE "avc:|dsl|phantom|libc|DEBUG" | tail -60 || true
fi
exit "$failed"
