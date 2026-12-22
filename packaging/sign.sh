#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-only
# Copyright (C) 2026 Mena Nabil Habib
#
# Signs all files in a folder with the release key: each gets a signature with ".asc" added to
# its name. The signatures have to fit the public key in docs/release-signing-key.asc.
#
#   RELEASE_GPG_PRIVATE_KEY=... RELEASE_GPG_PASSPHRASE=... packaging/sign.sh FOLDER
set -eu

if [ -z "${RELEASE_GPG_PRIVATE_KEY:-}" ]; then
  echo "::error::RELEASE_GPG_PRIVATE_KEY is not set; nothing is released unsigned." >&2
  exit 1
fi
public=$(cd "$(dirname "$0")/.." && pwd)/docs/release-signing-key.asc
cd "$1"
keys=$(mktemp -d)
trap 'gpgconf --homedir "$keys/a" --kill all 2> /dev/null || true; rm -rf "$keys"' EXIT
mkdir -m 700 "$keys/a" "$keys/b"

printf '%s\n' "$RELEASE_GPG_PRIVATE_KEY" | gpg --homedir "$keys/a" --batch --quiet --import
for f in *; do
  case $f in *.asc) continue ;; esac
  # Through a pipe: arguments can be seen by other programs.
  printf '%s' "${RELEASE_GPG_PASSPHRASE:-}" |
    gpg --homedir "$keys/a" --batch --yes --quiet --pinentry-mode loopback --passphrase-fd 0 \
      --armor --detach-sign --output "$f.asc" "$f"
done

# With only the key that users have.
gpg --homedir "$keys/b" --batch --quiet --import "$public"
for f in *.asc; do
  gpg --homedir "$keys/b" --batch --quiet --verify "$f" "${f%.asc}" 2> "$keys/log" || {
    cat "$keys/log" >&2
    echo "::error::the signing key does not fit docs/release-signing-key.asc" >&2
    exit 1
  }
done
echo "signed $(ls -- *.asc | wc -l) file(s)"
