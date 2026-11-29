#!/bin/sh
# Downloads MS MARCO passage ranking (collection, dev queries, dev small qrels), verifies SHA-256 against
# msmarco-passage.sha256, and extracts collection.tsv and queries.dev.tsv. Files go under the git-ignored
# benches/compare/data/download/msmarco-passage/. Nothing is redistributed (MANIFEST.md).
#
# The MS MARCO terms are "non-commercial research purposes only", and using the data accepts them. Read them
# (MANIFEST.md, "License") and pass --accept-msmarco-terms; the script refuses otherwise.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
dest="$here/../data/download/msmarco-passage"
base="https://msmarco.z22.web.core.windows.net/msmarcoranking"

if [ "${1:-}" != "--accept-msmarco-terms" ]; then
    echo "MS MARCO is for non-commercial research purposes only (https://microsoft.github.io/msmarco/)." >&2
    echo "Read benches/compare/datasets/MANIFEST.md, then run: $0 --accept-msmarco-terms" >&2
    exit 2
fi

mkdir -p "$dest"
cd "$dest"
for f in collection.tar.gz queries.tar.gz qrels.dev.small.tsv; do
    if [ ! -f "$f" ]; then
        echo "fetching $f"
        curl -fL --retry 3 -o "$f.part" "$base/$f"
        mv "$f.part" "$f"
    fi
done
grep -v '^#' "$here/msmarco-passage.sha256" | sha256sum -c -
[ -f collection.tsv ] || tar -xzf collection.tar.gz collection.tsv
[ -f queries.dev.tsv ] || tar -xzf queries.tar.gz queries.dev.tsv
grep -v '^#' "$here/msmarco-passage.extracted.sha256" | sha256sum -c -
echo "ok: $dest"
