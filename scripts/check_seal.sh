#!/usr/bin/env bash
# Verify a release trace-vault binary exposes non-empty undefined/dynamic
# symbols and imports zero network symbols.
# Uses `nm -u` on macOS Mach-O and `nm -Du` (with `readelf --dyn-syms` fallback)
# on Linux ELF because `-Wl,-s` strips `.symtab` on ELF, turning plain `nm -u`
# into a silent no-op.
set -euo pipefail

BIN="${1:?usage: check_seal.sh <binary>}"
if [[ ! -f "${BIN}" ]]; then
  echo "ERROR: binary not found: ${BIN}" >&2
  exit 1
fi

OS="$(uname -s)"
syms=""
if [[ "${OS}" == "Darwin" ]]; then
  syms="$(nm -u "${BIN}")"
elif [[ "${OS}" == "Linux" ]]; then
  if command -v nm >/dev/null 2>&1; then
    syms="$(nm -Du "${BIN}" 2>/dev/null || true)"
  fi
  if [[ -z "${syms//[[:space:]]/}" ]] && command -v readelf >/dev/null 2>&1; then
    syms="$(readelf --dyn-syms --wide "${BIN}" | awk '$7 == "UND" && $8 != "" { print $8 }')"
  fi
else
  echo "ERROR: unsupported OS for seal check: ${OS}" >&2
  exit 1
fi

if [[ -z "${syms//[[:space:]]/}" ]]; then
  echo "ERROR: symbol listing is empty for ${BIN} on ${OS} (refusing silent no-op seal check)" >&2
  exit 1
fi

# Match Mach-O leading-underscore names (_socket) and ELF names (U socket / socket@GLIBC_...).
sym_regex='(^|[[:space:]])_?(socket|connect|bind|listen|accept|accept4|getaddrinfo|getnameinfo|sendto|recvfrom)([@[:space:]]|$)'
if matches="$(printf '%s\n' "${syms}" | grep -E "${sym_regex}")"; then
  echo "ERROR: unexpected network symbols in ${BIN}:" >&2
  echo "${matches}" >&2
  exit 1
fi

bytes="$(wc -c < "${BIN}" | tr -d ' ')"
count="$(printf '%s\n' "${syms}" | grep -c '[^[:space:]]' || true)"
echo "Binary seal OK (${bytes} bytes, ${count} undefined symbols inspected, zero network symbols)"
