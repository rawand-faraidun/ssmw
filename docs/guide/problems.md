# When something fails

| You see | It means | What helps |
|---|---|---|
| *Server not found*, *cannot connect* | Nothing answers at that address | Is SQL Server started, TCP/IP on, the port open in the firewall? A named instance (`host\name`) needs the SQL Server Browser service (UDP 1434), or give the port instead |
| … *SSMW runs in a container, where `localhost` is the container itself* | The container has no way to your computer | Start it with `--add-host=host.docker.internal:host-gateway` |
| *Certificate not trusted* | The server made its certificate itself | For your own test server: **Trust it and test again**. Else give the server a real one, or *Host name in certificate* if it is made out to another name |
| *Could not encrypt the connection* | The server is too old for TLS 1.2, or has it turned off | Update SQL Server |
| *Login failed (error 18456)* | SQL Server refused the login | Name and password; is SQL Server sign-in allowed (*Properties › Security*), the login enabled, its default database online? The server's error log says which |
| *signing in with the Windows account failed* | No Kerberos ticket, or none for this server | `klist`; `kinit name@COMPANY.EXAMPLE`; use the server's full name |
| *… is not in SSMW_ALLOWED_TARGETS* | SSMW may not reach that server | An administrator adds it |
| *another SSMW is running on …* | Two programs on one data folder | Stop the other, or give this one a folder of its own |
| SSMW doesn't start and names the vault key | The data was made with another key | Start it with the right `SSMW_SECRET_KEY` or `secret.key`. There is no way around it |
| *Disconnected · retrying…* in the status bar | The page lost SSMW | Wait: open transactions are [kept for five minutes](first-steps.md#when-the-connection-to-ssmw-drops). Behind a proxy: does it pass WebSockets on `/ws`? |
| The page stays empty or says it is from another build | An old page in the browser's memory | Load it again |
| Folders are empty, pages say that a permission is missing | The login may not see it | The page names the permission; *Permissions* on the server or database gives it |
| No browser notifications | They need HTTPS or `localhost`, and your permission | The lock beside the address |
| The administrator's password is lost | | `docker exec -it ssmw /ssmw admin reset-password <user>` prints a new one |

SSMW's log says more: `docker logs ssmw`, or `ssmw.log` in the desktop app's data folder. It holds no passwords. Something is wrong
in SSMW itself? [Report it](https://github.com/rawand-faraidun/ssmw/issues), with the version (*Help*) and what you did.
