#!/bin/zsh
# Publishes the version in Cargo.toml as a GitHub release that Ledge installs by itself.  ./release.sh
# Its notes are that version's part of CHANGELOG.md. The signing key is in the Keychain as "Ledge update key".
set -e -o pipefail
cd "${0:A:h}"
V=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1) repo=Goodmancov2/Ledge
[[ -z $(git status --porcelain) ]] || { echo "Commit your changes first."; exit 1 }
git fetch -q && [[ $(git rev-parse HEAD) == $(git rev-parse origin/main) ]] || { echo "Push main first."; exit 1 }
work=$(mktemp -d)
awk -v v="## $V" '$0==v{f=1;next}/^## /{f=0}f' CHANGELOG.md > $work/notes.md
[[ -n $(tr -d '[:space:]' < $work/notes.md) ]] || { echo "CHANGELOG.md says nothing about $V."; exit 1 }
cargo test -q
./bundle.sh
# No folder or user names from this Mac.
if strings dist/Ledge.app/Contents/MacOS/ledge | grep -qF -e "$HOME" -e "$USER"; then echo "Names from this Mac are in the app. Not published."; exit 1; fi
python3 - $V dist/ledge_v$V.zip $work/notes.md dist/update.json <<'PY'
import hashlib, json, sys
v, zip, notes, out = sys.argv[1:]
d = open(zip, "rb").read()
json.dump(dict(version=v, size=len(d), sha256=hashlib.sha256(d).hexdigest(), notes=open(notes).read().strip()), open(out, "w"), ensure_ascii=False)
PY
security find-generic-password -s "Ledge update key" -w | cargo run -q --example sign "ledge update" dist/update.json
python3 -c 'import json; json.dump({"sig": open("dist/update.json.sig").read(), "body": open("dist/update.json").read()}, open("dist/latest.json", "w"), ensure_ascii=False)'
# Versions before 0.6.0 read update.json and its .sig; later ones read latest.json.
gh release create v$V dist/Ledge.dmg dist/ledge_v$V.zip dist/latest.json dist/update.json dist/update.json.sig -R $repo --target main --title "Ledge $V" --notes-file $work/notes.md
