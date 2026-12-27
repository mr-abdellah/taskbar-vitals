#!/usr/bin/env bash
# Claude Code status line command: saves the plan limits for Vitals and prints nothing.
# Usage: claude-usage.sh <file to write>
IFS= read -r -d '' json
number='[[:space:]]*:[[:space:]]*([0-9.]+)'
line=
for window in five_hour seven_day; do
  used=- resets=-
  if [[ $json =~ \"$window\"[[:space:]]*:[[:space:]]*\{([^}]*)\} ]]; then
    body=${BASH_REMATCH[1]}
    [[ $body =~ \"used_percentage\"$number ]] && used=${BASH_REMATCH[1]}
    [[ $body =~ \"resets_at\"$number ]] && resets=${BASH_REMATCH[1]%%.*}
  fi
  line+="$used $resets "
done
# Before the first answer there are no limits yet: keep what is there.
[[ $line == '- - - - ' ]] || printf '%s\n' "${line% }" > "$1"
exit 0
