# Self-Hosting Wealthfolio

Wealthfolio ships an official Docker image so you can run the web edition on
your own hardware.

For more documentation, including platform setup, configuration, reverse
proxies, and troubleshooting, see the
**[full self-hosting guides on the Wealthfolio website](https://wealthfolio.app/docs/guide/self-hosting/)**.

This guide covers shared deployment configuration. Platform-specific pointers
are below; artifacts such as the Unraid Community Apps template live in their
own repositories.

## Image

Multi-arch (`linux/amd64`, `linux/arm64`), published on every `v*.*.*` tag:

| Registry   | Image                                         |
| ---------- | --------------------------------------------- |
| Docker Hub | `wealthfolio/wealthfolio:latest` _(primary)_  |
| Docker Hub | `afadil/wealthfolio:latest` _(legacy mirror)_ |
| GHCR       | `ghcr.io/wealthfolio/wealthfolio:latest`      |

```bash
docker pull wealthfolio/wealthfolio:latest
```

Existing deployments that pin `afadil/wealthfolio:latest` keep working — both
Docker Hub repos receive the same multi-arch build from CI. New deployments
should prefer `wealthfolio/wealthfolio`.

## Reverse proxies and profile startup

Serve the frontend and API through the same public URL. Set
`WF_CORS_ALLOW_ORIGINS` to that HTTP(S) origin, including any nonstandard port,
for example `https://wealthfolio.example.com:8443` (no path or trailing slash).
Keep this setting explicit even when the proxy handles authentication.

Profile requests accept a browser origin that matches the forwarded `Host`, or
an explicit origin in `WF_CORS_ALLOW_ORIGINS`. This lets proxies rewrite `Host`
to an internal container address without blocking profile startup. Wildcard `*`
does not authorize a mismatched origin. The server does not automatically trust
`X-Forwarded-Host`, and existing browser cross-site protections still apply;
this does not enable a separately hosted cross-origin frontend.

For Nginx, preserve the public hostname and port:

```nginx
proxy_set_header Host $http_host;
proxy_set_header X-Forwarded-Proto $scheme;
```

A `502 Bad Gateway` or upstream connection timeout is a separate networking
problem: make sure the proxy can reach the app. With Docker, attach both
services to the same network. Declaring an external network at the bottom of a
Compose file does not attach a service; the service must also list that network.
If the app loads but profile startup reports an origin mismatch, check the
public origin and forwarded `Host` instead.

Portfolio events use SSE and AI responses use HTTP streaming. Configure the
proxy to forward responses without buffering; WebSocket upgrade support alone
does not provide this. See the
[reverse proxy guide](https://wealthfolio.app/docs/guide/self-hosting/reverse-proxy/)
for examples.

Use the [production timeout matrix](timeouts.md) to align server, client, and
proxy limits. It includes an NGINX configuration generator using the shared
policy.

## OIDC providers using a private CA

If your identity provider uses a private certificate authority (for example,
step-ca or an internal PKI), set `WF_OIDC_CA_FILE` to a PEM bundle of trusted CA
certificates. This option requires a server build containing
[#2253](https://github.com/wealthfolio/wealthfolio/pull/2253); upgrade older
pinned images or binaries before using it.

The certificates are added to the OIDC client's bundled Mozilla roots for
discovery, signing-key retrieval, token exchange, and metadata refresh. Other
outbound clients are unaffected. Certificate and hostname validation remain
enabled. The OIDC client does not read the system trust store or
`SSL_CERT_FILE`. Leaving the setting unset or empty preserves the existing trust
policy.

Use only CA certificates you trust. The bundle contains public certificates, not
private keys; protect it and its parent directory against unauthorized changes.
Make it readable by the server's actual runtime user (see
[Permissions](#permissions-and-existing-deployments)). Browser trust is
separate: the browser must also trust the IdP certificate when following the SSO
redirect.

### Docker Compose

Create the CA bundle on the host first. Save this optional overlay as
`compose.oidc-ca.yml` alongside `compose.yml`, replacing the source with the
existing host file's absolute path:

```yaml
services:
  wealthfolio:
    environment:
      WF_OIDC_CA_FILE: /certs/internal-ca.pem
    volumes:
      - type: bind
        source: /protected/internal-ca.pem
        target: /certs/internal-ca.pem
        read_only: true
        bind:
          create_host_path: false
```

Add the overlay to your normal Compose command, keeping your existing
environment file and **all existing `-f` files**. Explicit `-f` arguments
disable automatic loading of `compose.override.yml`; include that file
explicitly if your installation uses it, along with any reverse-proxy overlays.
For an installation using only the base configuration:

```bash
docker compose --env-file .env.docker -f compose.yml -f compose.oidc-ca.yml up -d
```

The setting names the path **inside the container**. Setting the variable alone
does not mount the file. Keep this overlay opt-in; existing installations need
neither a CA file nor a new volume mapping. The read-only mount preserves the
existing `/data` volume.

For plain `docker run`, add these options to your existing command:

```bash
--mount type=bind,source=/protected/internal-ca.pem,target=/certs/internal-ca.pem,readonly \
-e WF_OIDC_CA_FILE=/certs/internal-ca.pem
```

### Native servers and troubleshooting

Set `WF_OIDC_CA_FILE` to the absolute host path in the service's environment
file. Restart the server after changing the setting or replacing the bundle;
certificates are loaded once at startup. An unreadable file, invalid
certificate, or bundle without certificates prevents startup when OIDC is
enabled. If discovery still fails, check that the bundle contains the CA that
issued the IdP's certificate and that the certificate matches the configured
issuer hostname.

## Installation directory

Existing deployments can keep their current configuration. `WF_DB_PATH` remains
supported: its parent selects the profile registry and default encrypted vault,
and its file is adopted as a legacy profile when initializing an installation.
New profiles store their databases at `profiles/<uuid>/app.db` under that root.

`WF_DATA_DIR` optionally selects the root directly. If both settings are
nonempty, the parent of `WF_DB_PATH` must resolve to `WF_DATA_DIR`; conflicting
paths fail before writing. With only `WF_DATA_DIR`, `<root>/app.db` is the
legacy candidate. Existing registries retain their saved database paths. Opting
in does not move data or change the master key, vault format, or profile IDs.
Keep any existing `WF_SECRET_FILE` and legacy `WF_ADDONS_DIR` overrides when
upgrading.

For Docker, keep the container directory at `/data` and select host storage
through its volume mapping. The image retains `WF_DB_PATH=/data/wealthfolio.db`.
The supplied Compose files forward `WF_DATA_DIR` and `WF_DB_PATH` from
`.env.docker`, preserving that legacy database default and leaving `WF_DATA_DIR`
empty unless explicitly set. An explicitly empty `WF_DB_PATH=` is honored when
opting into `WF_DATA_DIR`; the legacy candidate then becomes `<root>/app.db`.
Keep the existing legacy database filename when first adopting an installation,
so `/data/wealthfolio.db` is not missed by switching to `/data/app.db`.

To select a different container root, update `WF_DATA_DIR` and point
`WF_DB_PATH` into it, or clear the database path intentionally. Ensure that root
has a persistent writable mount. Review any local Compose override that replaces
these settings; explicit `-f` commands do not automatically include
`compose.override.yml`. No new data-directory default is injected during
upgrades.

Use the same path settings, vault override, and master-key source for the server
and offline `db encrypt`, `db decrypt`, and `db restore` commands. An existing
registry selects the requested `--profile` (or its default profile), rather than
the legacy candidate file.

Standalone server and maintenance commands load `.env`, not `.env.web`. When
running them from a desktop development checkout, explicitly supply the intended
web path settings so the desktop `.env` directory is not selected accidentally.

## Master-key configuration

Configure exactly one nonempty master-key input. Existing `WF_SECRET_KEY`
deployments continue to work without changes.

| Variable             | Purpose                                                                                                                                |
| -------------------- | -------------------------------------------------------------------------------------------------------------------------------------- |
| `WF_SECRET_KEY`      | Master-key value: a base64-encoded 32-byte key is recommended.                                                                         |
| `WF_SECRET_KEY_FILE` | Path to a UTF-8 file containing the same key value.                                                                                    |
| `WF_SECRET_FILE`     | Path to the **encrypted vault**, default `/data/secrets.json` in the supplied Compose configuration. This is not the master-key input. |

The key file is read once at startup. LF and CRLF endings are accepted. Empty
environment values count as unset; configuring both inputs, neither input, or an
unreadable/invalid key file prevents startup. Switching inputs must reuse the
existing key, otherwise stored credentials cannot be decrypted.

### Docker Compose with a key file

Create the key file on the host before deployment. Protect it from other users
and make it readable by the container's actual runtime user. Keep it outside the
image, repository, and data-volume backups.

Save the following as `compose.secret-key.yml` alongside `compose.yml`,
replacing `/protected/wealthfolio-key` with the existing host file's absolute
path:

```yaml
services:
  wealthfolio:
    environment:
      WF_SECRET_KEY: ""
      WF_SECRET_KEY_FILE: /run/secrets/wealthfolio_key
    volumes:
      - type: bind
        source: /protected/wealthfolio-key
        target: /run/secrets/wealthfolio_key
        read_only: true
        bind:
          create_host_path: false
```

From the repository root:

```bash
docker compose --env-file .env.docker -f compose.yml -f compose.secret-key.yml up -d
```

Keep the existing authentication and CORS configuration in `.env.docker`.
Setting `WF_SECRET_KEY_FILE` alone does not mount the file: its value must name
the path **inside the container**. The override above leaves the master-key
value empty and mounts the key read-only; the existing `/data` volume remains
available for the database and encrypted vault.

For plain `docker run`, add these options to your existing command and omit
`-e WF_SECRET_KEY=...`:

```bash
--mount type=bind,source=/protected/wealthfolio-key,target=/run/secrets/wealthfolio_key,readonly \
-e WF_SECRET_KEY_FILE=/run/secrets/wealthfolio_key
```

Native servers use a host path instead; see the
[server README](../../apps/server/README.md#file-based-master-key).

## Permissions and existing deployments

The image defaults to UID/GID **1000:1000**. An explicit user override changes
that identity; for example, the [Unraid template](unraid/README.md#permissions)
uses **99:100**. Use the actual runtime identity when setting file access.

Docker named volumes work with the default image user. For new bind-mounted data
directories, grant that user the access needed for the database and vault. Older
deployments created by a root-running image may need an ownership repair if the
current runtime user cannot access their data. This is independent of whether
the master key comes from an environment variable or a file.

Existing vault ownership, modes, ACLs, symlinks, and individual file mounts are
preserved. There is no startup requirement to change vault permissions. A
writable vault in a non-writable directory remains supported; creating a new
vault requires a writable parent directory. The database and other application
files retain their own directory-access requirements.

### Secrets file cannot be opened

The server logs `SECRET_VAULT_UNAVAILABLE` at startup when `secrets.json` (or
the `WF_SECRET_FILE` path) exists but cannot be opened with the configured
master key. The server still starts and leaves the file untouched, but saved
credentials such as provider API keys and the Connect sign-in are unavailable,
and deleting a profile fails with "The profile credential store could not be
accessed." The browser shows the same failure as a secrets-file error. This
vault belongs to the server: it never uses the host's keyring, so mounting a
D-Bus or keyring socket into the container has no effect.

The `reason` field names the cause:

| `reason`         | Cause                                                                                                                                     | Fix                                                                                                                                                        |
| ---------------- | ----------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `cannot_decrypt` | The configured `WF_SECRET_KEY` or `WF_SECRET_KEY_FILE` differs from the key the vault was created with, or the encrypted data is damaged. | Configure the original key; see [Preserving the master key](#preserving-the-master-key). If the key is right, restore the file from a backup made with it. |
| `unreadable`     | The runtime user cannot read the file; `io_kind` and `os_code` give the system error.                                                     | Give the runtime user (see [above](#permissions-and-existing-deployments)) read access, and write access for saving credentials.                           |
| `not_a_file`     | The path is a directory or another non-file, for example one Docker created for a single-file bind mount whose source was missing.        | Remove that mount or point it at the real file.                                                                                                            |
| `malformed`      | The file is not a valid secrets file.                                                                                                     | Restore it from a backup made with the same master key.                                                                                                    |

Restart after the fix. A profile deletion that failed for this reason stays
pending and finishes at the next startup.

A read-only vault starts without a log entry, because startup only reads it.
Deleting a profile also removes that profile's saved credentials, so when it has
any, deletion fails with the same error until the runtime user can write the
file. After granting write access, retry the deletion or restart the server.

If the original key is lost, no key can decrypt the vault. Stop the server,
rename the file (for example to `secrets.json.bak`), and start it again; the
server creates a new vault the next time it saves a credential. Enter provider
API keys again and sign in to Connect again. Do not restore the original key if
you enabled database encryption after changing it: the database now requires the
new key, so move the vault aside instead.

## Backups and upgrades

For the shared Backups screen, password-protected exports, transfers between
server and devices, and failure recovery, see
[Backups and recovery](backups.md). Live database encryption, saved snapshots
and portable backup passwords are separate protections; that guide explains
which key each requires.

Back up the complete data directory, including `profiles.json`,
`profiles.json.bak`, the `profiles/` directory, the legacy database and
encrypted vault. Include any database, vault or addon paths configured outside
that directory, and retain the matching master key in a separately protected
recovery location. Check that the backup process can read the required files. A
lost master key cannot be recovered from the vault.

Profile registry failures stop server startup; there is no browser recovery
screen. Check the server logs and follow
[profile registry recovery](backups.md#profile-registry-startup-failures). The
guide also explains how to start fresh without discarding the old installation.

Use one server process per vault. Stop the old instance before starting its
replacement when both use the same vault; overlapping rolling updates can lose
credential changes. Vault writes retain their in-place behavior and are not
crash-atomic.

See [credential storage architecture](../architecture/credential-storage.md) for
the storage and compatibility details.

## Database encryption (optional)

Database encryption is **off by default**. When enabled, SQLCipher encrypts the
database using a key derived from the master key supplied through
`WF_SECRET_KEY` or `WF_SECRET_KEY_FILE`. Keep that same key when converting or
restarting.

> **Existing databases must be encrypted before enabling
> `WF_DB_REQUIRE_ENCRYPTION`.** The variable enforces the database state; it
> does not convert a plaintext database. If startup reports a mismatch, the
> database is not damaged. Either unset the variable to remain plaintext, or
> stop the service, back up the full data directory, run
> `wealthfolio-server db encrypt` with the same volume, service user, and master
> key, then restart with the flag set. Releases before 3.9 ignored the variable,
> so upgraded databases can be plaintext even when it was already configured.

**Changing `WF_DB_REQUIRE_ENCRYPTION` does not convert an existing database.**
It controls creation of a new database and checks the encryption state at
startup:

| Database before startup     | Flag unset or `0`                                          | Flag set to `1`                                  |
| --------------------------- | ---------------------------------------------------------- | ------------------------------------------------ |
| No database yet             | Creates a plaintext database                               | Creates an encrypted database                    |
| Existing plaintext database | Starts normally                                            | Refuses to start; run `db encrypt` offline first |
| Existing encrypted database | Refuses to start; set the flag or run `db decrypt` offline | Starts with the matching master key              |

To change existing databases, stop the server and use
`wealthfolio-server db encrypt` or `wealthfolio-server db decrypt`. Without
`--profile`, the command selects the default profile. Convert each additional
profile separately with `--profile PROFILE_UUID` (find its ID in
`profiles.json`). Set the startup flag only after every profile has the matching
encryption state, then restart.

For every Compose command below, use the same project, `--env-file`, and `-f`
options as your normal deployment. For example, if you normally use
`docker compose --env-file .env.docker`, use that prefix for maintenance too.

### New installation (no database yet)

Before the first startup, set this in the environment file used by the shipped
Compose configuration (for example, `.env.docker`):

```dotenv
WF_DB_REQUIRE_ENCRYPTION=1
```

The shipped `compose.yml` passes this value into the container and defaults to
`0` when it is unset or empty. Use `--env-file .env.docker` with your Compose
commands if that is your environment file. Keep your existing authentication,
master key, ports, and data-volume configuration.

For a custom Compose file, ensure its service has this environment mapping:

```yaml
services:
  wealthfolio:
    environment:
      WF_DB_REQUIRE_ENCRYPTION: "${WF_DB_REQUIRE_ENCRYPTION:-0}"
```

With plain Docker, add `-e WF_DB_REQUIRE_ENCRYPTION=1` to your normal
`docker run` command before the image name.

Start the deployment normally. The database is created encrypted from its first
write; no conversion command is needed. Confirm the result in **Settings →
General → Database Encryption**, which reports the file's actual state. If the
data volume already contains a plaintext database, follow the
existing-installation steps instead.

### Enable encryption on an existing installation

**1. Stop the server and close external SQLite tools.** Conversion replaces the
database file. Wealthfolio holds an OS-backed `<database-path>.lock` ownership
lock for the server lifetime and throughout conversion, so maintenance against a
running instance is rejected before cleanup or migration. External SQLite tools
and older Wealthfolio versions do not honor this lock and must be stopped
manually. Keep the lock file in the shared data volume and do not delete it; the
OS releases the lock when its process exits, including after a crash. If the
database filename is a symbolic link, use the real database path for conversion;
maintenance refuses to replace the link itself.

```bash
docker compose stop wealthfolio
```

Plain Docker: `docker stop wealthfolio`.

**2. Back up the data directory.** Copy the whole directory rather than just the
`.db` file: if a `-wal` file sits beside it, the newest transactions live there
and copying the database alone loses them.

The command below uses the stopped `wealthfolio` container's actual volume,
including any Compose project prefix. If you renamed the container, replace
`wealthfolio` with its name. It assumes your data is mounted at `/data`.

```bash
docker run --rm --volumes-from wealthfolio:ro -v "$PWD":/backup alpine tar czf /backup/wealthfolio-backup.tar.gz -C /data .
```

This archive is your rollback point. `db encrypt` does take its own
pre-operation backup, but deletes it on success — that copy is an unencrypted
duplicate of everything you just encrypted, so it goes to a private scratch
directory and is removed as soon as the encrypted database verifies (and cleared
at the next start if a crash interrupts). Keep your own archive until the server
is back up and the data looks right.

**3. Convert the database.** With Compose:

```bash
docker compose run --rm wealthfolio wealthfolio-server db encrypt
```

If the installation has additional profiles, repeat the conversion for each one,
using its UUID from `profiles.json`:

```bash
docker compose run --rm wealthfolio wealthfolio-server db encrypt --profile PROFILE_UUID
```

Do not set `WF_DB_REQUIRE_ENCRYPTION=1` until every existing profile is
encrypted. Use the same `--profile PROFILE_UUID` option with the plain Docker
command below when applicable.

Both `db encrypt` and `db decrypt` accept the same key sources as server
startup: set exactly one of `WF_SECRET_KEY` or `WF_SECRET_KEY_FILE` (empty
environment values count as unset). For a file-based key, reuse the same
secret-file mount and path in the maintenance container.

With plain Docker, run a one-shot container over the same volume and the same
`WF_SECRET_KEY` — the key is derived from it, so a different secret produces a
database the server cannot open:

```bash
docker run --rm -v wealthfolio-data:/data -e WF_SECRET_KEY='<your-secret>' wealthfolio/wealthfolio:latest wealthfolio-server db encrypt
```

Expect `Database at /data/wealthfolio.db is now encrypted`. The command refuses
to run when there is no database at `WF_DB_PATH` instead of creating an empty
one, so a mistyped path or an unmounted volume is a clear error rather than a
silently empty database. Allow space for at least three additional
database-sized copies, plus WAL and filesystem headroom, on the volume while it
runs. Before replacement, the command requires free space for a rollback copy
plus 16 MiB; this check does not reserve space against other processes.

**4. Set the container requirement and restart.** After all profile conversions
succeed, set `WF_DB_REQUIRE_ENCRYPTION=1` in your deployment's environment file.
The shipped Compose configuration forwards it to the container. Then recreate
the service using the same `--env-file` and other deployment options:

```bash
docker compose up -d wealthfolio
```

With plain Docker a variable cannot be added to an existing container: remove it
with `docker rm wealthfolio` and re-run your original `docker run` line with
`-e WF_DB_REQUIRE_ENCRYPTION=1` appended. Calling `docker start` on the old
container instead leaves the variable unset, and the server will refuse to boot
against the now-encrypted database.

### Platform notes

**Unraid.** The Community Apps template runs the container as `--user=99:100`
(`nobody:users`) rather than the image default of `1000:1000`. The one-shot
conversion container must use the **same** user and the same appdata path, or
the files it creates — the converted database and the private `scratch/`
directory, which is created owner-only — end up owned by a user the server
cannot read or write:

```bash
docker run --rm --user=99:100 -v /mnt/user/appdata/wealthfolio:/data -e WF_SECRET_KEY='<your-secret>' wealthfolio/wealthfolio:latest wealthfolio-server db encrypt
```

Add `WF_DB_REQUIRE_ENCRYPTION` as a Variable in **Docker → wealthfolio → Edit**
afterwards. Note that Unraid's Console button execs into a _running_ container,
which is exactly what the conversion refuses to work against — run the command
above from the Unraid terminal instead, with the container stopped.

Raw appdata archives copy the database as-is; an encrypted archive needs the
original master key. Stop the container before making a file-level archive and
keep the key separately protected. To transfer data without that installation
key, create a
[password-protected portable export](backups.md#save-a-backup-and-export-it).

**Installs without Docker** (for example the Proxmox LXC from
community-scripts): the same two steps apply, minus the container. Stop the
service, run `wealthfolio-server db encrypt` directly as the same user the
service runs as, add `WF_DB_REQUIRE_ENCRYPTION=1` to the unit's environment (or
its `EnvironmentFile`), and start it again.

Builds from source now link SQLCipher against a vendored OpenSSL, which needs
`perl` and a C toolchain present at build time — worth knowing if you maintain
your own build script, since a missing `perl` fails the build rather than
degrading gracefully.

### Disable encryption on an existing installation

**1. Stop the server and close external SQLite tools.**

```bash
docker compose stop wealthfolio
```

**2. Back up the complete data directory** using the backup procedure above.
Keep the current master key; decryption requires it.

**3. Decrypt the database using the same volume and key configuration.**

```bash
docker compose run --rm wealthfolio wealthfolio-server db decrypt
```

If the installation has additional profiles, repeat with
`db decrypt --profile PROFILE_UUID` for each one before changing the global
startup flag. The same option works with the plain Docker command.

Wait for the command to succeed before changing the startup configuration. The
maintenance command can decrypt while the service configuration still has
`WF_DB_REQUIRE_ENCRYPTION=1`; that flag governs server startup.

**4. Set `WF_DB_REQUIRE_ENCRYPTION=0` in your deployment's environment file.**
If a custom Compose file or overlay hardcodes the flag to `"1"`, update that
mapping too. Then recreate the service using the same deployment options:

```bash
docker compose up -d wealthfolio
```

Confirm that **Settings → General → Database Encryption** reports encryption as
disabled. Removing the flag alone does not decrypt the file.

For plain Docker, stop the container and use the one-shot conversion command
above with `db decrypt` in place of `db encrypt`, preserving the same volume,
user, and master key. After success, recreate your server container using your
normal `docker run` command without `-e WF_DB_REQUIRE_ENCRYPTION=1`.

`db decrypt` keeps its encrypted pre-operation backup in `<data>/backups/`.
Previously encrypted backups remain encrypted and still require the original
master key. Keep the master key configured: the secrets vault still uses it even
when database encryption is disabled.

### If the server refuses to start

**It fails closed in both directions.** The server refuses to start if the
database is encrypted while `WF_DB_REQUIRE_ENCRYPTION` is unset, and if the
variable is set while the database is still plaintext. Neither state is silently
accepted: one would run a configuration you did not ask for, the other would
claim encryption the file does not have. In practice this error means you
completed one half of the change and not the other, and the message names the
command that finishes it.

Saved snapshots inherit the database's encryption at creation and retain it
after the live setting changes. An encrypted original requires its original
master key. **Export** creates a separate portable copy protected by its backup
password (or plaintext only when explicitly selected); see
[Backups and recovery](backups.md).

### Preserving the master key

**Master-key rotation is not currently supported.** Keep the same master-key
value across upgrades, restarts, and database encryption changes, whether
supplied through `WF_SECRET_KEY` or `WF_SECRET_KEY_FILE`.

The master key derives the session/JWT signing key, the `secrets.json`
encryption key, and the database key. Changing it does not automatically
re-encrypt the vault or database: existing credentials and encrypted data become
unreadable with the new key. The `db decrypt` and `db encrypt` commands convert
only the database; they do not rotate the vault key.

Keep a secure copy of the master key alongside your recovery plan. Restoring
`secrets.json` or an encrypted database backup requires the key that protected
that backup. Do not discard keys still needed by retained backups.

## Addon access to LAN services

Addon network requests (`ctx.api.network.request`) are blocked from private
addresses by default. The check applies to the addresses Wealthfolio resolves
and connects to; when a request goes through a configured HTTP proxy, the proxy
resolves the name and chooses the address, with HTTPS certificate validation
still applied. To let addons reach a service on your LAN or VPN, list its
hostname:

| Variable                         | Purpose                                                                                                                                                                                             |
| -------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `WF_ADDON_NETWORK_PRIVATE_HOSTS` | Comma-separated exact hostnames, e.g. `bank-broker.home.example`, whose addon requests may resolve to private addresses. Unset or empty keeps every private address blocked for direct connections. |

Entries are trimmed, lowercased and stripped of a trailing dot, and an
internationalised name is matched in its `xn--` form. Wildcards, IP literals and
entries with a port, user or path are ignored; list the name the service is
reached by. The variable is read at startup, so restart after changing it. The
desktop app reads the same variable from its environment.

A listed host may resolve to `10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`,
`100.64.0.0/10` (shared address space, used by carrier NAT and overlay VPNs),
`fc00::/7` and the deprecated `fec0::/10`. IPv6 forms that carry an IPv4 address
(IPv4-mapped, IPv4-compatible, IPv4-translated `::ffff:0:0/96`, NAT64
`64:ff9b::/96` and 6to4 `2002::/16`) follow the rules of the IPv4 address they
carry. Loopback, link-local (including the `169.254.169.254` metadata address),
the `fd00:ec2::254` and `100.100.100.200` metadata addresses, unspecified,
broadcast, documentation, `0.0.0.0/8`, benchmarking (`198.18.0.0/15`) and
reserved (`240.0.0.0/4`) addresses stay blocked, as do `localhost`,
`*.localhost` and `*.local` names. HTTPS and manifest declaration are still
required, and an installed addon still needs the user's approval of the host. An
addon loaded from a dev server into a debug build counts its declared hosts as
approved, as described in the addon API reference. A request to a listed host
that resolves to a private address connects directly to its checked private
addresses only, bypassing any configured HTTP proxy.

> **Upgrading:** earlier versions let addon requests reach `100.64.0.0/10`
> (including `100.100.100.200`), `fec0::/10`, `0.0.0.0/8`, `198.18.0.0/15` and
> `240.0.0.0/4`, and checked every IPv6 form that carries an IPv4 address
> (IPv4-mapped included) as plain IPv6. Answers in those IPv4 ranges and
> `fec0::/10` are now refused with the variable unset, and one such answer
> refuses the whole request. An IPv6 form is now judged by the IPv4 address it
> carries: one carrying a public address is still allowed, one carrying a
> private address is refused unless the name is listed, and one carrying a
> blocked address is refused for every host. Listing the name restores
> `100.64.0.0/10` (except `100.100.100.200`) and `fec0::/10` answers too. A
> listed name's private answers are reached only by a direct connection, so a
> service reachable only through a proxy can't be restored this way. The other
> ranges stay blocked for every host.

With Docker Compose, the shipped `compose.yml` passes the variable through from
`.env.docker`; after changing it, recreate the container with the Compose
command you deploy with, keeping its `-f` overlays (such as the key-file overlay
above), e.g. `docker compose --env-file .env.docker up -d`.

> **Security note:** listing a host lets any approved addon that declares it in
> `network.allowedHosts` reach that LAN service. Anyone who controls DNS for the
> listed name can point it at another private address. List only names you
> trust.

## Platform pointers

- [**Docker / Docker Compose**](https://wealthfolio.app/docs/guide/self-hosting):
  the canonical path. Full walkthrough on the website.
- [**Unraid**](./unraid/): install via Community Apps. The CA template is
  maintained at
  [`wealthfolio/wealthfolio-unraid`](https://github.com/wealthfolio/wealthfolio-unraid).
- [**Proxmox VE**](./proxmox/): LXC via community-scripts, Docker-in-LXC, or
  Docker VM.

## Building a Docker image with Connect

For optional Connect configuration in your own Docker image, see
[Wealthfolio Connect in source builds](../connect-source-builds.md#docker).
