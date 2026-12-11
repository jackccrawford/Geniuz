#!/bin/bash
# Runs pieces of install.sh against scratch folders, with stand-ins for curl, sudo and
# the package tools, so nothing is downloaded or installed and no home is touched:
#   desktop/scripts/test-install-script.sh
# install.sh as a whole is never run here: it installs into a real home.
set -euo pipefail
cd "$(dirname "$0")/../.."
SCRIPT="$PWD/install.sh"
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
failed=0
check() { if [ "$1" = 0 ]; then echo "ok   $2"; else echo "FAIL $2"; failed=$((failed + 1)); fi; }
is() { [ "$1" = "$2" ] && echo 0 || { echo "       got:  [$1]" >&2; echo "       want: [$2]" >&2; echo 1; }; }
has() { case "$1" in *"$2"*) echo 0 ;; *) echo "       [$2] not in: $1" >&2; echo 1 ;; esac; }
hasnt() { case "$1" in *"$2"*) echo "       [$2] in: $1" >&2; echo 1 ;; *) echo 0 ;; esac; }
# The lines of install.sh from the first one that starts with $1 to the next one that is $2.
piece() { A="$1" B="$2" awk 'on { print; if ($0 == ENVIRON["B"]) exit } !on && index($0, ENVIRON["A"]) == 1 { on = 1; print }' "$SCRIPT"; }
# A stand-in program in $T/stub that prints its name and arguments, then exits $2.
stub() { mkdir -p "$T/stub"; printf '#!/bin/sh\necho "%s $*" >> "%s/calls"\n%s\nexit %s\n' "$1" "$T" "${3:-}" "$2" > "$T/stub/$1"; chmod +x "$T/stub/$1"; }
SHELLS="/bin/sh"; [ -x /bin/dash ] && SHELLS="$SHELLS /bin/dash"

# 1. The launchers it writes put their own lib folder first and never leave an empty
#    entry, which the loader would read as the current folder.
mkdir -p "$T/text"
awk '/<<.WRAPPER.$/ { n++; on = 1; next } on && $0 == "WRAPPER" { on = 0; next } on { print > (dir "/wrapper" n) }' dir="$T/text" "$SCRIPT"
for w in "$T"/text/wrapper*; do
  var=$(sed -n 's/^export \([A-Z_]*\)=.*/\1/p' "$w")
  bin=$(sed -n 's|^exec "${DIR}/\(.*\)" "$@"$|\1|p' "$w")
  check "$( [ -n "$var" ] && [ -n "$bin" ] && echo 0 || echo 1)" "$(basename "$w"): sets a library path and runs the program behind it ($var, $bin)"
  d="$T/$(basename "$w")/bin"; mkdir -p "$d"
  # The variable is set inside the launcher, and the program behind it is replaced by
  # printing the variable: on a Mac, a DYLD_ variable never reaches a script run
  # through the system's own shell.
  launch() {
    { sed -n 1p "$w"; echo "$1"; sed -e 1d -e "s|^exec .*|printf '%s\\\\n' \"\${$var-unset}\"|" "$w"; } > "$d/launcher"
    "$sh" "$d/launcher"
  }
  for sh in $SHELLS; do
    lib="$d/../lib"
    check "$(is "$(launch "unset $var")" "$lib")" "$(basename "$w") ($sh): $var unset gives only its own lib folder"
    check "$(is "$(launch "$var=; export $var")" "$lib")" "$(basename "$w") ($sh): $var empty gives only its own lib folder"
    check "$(is "$(launch "$var=/opt/a:/opt/b; export $var")" "$lib:/opt/a:/opt/b")" "$(basename "$w") ($sh): $var set is kept after its own lib folder"
  done
done

# 2. On a Mac the script points to the app, and names only menu items the app has.
MAC=$(piece 'if [ "$os" = "darwin" ] && ! curl' 'fi')
check "$(hasnt "$MAC" "Copy Install Command")" "Mac: no menu item the app doesn't have"
grep -q '"Install the geniuz command for Terminal"' desktop/Geniuz/GeniuzMenu.swift
check "$(has "$MAC" "Install the geniuz command for Terminal")" "Mac: names the menu row the app shows"
# The processor is asked through sysctl: a shell under Rosetta reports x86_64.
for m in "arm64 0" "amd64 1" "amd64 0"; do
  set -- $m
  rm -rf "$T/stub"; stub curl 22; stub sysctl 0 "echo $2"
  out=$(PATH="$T/stub:$PATH" REPO=r URL=u os=darwin arch=$1 /bin/sh -c "$MAC" 2>&1) && code=0 || code=$?
  check "$(is "$code" 1)" "Mac $1, Apple silicon $2: exits 1, nothing installed"
  if [ "$1" = arm64 ] || [ "$2" = 1 ]; then
    check "$(has "$out" "Geniuz.dmg")" "Mac $1, Apple silicon $2: points to the app"
  else
    check "$(hasnt "$out" "Geniuz.dmg")" "Intel Mac: doesn't point to an app that needs Apple silicon"
    check "$(has "$out" "Apple silicon")" "Intel Mac: says the app needs Apple silicon"
  fi
done

# 3. The dashboard package is one the release has: no rpm is built.
PICK=$(piece '    if command -v dpkg' '    fi')
for tools in "dpkg apt-get" "rpm dnf" "rpm yum" "zypper" ""; do
  rm -rf "$T/stub"; mkdir -p "$T/stub"; for t in $tools; do stub "$t" 0; done
  want=appimage; [ "$tools" = "dpkg apt-get" ] && want=deb
  got=$(PATH="$T/stub" DEB_URL=d RPM_URL=r APPIMAGE_URL=a /bin/sh -c "$PICK"'
printf %s "$PKG_FMT"')
  check "$(is "$got" "$want")" "dashboard with [${tools}]: $want"
done

# 4. A failed download says what failed: a package the release doesn't have, or the download.
FETCH=$(piece '    DASH_TMP=$(mktemp -d)' '    fi')
for m in "404 22" "503 22" "000 6"; do
  set -- $m
  rm -rf "$T/stub"; stub curl "$2" "printf $1"; stub sudo 99 'echo "sudo must not run here" >&2'
  out=$(PATH="$T/stub:$PATH" PKG_URL=https://x/Geniuz_5.2.0_amd64.deb PKG_FMT=deb LATEST=v5.2.0 REPO=r /bin/sh -c "set -e
$FETCH"'
echo "reason: $DASHBOARD_SKIPPED_REASON"' 2>&1)
  case $1 in
    404) check "$(has "$out" "reason: no deb package attached to v5.2.0")" "download, HTTP 404: the package isn't on the release" ;;
    503) check "$(has "$out" "reason: download failed (HTTP 503)")" "download, HTTP 503: says the download failed, and how" ;;
    *) check "$(has "$out" "reason: download failed (curl exit 6)")" "download, no network: says the download failed, and how" ;;
  esac
  [ "$1" = 404 ] || check "$(hasnt "$out" "not published")" "download, $1: not called unpublished"
  [ "$1" = 404 ] || check "$(hasnt "$out" "attached")" "download, $1: not called missing from the release"
  check "$(hasnt "$out" "sudo must not run")" "download, $1: nothing installed"
done

# 5. Installing the .deb shows what apt adds, and doesn't repair other packages unseen.
DEB=$(piece '        deb)' '          ;;' | sed '1d;$d')
rm -rf "$T/stub" "$T/calls"
stub sudo 0 '"$@"; exit $?'
stub dpkg 1 'echo "dpkg: dependency problems" >&2'
stub apt-get 0 'echo "The following NEW packages will be installed: libwebkit2gtk-4.1-0"'
out=$(PATH="$T/stub:$PATH" DASH_FILE="$T/Geniuz_5.2.0_amd64.deb" /bin/sh -c "set -e
$DEB"'
echo "installed: $DASHBOARD_INSTALLED reason: $DASHBOARD_SKIPPED_REASON"' 2>&1)
check "$(has "$out" "NEW packages will be installed: libwebkit2gtk-4.1-0")" "deb: what apt installs is shown"
check "$(has "$out" "installed: 1 reason: ")" "deb: installed"
check "$(hasnt "$(cat "$T/calls")" "install -f")" "deb: no unseen 'apt-get install -f'"
rm -f "$T/calls"; stub apt-get 100 'echo "E: Unable to correct problems" >&2'
out=$(PATH="$T/stub:$PATH" DASH_FILE="$T/Geniuz_5.2.0_amd64.deb" /bin/sh -c "set -e
$DEB"'
echo "installed: $DASHBOARD_INSTALLED reason: $DASHBOARD_SKIPPED_REASON"' 2>&1)
check "$(has "$out" "E: Unable to correct problems")" "deb, apt fails: apt's reason is shown"
check "$(has "$out" "installed:  reason: apt-get install failed")" "deb, apt fails: not installed, and the reason given"

# 6. The whole script parses in the shells it may be piped into.
for sh in sh bash $( [ -x /bin/dash ] && echo dash ); do
  "$sh" -n "$SCRIPT"; check $? "install.sh parses in $sh"
done

echo
[ "$failed" = 0 ] && echo "all passed" || { echo "$failed failed"; exit 1; }
