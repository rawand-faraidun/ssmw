# Install

## Docker

```sh
docker run -d --name ssmw -p 127.0.0.1:8080:8080 -v ssmw-data:/data --add-host=host.docker.internal:host-gateway \
  rawandfaraidun/ssmw
```

Open <http://localhost:8080>. Nobody has to sign in at first, so keep the port on `127.0.0.1` as above. Before others can
reach SSMW, turn sign-in on:

```sh
docker run -d --name ssmw -p 127.0.0.1:8080:8080 -v ssmw-data:/data --add-host=host.docker.internal:host-gateway \
  -e SSMW_AUTH_MODE=local rawandfaraidun/ssmw
docker logs ssmw   # the link in it makes the first administrator
```

and put HTTPS in front of it ([HTTPS](hosting.md#https), [Behind a reverse proxy](hosting.md#behind-a-reverse-proxy)).

- The image is for `amd64` and `arm64`, holds nothing but SSMW, and runs as user 65532. It is also at
  `ghcr.io/rawand-faraidun/ssmw`.
- Tags: `latest`, a version such as `0.1.0` or `0.1`, and `edge` for what comes next. The same with `-kerberos` at the end
  is for [a Windows account of SSMW's own](hosting.md#a-windows-account-for-ssmw).
- `localhost` in SSMW means your computer, not the container.

## Docker Compose

[docker/compose.yml](../../docker/compose.yml) has SSMW and, if you want one to try it with, a SQL Server:

```sh
curl -fLO https://raw.githubusercontent.com/rawand-faraidun/ssmw/main/docker/compose.yml
docker compose up -d
# with a SQL Server: in SSMW it is the server `mssql`, login `sa`
MSSQL_SA_PASSWORD='<a password of your own>' docker compose --profile sqlserver up -d
```

## The program file

Without Docker, take the file for your system from the [releases](https://github.com/rawand-faraidun/ssmw/releases): Linux
(`x86_64`, `aarch64`, any distribution), macOS or Windows. It needs nothing else.

```sh
tar -xzf ssmw-0.1.0-linux-x86_64.tar.gz
cd ssmw-0.1.0-linux-x86_64
./ssmw                          # http://localhost:8080, data in ./.data
./ssmw serve --data-dir /var/lib/ssmw --bind 127.0.0.1:9000
./ssmw --help                   # every setting, also as a variable
```

`SHA256SUMS` beside the files has their sums, and `gh attestation verify <file> --repo rawand-faraidun/ssmw` shows that
GitHub built them from this source.

## The desktop app

From the [releases](https://github.com/rawand-faraidun/ssmw/releases) too:

| System | File | How |
|---|---|---|
| macOS 12 or later | `ssmw-desktop-…-macos-universal.dmg` | Open it and drag SSMW to *Applications* |
| Windows 10 or later | `ssmw-desktop-…-windows-x86_64.exe` | Run it. It installs for you alone and needs no administrator |
| Debian, Ubuntu 22.04 or later | `ssmw-desktop-…-linux-x86_64.deb` (`aarch64` too) | `sudo apt install ./ssmw-desktop-…-linux-x86_64.deb` |
| Other Linux | `ssmw-desktop-…-linux-x86_64.AppImage` (`aarch64` too) | `chmod +x` it and start it |

**Warnings at the first start.** The installers aren't signed with a certificate that Apple or Microsoft sells, so both
systems ask whether you mean it. Check the file against `SHA256SUMS-desktop` first.

- macOS says that it can't check SSMW. Close the message, open *System Settings › Privacy & Security*, and choose *Open
  Anyway* beside SSMW.
- Windows says *Windows protected your PC*: choose *More info*, then *Run anyway*.

The key to your saved passwords is in the system's keychain; after a new version, macOS may ask whether SSMW may use it. On
Linux that needs a keyring (GNOME Keyring, KWallet); without one the key is in a file that only you can read, and
SSMW says so.

## New versions

Settings and data stay, and are changed to the new version when it starts. Going back to an older one isn't supported: keep
[a copy](settings.md#where-the-data-is-and-a-copy-of-it) if you may want to.

- **Docker**: `docker pull rawandfaraidun/ssmw`, `docker rm -f ssmw`, and the same `docker run` as before. With Compose:
  `docker compose pull && docker compose up -d`.
- **Program file**: stop it, replace the file, start it.
- **Desktop app**: it looks for a newer version when it starts and says so; *Settings › About* installs it. You decide when.

## Uninstall

- **Docker**: `docker rm -f ssmw`; `docker volume rm ssmw-data` deletes its data too, with the saved servers.
- **Desktop app**: drag it to the trash (macOS), *Settings › Apps* (Windows), `sudo apt remove ssmw` (Debian, Ubuntu), or
  delete the AppImage. Your data stays in the [data folder](settings.md#settings-of-the-desktop-app) until you delete that.
