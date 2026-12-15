#!/usr/bin/env bash
set -euo pipefail

# Charge automatiquement ALBERT_API_KEY depuis instance_albert.sh s'il existe
if [ -z "${ALBERT_API_KEY:-}" ] && [ -f "./instance_albert.sh" ]; then
  eval "$(grep '^export ALBERT_API_KEY=' ./instance_albert.sh | head -n 1)"
fi

if [ -z "${ALBERT_API_KEY:-}" ]; then
  echo "Erreur: ALBERT_API_KEY est absent. Définissez-le ou créez instance_albert.sh." >&2
  exit 1
fi

./target/release/saps_harvester serve "$@"
