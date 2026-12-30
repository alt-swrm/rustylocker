#!/usr/bin/env bash
# A throwaway RustyLocker for the apps' and rustykit's live tests, in Docker.
#
#   tool/test_server.sh start   builds the image if needed, starts it on 127.0.0.1:8491 with an
#                               account "tester" / "tester-password", and prints the variables;
#                               a stand-in for Ollama "reads" pictures (tool/fake_reader.py)
#   tool/test_server.sh stop    removes the containers and their data
#
# Then, for example: RL_TEST_URL=http://127.0.0.1:8491 cargo test locker
set -euo pipefail
cd "$(dirname "$0")/.."

NAME=rustylocker-test
READER="$NAME-reader"
PORT="${RL_TEST_PORT:-8491}"
URL="http://127.0.0.1:$PORT"

case "${1:-}" in
  start)
    if [ -z "$(docker image ls -q rustylocker)" ] || [ "${2:-}" = "--build" ]; then
      docker build -t rustylocker .
    fi
    docker rm -f "$READER" "$NAME" >/dev/null 2>&1 || true
    docker run -d --name "$NAME" -p "127.0.0.1:$PORT:8490" -e RL_READER_URL=http://127.0.0.1:11434 \
      rustylocker >/dev/null
    docker run -d --name "$READER" --network "container:$NAME" --init \
      -v "$PWD/tool/fake_reader.py:/fake_reader.py:ro" python:3.13-alpine python /fake_reader.py >/dev/null
    for _ in $(seq 50); do
      curl -fs "$URL/api/status" >/dev/null 2>&1 && break
      sleep 0.2
    done
    curl -fs -o /dev/null -X POST "$URL/api/setup" -H 'Content-Type: application/json' \
      -d '{"username":"tester","password":"tester-password"}'
    echo "export RL_TEST_URL=$URL RL_TEST_USER=tester RL_TEST_PASSWORD=tester-password"
    ;;
  stop)
    docker rm -f "$READER" "$NAME" >/dev/null 2>&1 || true
    ;;
  *)
    sed -n '2,10s/^# \{0,1\}//p' "$0" >&2
    exit 1
    ;;
esac
