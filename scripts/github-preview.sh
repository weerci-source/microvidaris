#!/usr/bin/env bash
set -euo pipefail

fail() {
    printf '%s\n' "$*" >&2
    exit 1
}

cd -- "$(dirname -- "$0")/.."

branch=$(git symbolic-ref --quiet --short HEAD) || fail 'Переключись на ветку develop.'
[[ "$branch" == develop ]] || fail 'Сборка предварительной версии запускается из develop.'
status=$(git status --porcelain)
[[ -z "$status" ]] || fail 'Сохрани изменения исходников коммитом перед сборкой.'

remote=$(git remote get-url origin)
case "$remote" in
    https://github.com/*) repo=${remote#https://github.com/} ;;
    git@github.com:*) repo=${remote#git@github.com:} ;;
    ssh://git@github.com/*) repo=${remote#ssh://git@github.com/} ;;
    *) fail 'Удалённый репозиторий origin должен указывать на GitHub.' ;;
esac
repo=${repo%.git}
[[ "$repo" =~ ^[a-zA-Z0-9_.-]+/[a-zA-Z0-9_.-]+$ ]] || fail 'Некорректное имя репозитория GitHub.'

commit=$(git rev-parse --verify HEAD)
timestamp=$(date -u +%Y%m%dT%H%M%S%NZ)
build_branch="build-preview-${timestamp}-${commit:0:12}"

git push --atomic origin "$commit:refs/heads/develop" "$commit:refs/heads/$build_branch"
printf 'Запрошена сборка коммита %s.\n' "$commit"
printf 'https://github.com/%s/actions?query=branch%%3A%s\n' "$repo" "$build_branch"
