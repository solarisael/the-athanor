#!/usr/bin/env bash
# Source in OMP Bash: lessons is a session builtin, not an executable.
(
  if [[ $(type -t lessons) != builtin ]]; then
    printf 'Source this check in OMP Bash with the lessons command mounted.\n' >&2
    exit 2
  fi
  if (( $# == 0 )); then set -- lessons/*.jsonl; fi
  page=$(mktemp) || exit 1
  trap 'rm -f -- "$page"' EXIT

  for file do
    # LessonView does not echo family. Bind each ID set to its own scoped call.
    if ! jq -es 'length > 0 and all(.[];
        (.family | IN("coding","project","writing","design","audio")) and
        (.ids | type == "array" and length > 0)) and
        ([.[] | .family as $family | .ids[] | [$family, .]] | length == (unique | length))' \
        "$file" >/dev/null; then
      printf '%s: expected nonempty stage queries with no repeated family/ID pair\n' "$file" >&2
      exit 1
    fi
    n=0
    while IFS= read -r query || [[ -n $query ]]; do
      n=$((n + 1))
      if ! lessons -j "$query" > "$page" || ! jq -es --argjson q "$query" '
          length == 1 and (.[0] | .type == "commons" and .action == "lessons_query" and
          .more == false and (.lessons | type == "array") and
          all(.lessons[]; .body | type == "string" and length > 0) and
          ([.lessons[].id] | sort) == ($q.ids | sort))' "$page" >/dev/null; then
        printf '%s:%d: failed or incomplete lesson page; expected every requested ID and body. Do not shrink the query.\n' "$file" "$n" >&2
        exit 1
      fi
      digest=$(sha256sum < "$page") || exit 1
      printf '%s:%d %s\n' "$file" "$n" "${digest%% *}" || exit 1
    done < "$file" || exit 1
  done
)
