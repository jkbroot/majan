#!/usr/bin/env bash
# End-to-end smoke test against a running stack (docker compose up).
# Usage: MAJAN_ADMIN_EMAIL=... MAJAN_ADMIN_PASSWORD=... docs/smoke.sh [base_url]
set -euo pipefail
ROOT="${1:-http://localhost:8080}"
B="$ROOT/api/v1"
J=(-H 'accept: application/json' -H 'content-type: application/json')
fail() { echo "FAIL: $*"; exit 1; }

code=$(curl -s -o /dev/null -w '%{http_code}' "${J[@]}" -X POST "$B/admin/auth/login" -d '{"email":"nobody@x.io","password":"wrong-password"}')
[ "$code" = 401 ] || fail "bad login returned $code"

TOKEN=$(curl -s "${J[@]}" -X POST "$B/admin/auth/login" \
  -d "{\"email\":\"${MAJAN_ADMIN_EMAIL:-$ASAS_ADMIN_EMAIL}\",\"password\":\"${MAJAN_ADMIN_PASSWORD:-$ASAS_ADMIN_PASSWORD}\"}" | python3 -c 'import sys,json;print(json.load(sys.stdin)["token"])')
H=(-H "Authorization: Bearer $TOKEN")
NAME="smoke_$(date +%s)"
# The test collection is removed however the script ends.
trap 'curl -s -o /dev/null "${J[@]}" "${H[@]}" -X DELETE "$B/admin/panels/$NAME"; curl -s -o /dev/null "${J[@]}" "${H[@]}" -X DELETE "$B/admin/collections/$NAME"' EXIT

curl -sf "${J[@]}" "${H[@]}" -X POST "$B/admin/collections" \
  -d "{\"name\":\"$NAME\",\"fields\":[{\"name\":\"title\",\"type\":\"string\",\"translations\":{\"required\":[\"ar\"]}},{\"name\":\"price\",\"type\":\"decimal\"}]}" >/dev/null
curl -sf "${J[@]}" "${H[@]}" -X POST "$B/admin/items/$NAME" -d '{"title":{"ar":"قلم"},"price":12.5}' >/dev/null
out=$(curl -sf "${J[@]}" "${H[@]}" -G "$B/admin/items/$NAME" --data-urlencode locale=en --data-urlencode fields=title,price)
echo "$out" | grep -q '"title":"قلم"' || fail "fallback: $out"

code=$(curl -s -o /dev/null -w '%{http_code}' "${H[@]}" "$B/items/$NAME")
[ "$code" = 401 ] || fail "admin token accepted on app route ($code)"

code=$(curl -s -o /dev/null -w '%{http_code}' "${J[@]}" "${H[@]}" -X POST "$B/admin/collections" -d '{"name":"x; drop table users","fields":[]}')
[ "$code" = 422 ] || fail "injection name returned $code"

# App panel: the builder checks definitions, the SPA is served under /app/.
curl -sf "${J[@]}" "${H[@]}" -X PUT "$B/admin/panels/$NAME" \
  -d "{\"panel\":{\"resources\":[{\"key\":\"items\",\"collection\":\"$NAME\",\"list\":{\"columns\":[{\"field\":\"title\"},{\"field\":\"price\"}]}}]},\"version\":null}" >/dev/null
code=$(curl -s -o /dev/null -w '%{http_code}' "${J[@]}" "${H[@]}" -X PUT "$B/admin/panels/${NAME}_bad" -d "{\"panel\":{\"resources\":[{\"key\":\"x\",\"collection\":\"$NAME\",\"list\":{\"columns\":[{\"field\":\"ghost\"}]}}]},\"version\":null}")
[ "$code" = 422 ] || fail "panel with an unknown column returned $code"
code=$(curl -s -o /dev/null -w '%{http_code}' "${H[@]}" "$B/panel")
[ "$code" = 401 ] || fail "admin token accepted on the app panel API ($code)"
case "$ROOT" in
  *:8080*) curl -sf "$ROOT/app/" | grep -q 'src="/app/assets/' || fail "the app panel is not served at /app/" ;;
esac

echo "OK"
