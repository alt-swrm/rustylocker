#!/usr/bin/env bash
# Builds the images here and updates RustyLocker on the NAS.
#
#   ./deploy-nas.sh --pack   only builds and writes rustylocker.tar.gz, for the first installation
#   ./deploy-nas.sh          updates the NAS, where the app must already be installed
#
# See "Install on a NAS" in README.md. Updating reads .deploy.env:
#
#   NAS_HOST=user@192.168.1.10                    # anything ssh accepts
#   NAS_DIR=/volume1/docker/rustylocker           # the folder with the compose file
set -euo pipefail
cd "$(dirname "$0")"

build() {
  echo "== Building"
  DOCKER_DEFAULT_PLATFORM=linux/amd64 docker compose --profile https build
}
pack() { docker save rustylocker rustylocker-https | gzip; }

case "${1:-}" in
  '') ;;
  --pack)
    build
    pack > rustylocker.tar.gz
    ls -lh rustylocker.tar.gz
    exit 0
    ;;
  *)
    sed -n '2,10s/^# \{0,1\}//p' "$0" >&2
    exit 1
    ;;
esac

if [ -f .deploy.env ]; then . ./.deploy.env; fi
if [ -z "${NAS_HOST:-}" ] || [ -z "${NAS_DIR:-}" ]; then
  echo "Set NAS_HOST and NAS_DIR in .deploy.env:" >&2
  sed -n 's/^#   \(NAS_\)/\1/p' "$0" >&2
  exit 1
fi

# One connection for everything, so that a password is asked for only once.
connection=$(mktemp -d)
nas() { ssh -o ControlMaster=auto -o ControlPath="$connection/ssh" -o ControlPersist=yes "$@"; }
trap 'nas -O exit "$NAS_HOST" 2>/dev/null || true; rm -rf "$connection"' EXIT

dir=$(printf %q "$NAS_DIR")
# All the names that Docker Compose looks for.
if ! nas "$NAS_HOST" "cd $dir && ls | grep -Eqx '(docker-)?compose\.ya?ml'"; then
  echo "Cannot connect, or there is no compose.yaml or docker-compose.yaml in $NAS_DIR on $NAS_HOST." >&2
  exit 1
fi

build

echo "== Copying to $NAS_HOST"
pack | nas "$NAS_HOST" "cat > $dir/rustylocker.tar.gz"

nas "$NAS_HOST" "cat > $dir/update.sh" <<'REMOTE'
# Written by deploy-nas.sh; runs on the NAS.
set -eu
# The NAS's own Docker app may have given the project another name. Under a new name, Compose
# would start a second copy.
project=$(docker ps -a --filter "label=com.docker.compose.project.working_dir=$(pwd -P)" \
  --format '{{.Label "com.docker.compose.project"}}' | head -n 1)
if [ -n "$project" ]; then export COMPOSE_PROJECT_NAME="$project"; fi
id_of() { docker image inspect -f '{{.Id}}' "$1" 2>/dev/null || true; }
started() { docker compose logs app 2>&1 | grep -q 'listening on'; }
# Kept if something still uses it.
remove() { docker image rm "$1" >/dev/null 2>&1 || true; }

old=
# A version that never started is not worth going back to: keep the one before it.
if started; then old=$(id_of rustylocker); fi
old_https=$(id_of rustylocker-https)
docker load -i rustylocker.tar.gz
rm rustylocker.tar.gz
if [ -n "$old" ] && [ "$old" != "$(id_of rustylocker)" ]; then
  older=$(id_of rustylocker:previous)
  docker tag "$old" rustylocker:previous
  if [ -n "$older" ] && [ "$older" != "$old" ]; then remove "$older"; fi
fi
docker compose up -d
if [ -n "$old_https" ] && [ "$old_https" != "$(id_of rustylocker-https)" ]; then remove "$old_https"; fi

for _ in $(seq 30); do
  if started; then
    echo "The app is running."
    exit 0
  fi
  sleep 1
done
docker compose logs --tail 30 app
echo "The app did not start. The version before, if there was one, is still there as" >&2
echo "rustylocker:previous; see \"Update the NAS\" in README.md." >&2
exit 1
REMOTE

echo "== Updating"
# With a terminal, so that sudo can ask for a password.
nas -t "$NAS_HOST" "cd $dir && if docker info >/dev/null 2>&1; then sh update.sh; else sudo sh update.sh; fi"
