#!/bin/sh
# Keep the roadmap project (https://github.com/users/Rigidity/projects/3) in
# step with the issues: add new ones in their place in the order, and move
# them along as work starts. Closing an issue or merging its PR marks it Done
# on its own.
#
# Usage:
#   scripts/roadmap.sh list                    the issues, in order, with status
#   scripts/roadmap.sh add <issue> <order>     add an issue at that place
#   scripts/roadmap.sh order <issue> <order>   move an issue to another place
#   scripts/roadmap.sh status <issue> <todo|doing|done>
#   scripts/roadmap.sh check                   what's out of step; fails if anything is
#
# <order> is the Order field, a number: work goes in increasing order. To put
# an issue between 7 and 8, give it 7.5.
#
# Needs the `project` scope: gh auth refresh -h github.com -s project
set -eu

# The project's REST API (`users/<owner>/projectsV2/<number>`), not GraphQL:
# GitHub's secondary limits often refuse GraphQL writes after a burst of
# issues is filed, while REST keeps working.
owner=Rigidity
repo=$owner/defaria
project=users/$owner/projectsV2/3
order_field=450371931
status_field=450371860

usage() {
    sed -n 's/^#   /  /p' "$0" >&2
    exit 1
}

# Every item of the project, as a JSON list of
# { id, type, number, title, order, status }.
items() {
    gh api --paginate --slurp \
        "$project/items?per_page=100&fields=$order_field,$status_field" |
        jq --argjson order "$order_field" --argjson status "$status_field" '
            add | map({
                id,
                type: .content_type,
                number: .content.number,
                title: .content.title,
                order: ([.fields[]? | select(.id == $order) | .value]
                    | first),
                status: ([.fields[]? | select(.id == $status)
                    | .value.name.raw] | first)
            })'
}

# The project item for issue $1 of this repository.
item() {
    id=$(items | jq -r --argjson n "$1" \
        '.[] | select(.type == "Issue" and .number == $n) | .id')
    if [ -z "$id" ]; then
        echo "issue #$1 isn't in the project; add it first" >&2
        exit 1
    fi
    echo "$id"
}

# Sets field $2 of item $1 to the JSON value $3.
set_field() {
    printf '{"fields":[{"id":%s,"value":%s}]}' "$2" "$3" |
        gh api -X PATCH "$project/items/$1" --input - >/dev/null
}

[ $# -ge 1 ] || usage
case "$1" in
list)
    items | jq -r 'sort_by(.order) | .[]
        | "\(.order)\t#\(.number)\t\(.status)\t\(.title)"'
    ;;
add)
    [ $# -eq 3 ] || usage
    issue=$(gh api "repos/$repo/issues/$2" --jq .id)
    # Adding an issue that's already there (the project's auto-add
    # workflow may have) only sets its Order.
    if ! id=$(gh api -X POST "$project/items" -f type=Issue \
        -F id="$issue" --jq .id 2>&1); then
        case "$id" in
        *"already exists"*) id=$(item "$2") ;;
        *) echo "$id" >&2; exit 1 ;;
        esac
    fi
    set_field "$id" "$order_field" "$3"
    ;;
order)
    [ $# -eq 3 ] || usage
    id=$(item "$2")
    set_field "$id" "$order_field" "$3"
    ;;
check)
    # Open issues that aren't epics belong in the project, each with an
    # Order; epics stay out.
    items=$(items)
    issues=$(gh api --paginate --slurp \
        "repos/$repo/issues?state=open&per_page=100" |
        jq 'add | map(select(has("pull_request") | not)
            | { number, title, labels: [.labels[].name] })')
    problems=$(jq -rn --argjson items "$items" --argjson issues "$issues" '
        ($items | map(select(.type == "Issue"))) as $items
        | ($items | map(.number)) as $in
        | ($issues | map(select(.labels | index("epic"))) | map(.number))
            as $epics
        | ($issues[]
            | select((.number | IN($epics[])) | not)
            | select((.number | IN($in[])) | not)
            | "#\(.number) isn'"'"'t in the project: \(.title)"),
          ($items[] | select(.order == null)
            | "#\(.number) has no Order: \(.title)"),
          ($items[] | select(.number | IN($epics[]))
            | "#\(.number) is an epic; epics stay out: \(.title)"),
          ($items | map(select(.order != null)) | group_by(.order)[]
            | select(length > 1)
            | "Order \(.[0].order) is shared by "
                + (map("#\(.number)") | join(", ")))
    ')
    # Open epics whose work is all done should be closed; the
    # close-finished-epics workflow normally does it.
    for epic in $(printf '%s' "$issues" |
        jq -r '.[] | select(.labels | index("epic")) | .number'); do
        open=$(gh api --paginate \
            "repos/$repo/issues/$epic/sub_issues?per_page=100" \
            --jq '.[] | select(.state == "open") | .number' | wc -l)
        total=$(gh api "repos/$repo/issues/$epic" \
            --jq .sub_issues_summary.total)
        if [ "$open" -eq 0 ] && [ "$total" -gt 0 ]; then
            problems="$problems${problems:+
}#$epic is an epic with every sub-issue closed; close it"
        fi
    done
    if [ -n "$problems" ]; then
        echo "$problems" >&2
        exit 1
    fi
    echo "The roadmap is in step with the issues."
    ;;
status)
    [ $# -eq 3 ] || usage
    case "$3" in
    todo) option=f75ad846 ;;
    doing) option=47fc9ee4 ;;
    done) option=98236657 ;;
    *) usage ;;
    esac
    id=$(item "$2")
    set_field "$id" "$status_field" "\"$option\""
    ;;
*)
    usage
    ;;
esac
