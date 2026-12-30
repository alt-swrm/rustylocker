# RustyLocker

A small self-hosted store for app sync data, in one Docker container. It replaces Nextcloud or
Google Drive for apps built on [rustykit](https://github.com/alt-swrm/rustykit), such as
RustyCoin and RustyBucket.

- **A dumb store.** The apps encrypt everything before uploading. The server only sees file
  names, sizes and ciphertext. Merging, keys and pairing stay in the apps. The one exception is
  off by default: [reading pictures](#reading-pictures).
- **Multiuser.** An administrator creates accounts. Each user has their own file tree, with an
  optional quota.
- **Knows no apps.** Each app keeps its files below its own top-level folder, for example
  `RustyBucket/`. A new app needs no change to the server: it just picks a new folder name.
- **Tells apps about changes.** An app that is open waits on a change feed and syncs as soon as
  another device uploads something. There are no push notifications: a closed app catches up the
  next time it opens.
- **Light.** Rust (axum, SQLite) with a Svelte web page built into the binary. The image is about
  90 MB.

## Install

```sh
git clone git@github.com:alt-swrm/rustylocker.git && cd rustylocker
docker compose up -d --build
```

Open `http://localhost:8490` on the same machine and create the administrator. Then add users under
**Users**. Port 8490 is plain HTTP, so it is reachable only from the machine itself; from another
computer, use HTTPS (below) or an SSH tunnel: `ssh -L 8490:localhost:8490 <this machine>`.

Release builds of the apps accept only `https://`, because a phone can't trust plain HTTP. On a
home network the simplest way to get HTTPS is the bundled Caddy with a free DuckDNS name:

1. Get a name and a token at [duckdns.org](https://www.duckdns.org) and point the name at this
   machine's LAN address (for example `192.168.1.10`).
2. Create `.env` next to `compose.yaml`:
   ```sh
   COMPOSE_PROFILES=https
   RL_DOMAIN=mylocker.duckdns.org
   DUCKDNS_TOKEN=...
   RL_COOKIE_SECURE=true
   ```
3. Run `docker compose up -d --build`. Apps then use `mylocker.duckdns.org:8443`.

The certificate is issued through a DNS challenge, so nothing needs to be reachable from the
internet.

### Install on a NAS

For a NAS that should not build anything itself, with the data in an ordinary folder. Any x86-64 NAS
with Docker and SSH will do; `user@nas` and `/volume1/docker/rustylocker` stand for yours.

1. At [duckdns.org](https://www.duckdns.org), point a name at the address where **the phones** reach
   the NAS. A NAS with two network ports may have another one for the computer next to it.
2. On the computer with the source code, build the images and copy them over:
   ```sh
   ./deploy-nas.sh --pack
   ssh user@nas 'mkdir -p /volume1/docker/rustylocker'
   ssh user@nas 'cat > /volume1/docker/rustylocker/rustylocker.tar.gz' < rustylocker.tar.gz
   ```
3. On the NAS, over SSH:
   ```sh
   cd /volume1/docker/rustylocker
   mkdir data https                                 # before the first start, or root will own them
   echo "RL_USER=$(id -u):$(id -g)" > .env          # without sudo: the app runs as your account
   chmod 600 .env
   nano .env                                        # add the lines below
   sudo docker load -i rustylocker.tar.gz && rm rustylocker.tar.gz
   ```
   ```sh
   RL_DOMAIN=mylocker.duckdns.org
   DUCKDNS_TOKEN=...
   RL_HTTPS_PORT=8443                               # another one if it is taken
   ```
4. In the NAS's Docker app, create a project in that folder with the contents of
   `compose.nas.yaml`, and start it. Or copy the file there as `compose.yaml` and run
   `sudo docker compose up -d`.
5. Open `https://mylocker.duckdns.org:8443` right away: the first visitor creates the administrator.

If it does not open, look at `sudo docker compose logs`. A permission error means that `data` or
`https` does not belong to the account in `.env`. If the name leads nowhere at home, the router
blocks public names with local addresses ("DNS rebinding protection"): allow this name there.

**Update the NAS.** Write down once where it is, in `.deploy.env` next to the script:

```sh
NAS_HOST=user@nas
NAS_DIR=/volume1/docker/rustylocker
```

From then on, `./deploy-nas.sh` builds the current source, copies it over and restarts the app. The
data stays. A changed `compose.nas.yaml` is not copied. To go back to the version before, on the NAS:

```sh
sudo docker tag rustylocker:previous rustylocker && sudo docker compose up -d
```

For backups, stop the app and copy the folder `data`.

### Reading pictures

Optional, and off by default. An app can hand in a photo, for example of a shop receipt, and a model
on this machine reads its text. Nothing goes to the internet, but it needs an x86-64 processor
of the last ten years or so, about 6 GB of free memory and 10 GB of disk, and one photo takes minutes.

**The server sees these pictures and their text unencrypted**, unlike everything else it stores. They are
only kept in memory, never on disk or in the log: a picture until it is read, its text until the app
has fetched it, at most a day. Whoever controls the server could still look at them. Synced data stays
encrypted as before.

1. Add to `.env`; without the https service, leave out `https,`:
   ```sh
   COMPOSE_PROFILES=https,reader
   RL_READER_URL=http://ollama:11434
   ```
   With `compose.nas.yaml`, where https always runs, it is `COMPOSE_PROFILES=reader`. Also run
   `mkdir models` first, or root will own that folder. An installation from before this feature needs
   the current `compose.nas.yaml` too.
2. Start it and download the model once (about 2 GB):
   ```sh
   docker compose up -d
   docker compose exec ollama ollama pull glm-ocr
   ```

The web page then has a section **Reading**: whether the model is available, and the photos that are being
read or wait. Everyone sees their own; administrators see all of them, with the user who sent each, but never
a picture or its text. Administrators also see the section while reading is off.

One picture is read at a time; the others wait. The model leaves the memory after 5 idle minutes. Set
`RL_READER_THREADS` to the number of processor cores: by itself, Ollama leaves out the slow cores of a
mixed processor.

### Settings

| Variable | Default | Meaning |
|---|---|---|
| `RL_LISTEN` | `127.0.0.1:8490` (`0.0.0.0:8490` in Docker) | Address to listen on |
| `RL_DATA` | `data` (`/data` in Docker) | Database and files |
| `RL_COOKIE_SECURE` | `false` | `true` when the web page is opened through `https://` |
| `RL_TRUST_PROXY` | `false` (`true` in `compose.yaml`) | Take client addresses, for the sign-in limits, from the `X-Forwarded-For` header. Only when clients can reach the server through a proxy alone |
| `RL_MAX_FILE_MB` | `1024` | Largest single file |
| `RL_READER_URL` | | Ollama's address, `http://` only, on the same machine or container network. Unset: no reading |
| `RL_READER_MODEL` | `glm-ocr` | The model that reads. It must be one that only turns pictures into text |
| `RL_READER_THREADS` | `6` | Processor threads for reading |
| `RL_READER_MEMORY` | `6g` | Compose files only: memory limit of the `ollama` service |
| `RUST_LOG` | `info,sqlx=warn` | Log filter |

### Failed sign-ins

Failed sign-ins are in the log (`docker compose logs app`) with the username and the client's
address; IPv6 addresses are grouped by /64 network. The first failure of a user from an address is
logged at once. Repeats within about five minutes become one more line with their number (`more`),
so guessing cannot flood the log. After 30 failures in five minutes an address is blocked for the
rest of that time, which is logged once, without usernames.

### Backups

Everything lives in the `data` volume: `rustylocker.db` (accounts and devices) and `blobs/` (the
files, one folder per user id). Stop the container, or at least make sure no app is syncing,
then copy the volume:

```sh
docker compose stop app
docker run --rm -v rustylocker_data:/data -v "$PWD":/backup debian:trixie-slim \
  tar czf /backup/rustylocker-$(date +%F).tar.gz -C /data .
docker compose start app
```

Losing the server loses no data: every device keeps a full copy. Start a new sync group from any
device and the others join it again.

## Connecting an app

In the app's sync settings choose **RustyLocker** and enter the server address, your username and
your password. The app trades the password for a device token once and keeps only the token. Each
signed-in app shows up under **Devices**, where you can revoke it.

## API

Apps use `/api/v1` with `Authorization: Bearer <token>`. The web page uses `/api` with a cookie.

| Request | What it does |
|---|---|
| `POST /api/v1/sign-in` `{username, password, device_name}` | `201 {token, device_id}`; `403` for wrong credentials |
| `POST /api/v1/sign-out` | Revokes this token |
| `GET /api/v1/account` | `{username, device_id, used_bytes, quota_bytes}` |
| `GET /api/v1/list/<dir>` | `[{name, size, is_dir}]`; `404` if missing. `GET /api/v1/list` lists the root |
| `GET /api/v1/files/<path>` | The file |
| `PUT /api/v1/files/<path>` | Creates or atomically replaces it; the parent must exist (`409`) |
| `PUT /api/v1/files/<path>` with `If-None-Match: *` | Creates it only if missing: `201`, or `412` if it exists |
| `DELETE /api/v1/files/<path>` | Deletes a file or a whole directory; missing is fine |
| `PUT /api/v1/dirs/<dir>` | Creates a directory and its parents |
| `GET /api/v1/changes` | `{cursor, folders: []}` at once |
| `GET /api/v1/changes?since=N&wait=50` | Waits up to `wait` seconds (max 120) until another device changes something; `folders` names the top-level folders it changed |
| `GET /api/v1/reader` | `{model, ready, waiting}`; `404` when reading is off. `ready` is false while the model is missing |
| `POST /api/v1/reader/jobs` (a JPEG or PNG) | `202 {id}`; `413` above 10 MB, `422` for anything else, `429` with 20 unfinished jobs or no memory left |
| `GET /api/v1/reader/jobs/<id>?wait=50` | `{state, position, text, error}`; waits up to `wait` seconds (max 120) until something changes |
| `DELETE /api/v1/reader/jobs/<id>` | Forgets the job, and stops it if it is being read; missing is fine |

A job's `state` is `waiting` (with `position`, the number of jobs before it), `reading`, `done` (with
`text`) or `failed` (with `error`: `unavailable`, `timeout` after 20 minutes, or `unreadable`). Jobs
belong to the account. They are only in memory, so after a restart they are `404` and the app hands the
picture in again.

Path segments are percent-encoded; `.`, `..`, backslashes and control characters are refused.
Errors come as `{"code": "..."}`; `507` means the quota is used up and `413` that the file is
too large.

The change feed numbers every change. A device never hears about its own writes. If `since` is
ahead of the server (a restored backup), it reports every folder, so the apps sync once.

## Development

```sh
cd frontend && npm ci && npm run build      # the backend embeds frontend/dist
cd ../backend && cargo test && cargo run    # http://127.0.0.1:8490
cd ../frontend && npm run dev               # Vite with /api proxied to the backend
npm run check && npx playwright test        # needs `cargo build` in backend first
```

`tool/test_server.sh start` runs a throwaway server in Docker on `127.0.0.1:8491`, with the
account `tester` / `tester-password`, for the live tests of rustykit and the apps:

```sh
eval "$(tool/test_server.sh start)"
(cd ../rustykit && cargo test locker)
(cd ../rustybucket && tool/test_all.sh)
tool/test_server.sh stop
```

## License

Apache License 2.0, see [LICENSE](LICENSE).
