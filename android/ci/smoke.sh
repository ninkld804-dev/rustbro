#!/usr/bin/env bash
# Emulator smoke test for the APK: opens real pages, fails if the Lite engine did not render them,
# and reports app memory (PSS) as GitHub annotations. Usage: smoke.sh <apk> <out-dir>
set -euo pipefail
export LC_ALL=C.UTF-8
apk=$1 out=$2 pkg=dev.ferro.browser
mkdir -p "$out"

note() { echo "::notice title=$1::$2"; }
fail() { echo "::error title=$1::$2"; crashlog; exit 1; }
crashlog() {
  local c; c=$(adb logcat -d -b crash 2>/dev/null | head -20 | tr '\n' '|' || true)
  [ -n "$c" ] && echo "::error title=crash log::${c}"
  return 0
}
ui() { adb shell uiautomator dump /sdcard/ui.xml >/dev/null 2>&1 && adb shell cat /sdcard/ui.xml; }
texts() { grep -oP 'text="\K[^"]{1,80}' "$1" | head -12 | tr '\n' '|'; }
# Waits up to ~90 s for a Perl regex in the UI dump, keeping the dump as $out/<name>.xml.
wait_for() {
  local name=$1 pattern=$2
  for _ in $(seq 1 45); do
    if ui > "$out/$name.xml" 2>/dev/null && grep -qP -- "$pattern" "$out/$name.xml"; then
      adb exec-out screencap -p > "$out/$name.png"
      return 0
    fi
    sleep 2
  done
  fail "$name" "never saw /$pattern/; screen: $(texts "$out/$name.xml")"
}
app_pss() { adb shell dumpsys meminfo "${1:-$pkg}" | awk '/TOTAL PSS:/ {print $3; exit} /^ *TOTAL +[0-9]/ {print $2; exit}'; }
renderer_pss() {
  adb shell dumpsys meminfo | grep -iE 'sandboxed_process|webview' | grep -v "$pkg" | head -3 | tr -s ' ' | tr '\n' '|' || true
}
status_line() { grep -oP 'text="\KLite · [^"]*' "$out/$1.xml" | head -1; }
open_url() { adb shell am start -W -a android.intent.action.VIEW -d "'$1'" -n "$pkg/.MainActivity" >/dev/null; }

adb install -r "$apk" >/dev/null
adb logcat -c

# 1. Cold start on the Rust-rendered home page.
adb shell am start -W -n "$pkg/.MainActivity" >/dev/null
wait_for home 'text="Ferro"'
wait_for home 'app RAM'
note home "app PSS $(app_pss) KB | $(status_line home)"

# Edge to edge (forced on Android 15+): the omnibox must start below the status bar (>= 24dp).
density=$(adb shell wm density | grep -oE '[0-9]+' | tail -1)
read -r _ oy1 _ _ <<<"$(grep -oP 'class="android.widget.EditText"[^>]*bounds="\K[^"]+' "$out/home.xml" | head -1 | tr -c '0-9' ' ')"
min_y=$(( 24 * density / 160 ))
note layout "omnibox top y=${oy1}px, status bar >= ${min_y}px at ${density}dpi"
[ "${oy1:-0}" -ge "$min_y" ] || fail layout "omnibox overlaps the status bar (y=${oy1}px < ${min_y}px)"

# 2. A plain page in Lite (example.com is one paragraph, no heading, as of Dec 2026).
open_url https://example.com/
wait_for example 'documentation examples'
wait_for example 'app RAM' # status is reset per page, so this is the new one
note example.com "app PSS $(app_pss) KB | $(status_line example)"

# 3. Thai Wikipedia in Lite: Thai text must come through JNI intact. Only on-screen rows are in
# the dump and the site menu comes first, so look for any Thai run rather than the heading.
open_url 'https://th.wikipedia.org/wiki/%E0%B8%9B%E0%B8%A3%E0%B8%B0%E0%B9%80%E0%B8%97%E0%B8%A8%E0%B9%84%E0%B8%97%E0%B8%A2'
wait_for thai 'text="[^"]*\p{Thai}{4}'
wait_for thai 'app RAM'
note th.wikipedia "app PSS $(app_pss) KB | $(status_line thai)"

# 4. A JS site opens Full in its own process (:full); switching back to Lite must end that process.
open_url https://www.youtube.com/
wait_for full 'text="Full"'
sleep 20
note "youtube (Full)" "Lite process $(app_pss "$pkg") KB | Full process $(app_pss "$pkg:full") KB | renderer: $(renderer_pss)"
bounds=$(grep -oP 'text="Full"[^>]*bounds="\K[^"]+' "$out/full.xml" | head -1)
read -r x1 y1 x2 y2 <<<"$(echo "$bounds" | tr -c '0-9' ' ')"
adb shell input tap $(( (x1 + x2) / 2 )) $(( (y1 + y2) / 2 ))
wait_for back-to-lite 'text="Lite"'
sleep 8
full_pid=$(adb shell pidof "$pkg:full" 2>/dev/null | tr -d '\r' || true)
note "back to Lite" "Lite process $(app_pss "$pkg") KB | Full process: ${full_pid:-gone} | renderer: $(renderer_pss)"
[ -z "$full_pid" ] || fail "back to Lite" "Full process (pid $full_pid) still alive after leaving Full"

crashlog
