#!/bin/bash
# Checks the launchers install.sh writes, and that the script parses, without downloading
# anything or touching a home:
#   desktop/scripts/test-install-script.sh
# install.sh itself is never run here: it installs into a real home.
set -euo pipefail
cd "$(dirname "$0")/../.."
SCRIPT="$PWD/install.sh"
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
failed=0
check() { if [ "$1" = 0 ]; then echo "ok   $2"; else echo "FAIL $2"; failed=$((failed + 1)); fi; }
is() { [ "$1" = "$2" ] && echo 0 || { echo "       got:  [$1]" >&2; echo "       want: [$2]" >&2; echo 1; }; }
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

# 2. The whole script parses in the shells it may be piped into.
for sh in sh bash $( [ -x /bin/dash ] && echo dash ); do
  "$sh" -n "$SCRIPT"; check $? "install.sh parses in $sh"
done

echo
[ "$failed" = 0 ] && echo "all passed" || { echo "$failed failed"; exit 1; }
