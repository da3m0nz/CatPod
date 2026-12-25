#!/bin/bash
# Prints the release notes for a tag, for GitHub Releases.
#
#   tools/release_notes.sh v1.4.6
#
# Each version's notes are in docs/releases/<tag>.md. From v1.4.5 on they go inside the
# shared YoRHa Software template (.github/RELEASE_TEMPLATE.md: download table and
# installation notice); earlier releases had other files, so their notes are used as they
# are. Persian lines get a right-to-left mark (tools/rtl.py) so GitHub shows them right
# to left.
set -euo pipefail
cd "$(dirname "$0")/.."
tag="${1:?tag, for example v1.4.6}"
notes="docs/releases/$tag.md"
[ -f "$notes" ] || { echo "Missing $notes: write this version's notes there first." >&2; exit 1; }
if [ "$(printf '%s\n' v1.4.5 "$tag" | sort -V | head -1)" = v1.4.5 ]; then
  sed "s/TAG/$tag/g" .github/RELEASE_TEMPLATE.md | awk -v f="$notes" '/<!-- Edit before publishing. -->/{while((getline l<f)>0)if(!(n++==0&&l~/^## /))print l;next}1'
else
  cat "$notes"
fi | python3 tools/rtl.py -
