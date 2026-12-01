#!/usr/bin/env bash
# Compile-check the Android app on GitHub Actions (no release) and print Kotlin errors.
# usage: scripts/android-check.sh [branch]
set -u
ref=${1:-$(git rev-parse --abbrev-ref HEAD)}
gh workflow run android.yml --ref "$ref" -f release=false
sleep 8
id=$(gh run list -w android.yml -b "$ref" -L 1 --json databaseId -q '.[0].databaseId')
echo "run $id"
gh run watch "$id" --exit-status >/dev/null 2>&1
echo "result: $(gh run view "$id" --json conclusion -q .conclusion)"
gh run view "$id" --log-failed 2>/dev/null | grep -E " e: |error:|FAILED|What went wrong" -A1 \
  | sed 's#.*/android/app/src/main/java/dev/bramble/app/##' | head -80
