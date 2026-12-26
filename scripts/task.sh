#!/bin/bash
# Lists the free tasks, or takes one. Usage: scripts/task.sh list | take ISSUE
# Taking a task creates its branch on GitHub, which only one can do, and a folder for it next to this one.
set -euo pipefail
cd "$(dirname "$0")/.."
repo=confiape/tools owner=confiape board=4

list() {
  local taken
  taken=$(gh api --paginate "repos/$repo/git/matching-refs/heads/issue-" --jq '.[].ref | ltrimstr("refs/heads/issue-")')
  gh issue list -R "$repo" --limit 200 --search '-label:bloqueado -label:necesita-aparato sort:created-asc' --json number,title --jq '.[] | "\(.number)\t\(.title)"' |
    while IFS=$'\t' read -r number title; do
      grep -qx "$number" <<<"$taken" || printf '#%s\t%s\n' "$number" "$title"
    done
}

take() {
  local number=$1 branch="issue-$1" main folder state error item project field option
  state=$(gh issue view "$number" -R "$repo" --json state,labels --jq 'if any(.labels[]; .name == "bloqueado") then "BLOCKED" else .state end')
  [ "$state" = OPEN ] || { echo "issue $number is $state" >&2; exit 1; }
  # The first worktree is the main folder, also when this runs from the one of another task.
  main=$(git worktree list --porcelain | sed -n '1s/^worktree //p')
  folder="$main-$number"
  [ ! -e "$folder" ] || { echo "$folder already exists" >&2; exit 1; }
  ! git show-ref --verify --quiet "refs/heads/$branch" || { echo "the branch $branch already exists here" >&2; exit 1; }
  git fetch --quiet origin main
  if ! error=$(gh api "repos/$repo/git/refs" -f "ref=refs/heads/$branch" -f "sha=$(git rev-parse FETCH_HEAD)" 2>&1); then
    case $error in
      *"already exists"*) echo "issue $number is already taken: choose another" >&2 ;;
      *) echo "$error" >&2 ;;
    esac
    exit 1
  fi
  git fetch --quiet origin "refs/heads/$branch:refs/remotes/origin/$branch"
  git worktree add --quiet --track -b "$branch" "$folder" "origin/$branch"
  echo "$folder"

  # The branch is what reserves the task. The board only shows it.
  if ! { project=$(gh project view "$board" --owner "$owner" --format json --jq .id) &&
    field=$(gh project field-list "$board" --owner "$owner" --format json --jq '.fields[] | select(.name == "Status") | .id') &&
    option=$(gh project field-list "$board" --owner "$owner" --format json --jq '.fields[] | select(.name == "Status") | .options[] | select(.name == "En curso") | .id') &&
    item=$(gh project item-add "$board" --owner "$owner" --url "https://github.com/$repo/issues/$number" --format json --jq .id) &&
    gh project item-edit --id "$item" --project-id "$project" --field-id "$field" --single-select-option-id "$option" >/dev/null; }; then
    echo "taken, but its card could not be moved to «En curso»" >&2
  fi
}

case "${1:-} ${2:-}" in
  "list ") list ;;
  "take "[1-9]*) [[ $2 =~ ^[0-9]+$ ]] || { echo "not an issue number: $2" >&2; exit 1; }; take "$2" ;;
  *) sed -n '2,3s/^# //p' "$0" >&2; exit 1 ;;
esac
