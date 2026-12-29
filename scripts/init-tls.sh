#!/bin/sh
set -eu
umask 077
# Refuse existing directories (including symlinks). Only mount individual files.
mkdir -m 700 .tls
openssl req -x509 -newkey rsa:3072 -nodes -days 30 -subj /CN=localhost \
  -addext 'subjectAltName=DNS:localhost,IP:127.0.0.1,IP:::1' \
  -addext 'basicConstraints=critical,CA:FALSE' \
  -keyout .tls/key.pem -out .tls/cert.pem
# The non-root container user reads the bind mounts. Host traversal remains private.
chmod 444 .tls/cert.pem .tls/key.pem
openssl x509 -in .tls/cert.pem -noout -fingerprint -sha256
