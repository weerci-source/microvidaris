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
for tool in curl jq; do
    command -v "$tool" >/dev/null || fail "Для запуска задачи установи $tool."
done

token=${GH_TOKEN:-${GITHUB_TOKEN:-}}
if [[ -z "$token" ]]; then
    credential=$(printf 'protocol=https\nhost=github.com\npath=%s.git\n\n' "$repo" |
        GIT_TERMINAL_PROMPT=0 git credential fill) || fail 'Настрой учётные данные GitHub для Git или задай GH_TOKEN.'
    token=$(sed -n 's/^password=//p' <<< "$credential")
    unset credential
fi
[[ -n "$token" && "$token" != *[[:space:]]* ]] || fail 'Не найдены подходящие учётные данные GitHub.'

github_api() {
    printf 'Authorization: Bearer %s\n' "$token" |
        curl --silent --show-error --fail-with-body --max-time 30 --header @- \
            --header 'Accept: application/vnd.github+json' \
            --header 'Content-Type: application/json' \
            --header 'X-GitHub-Api-Version: 2026-03-10' "$@"
}

git push origin "$commit:refs/heads/develop"
api="https://api.github.com/repos/$repo/actions/workflows"
workflow_id=$(github_api "$api?per_page=100" |
    jq -er '.workflows[] | select(.path == ".github/workflows/preview-linux.yml" and .state == "active") | .id') ||
    fail 'Workflow preview-linux.yml ещё не зарегистрирован или отключён в GitHub Actions.'

request=$(jq -cn --arg commit "$commit" '{ref:"develop",inputs:{expected_commit:$commit}}')
response=$(github_api --request POST --data "$request" "$api/$workflow_id/dispatches") ||
    fail 'GitHub не принял запрос сборки. Проверь доступ к Actions и актуальность ветки develop.'
run_url=$(jq -er '.html_url' <<< "$response") || fail 'GitHub не вернул ссылку на запуск сборки.'
printf 'Запрошена сборка коммита %s.\n' "$commit"
printf '%s\n' "$run_url"
