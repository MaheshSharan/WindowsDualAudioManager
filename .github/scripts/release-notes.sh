#!/usr/bin/env bash
# Prints the notes for a tag: its CHANGELOG.md section if there is one, otherwise
# Fixed / Added / Changed lists made from the commits since the previous tag.
# usage: release-notes.sh <tag>
set -euo pipefail

tag=$1
version=${tag#v}

written=$(awk -v v="$version" '
  { sub(/\r$/, "") }
  $0 == "## " v { found = 1; next }
  /^## /        { found = 0 }
  found
' CHANGELOG.md)
if [[ -n ${written//[[:space:]]/} ]]; then
  printf '%s\n' "$written"
  exit 0
fi

previous=$(git describe --tags --abbrev=0 "$tag^" 2>/dev/null || true)
pattern='^([a-z]+)(\([^)]*\))?(!?): (.+)$'
fixed='' added='' changed=''

for commit in $(git rev-list --reverse --no-merges "${previous:+$previous..}$tag"); do
  [[ $(git log -1 --format=%s "$commit") =~ $pattern ]] || continue
  type=${BASH_REMATCH[1]} breaking=${BASH_REMATCH[3]} text=${BASH_REMATCH[4]}
  body=$(git log -1 --format=%b "$commit" | { grep -vE '^(Refs|Closes|Fixes) #' || true; } |
    tr '\r\n' '  ' | sed -E 's/ +/ /g; s/ $//')
  line="- **${text^}.**${body:+ $body}"$'\n'
  case "$type$breaking" in
    *'!' | perf | refactor) changed+=$line ;;
    feat) added+=$line ;;
    fix) fixed+=$line ;;
  esac
done

if [[ -z $fixed$added$changed ]]; then
  echo "no changes to describe for $tag" >&2
  exit 1
fi
[[ -z $fixed ]] || printf '### Fixed\n%s\n' "$fixed"
[[ -z $added ]] || printf '### Added\n%s\n' "$added"
[[ -z $changed ]] || printf '### Changed\n%s\n' "$changed"
