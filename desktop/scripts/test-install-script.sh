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

# 2. The whole script parses in the shells it may be piped into.
for sh in sh bash $( [ -x /bin/dash ] && echo dash ); do
  "$sh" -n "$SCRIPT"; check $? "install.sh parses in $sh"
done

echo
[ "$failed" = 0 ] && echo "all passed" || { echo "$failed failed"; exit 1; }
