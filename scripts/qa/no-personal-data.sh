#!/usr/bin/env bash
# Nobody's name, home directory, machine, address or IP in anything tracked. The owner's own words
# live in .git/info/personal-words (never tracked), one per line.
set -uo pipefail
export LC_ALL=C
cd "$(dirname "$0")/../.." || exit 1
mapfile -d '' -t files < <(git ls-files -z --cached --others --exclude-standard)
[ "${#files[@]}" -eq 0 ] && { echo "nothing tracked"; exit 0; }
fail=0
# Published seed lists are checked by everything but the IP and e-mail checks.
mapfile -t public < <(grep -v '^#' scripts/qa/public-network-data.txt 2>/dev/null | grep .)
listed=$(printf '%s\n' "${files[@]}")
for p in "${public[@]}"; do
    grep -qxF -- "$p" <<<"$listed" || { echo "public-network-data.txt lists a file not tracked: $p" >&2; fail=1; }
done
private=()
# Here-strings, not printf | grep -q: grep stopping early would kill printf (SIGPIPE) and, under
# pipefail, count a listed file as not listed.
exempt=$(printf '%s\n' "${public[@]}")
for f in "${files[@]}"; do
    grep -qxF -- "$f" <<<"$exempt" || private+=("$f")
done
hits=$(printf '%s\0' "${files[@]}" | xargs -0r grep -nIHE '/home/[a-z_][a-z0-9_-]*/' -- 2>/dev/null | grep -v '/home/<')
[ -n "$hits" ] && { echo "home directory:" >&2; echo "$hits" >&2; fail=1; }
# Any IPv4 or global IPv6 address, save loopback, unspecified, broadcast and the documentation
# ranges (RFC 5737, RFC 3849). A dotted version preceded by "v" (v1.4.0.0) is not an address.
ips=$(printf '%s\0' "${private[@]}" | xargs -0r grep -nIHoP '(?<![v\w.])(\d{1,3}\.){3}\d{1,3}(?![\w.])' -- 2>/dev/null \
      | grep -vE ':(127\.[0-9.]+|0\.0\.0\.0|255\.255\.255\.255|192\.0\.2\.[0-9]+|198\.51\.100\.[0-9]+|203\.0\.113\.[0-9]+)$')
ip6=$(printf '%s\0' "${private[@]}" | xargs -0r grep -nIHoiP '(?<![\w:])[23][0-9a-f]{3}(:[0-9a-f]{0,4}){2,}' -- 2>/dev/null \
      | grep -viE ':2001:db8:')
[ -n "$ips$ip6" ] && { echo "IP address:" >&2; printf '%s\n' "$ips" "$ip6" | grep . >&2; fail=1; }
# Any e-mail address, save the documentation and no-reply domains.
mail=$(printf '%s\0' "${private[@]}" | xargs -0r grep -nIHoiE '[a-z0-9._%+-]+@[a-z0-9-]+(\.[a-z0-9-]+)*\.[a-z]{2,}\b' -- 2>/dev/null \
       | grep -viE '@(example\.(com|org|net)|users\.noreply\.github\.com|anthropic\.com)$')
[ -n "$mail" ] && { echo "e-mail address:" >&2; echo "$mail" >&2; fail=1; }
words=()
# On a GitHub runner the login and machine ("runner", a random host) are GitHub's, not the owner's.
if [ "${GITHUB_ACTIONS:-}" != true ]; then
  for own in "$(id -un)" "$(hostname)"; do [ "${#own}" -ge 3 ] && words+=(-e "$own"); done
fi
list="$(git rev-parse --git-common-dir)/info/personal-words"
[ -f "$list" ] && while IFS= read -r w; do w="${w%%#*}"; w="${w// /}"; [ -n "$w" ] && words+=(-e "$w"); done <"$list"
named=$(printf '%s\0' "${files[@]}" | xargs -0r grep -nIHiwF "${words[@]}" -- 2>/dev/null)
[ -n "$named" ] && { echo "own name, login or machine:" >&2; echo "$named" >&2; fail=1; }
[ "$fail" = 0 ] && echo "nothing personal in ${#files[@]} files"
exit $fail
