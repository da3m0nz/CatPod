#!/bin/bash
# Prints a CatPod release's notes inside the shared release template.
#   tools/catpod_release_body.sh v1.0.0
# (The shared tools/release_notes.sh only applies the template from v1.4.5 on,
# for YoRHa FM's history; CatPod uses it from its first release.)
set -euo pipefail
cd "$(dirname "$0")/.."
tag="${1:?tag, for example v1.0.0}"
notes="docs/releases/$tag.md"
[ -f "$notes" ] || { echo "Missing $notes: write this version's notes there first." >&2; exit 1; }
rows='| Windows 10 and 11 (64-bit) | [`CatPod-Windows-Setup.exe`](https://github.com/da3m0nz/CatPod/releases/download/'"$tag"'/CatPod-Windows-Setup.exe) |'
sed -e "s#{{DOWNLOAD_ROWS}}#$rows#" -e "s#{{REPO_URL}}#https://github.com/da3m0nz/CatPod#g" -e "s#{{NAME}}#CatPod#g" .github/RELEASE_TEMPLATE.md |
  awk -v f="$notes" '/<!-- Edit before publishing. -->/{while((getline l<f)>0)if(!(n++==0&&l~/^## /))print l;next}1' |
  python3 tools/rtl.py -
