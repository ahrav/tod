#!/bin/sh
set -eu
umask 077
mkdir -m 700 "$1"
cd "$1"
leaf() {
    openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -days 1 -subj "/CN=$2" -addext 'basicConstraints=critical,CA:FALSE' -addext "extendedKeyUsage=$3" -addext 'subjectAltName=DNS:localhost,IP:127.0.0.1' -keyout "$1.key" -out "$1.pem"
}
leaf server localhost serverAuth
leaf front scratch-front clientAuth
response() {
    jq -n --arg name "$1" --arg type "$2" --rawfile v "$3" '{Parameter:{Name:$name,Type:$type,Value:$v,Version:1}}' > "$1.json"
}
response scratch-key SecureString server.key
response scratch-chain String server.pem
response scratch-front String front.pem
