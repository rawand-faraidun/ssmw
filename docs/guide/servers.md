# Servers

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../images/servers-dark.webp">
  <img src="../images/servers-light.webp" alt="The servers page: a card for each saved server">
</picture>

`localhost` means your machine even though SSMW runs in a container (it is sent to `host.docker.internal`; on
Linux add `--add-host=host.docker.internal:host-gateway`). Ports can be written `host:1433`, `host,1433` or in
the Port field.

Your saved servers appear as cards, grouped into **Favorites**, your folders, and **Servers**. A card shows the
server's version, its largest databases by name (sizes are in the server and database reports), whether it answers
(and how fast), and how many databases need a backup.

- **Click a card** to choose it: the panel beside the cards picks the login and the database, and connects. **Connect**
  on the card, or a double-click, connects at once with the default login. The same works on a database in the card.
- **Another login** in that panel adds a login to the chosen server without the whole form: only how to sign in, the
  login name and the password. **Add and connect** connects with it right away.
- The server opens in its own workspace with Object Explorer and a first query window. Connecting to a server that is
  open goes back to it instead of connecting twice.
- **New server** (and **Edit** in a card's menu) opens the form in that panel:
  - *Server address*: `host`, `host,port`, `host:port` or `host\instance` (`tcp:` prefix accepted). The
    desktop app on Windows also takes `(localdb)\MSSQLLocalDB` and named pipes (`np:host\instance`,
    `\\host\pipe\sql\query`).
  - *Environment*: Production / Staging / Test / Development, or a custom color. It colors the server everywhere, and
    actions on a production server ask first.
  - *Logins*: add as many as you need (e.g. `sa`, a read-only user, an Entra access token). Tick **Remember
    password** to store it encrypted on the SSMW server; otherwise you're asked when connecting. The **Default**
    login is used by a plain double-click.
  - *Sign in with*: a SQL Server login, [Microsoft Entra](#sign-in-with-microsoft-entra), or, in the desktop app, your
    [Windows account](#sign-in-with-your-windows-account).
  - *Advanced*: encryption (Mandatory, Strict/TDS 8.0, Optional), trust server certificate (test servers only),
    certificate host name, timeout, application name, read-only intent, multi-subnet failover.
  - **Test** connects once and shows the version and login.
- A card's menu (⋯ or right-click) has **Connect as**, **Duplicate…** (passwords aren't copied), **Favorite**,
  **Move to** a folder, **Share with** ([other accounts](accounts.md#share-a-server)), **Order**, and **Delete…**. You can also drag a card onto a folder's heading. **Connect all**
  on a heading opens every server in it.
- The cards stand by last use until you put them in an order of your own: drag one beside another (into another folder
  too), or **Order › Move up / Move down** in its menu. **Order › By last use** goes back.
- **New folder** makes a folder, also inside another one. The arrow beside a folder's name has **Edit…** (its name and
  the folder it is in), **New folder inside…**, **Move up / down** and **Delete…**; what a deleted folder held stays.
- **Search** and the environment buttons above the cards narrow them.
- **Export…** downloads `ssmw-connections.json` (no passwords) or, with a passphrase, an encrypted
  `ssmw-connections.ssmwbundle` that includes saved passwords — to move connections to another SSMW.
- **Import…** accepts SSMW JSON, SSMW bundles, and SSMS **Registered Servers** exports (`.regsrvr`). SSMS
  passwords can't be imported (Windows encrypts them for the SSMS user); you'll be asked for them on first connect.

Several servers can be open at the same time, each with its own Object Explorer and windows. **Disconnect** (in Object
Explorer's head or the File menu) closes one.

## Sign in with Microsoft Entra

For Azure SQL Database, Azure SQL Managed Instance, and SQL Server 2022 or later set up for Entra. **Sign in with** has:

- **Microsoft Entra, with MFA**: you sign in yourself, with whatever your company asks for. The desktop app opens the
  page of Microsoft Entra in your browser and goes on when you are back; **Use a code instead** signs in on another
  device. The web version always shows a code: open the page it names in any browser and type it there. *Account* fills in
  your name on that page. *Directory (tenant)* is only needed where you are a guest. With **Stay signed in**, SSMW keeps
  that you are signed in, encrypted, and asks again only when your company wants it.
- **Microsoft Entra service principal**: an application with its client ID, its directory and a client secret.
- **Microsoft Entra managed identity**: the identity Azure gave the computer, container or cluster SSMW runs on. Only
  where `SSMW_MANAGED_IDENTITY` is on ([variables](settings.md#variables-of-the-web-version)), because everybody who uses that SSMW gets it.
- **Microsoft Entra access token**: one you got elsewhere, such as with
  `az account get-access-token --resource https://database.windows.net/`. It lasts about an hour, and SSMW doesn't keep it.

A token of Entra lasts about an hour. SSMW fetches the next one by itself, so new windows open for as long as you stay
signed in. Microsoft's page may call SSMW *Microsoft Azure CLI*: that is the application Microsoft's own libraries use for
tools like this. Your company can use its own (`SSMW_ENTRA_CLIENT_ID`; in the app **Settings → Limits**). Servers in Azure
Government and Azure in China use the sign-in service there. Signing in with only the name and password of an Entra
account isn't offered: Microsoft is ending it.

## Sign in with your Windows account

The desktop app can sign in to SQL Server as the person who started it, without a password. The web version can't: there,
SSMW runs on another computer, under an account that is not yours. It can have
[a Windows account of its own](hosting.md#a-windows-account-for-ssmw), shared by everybody who uses it.

- **Windows**: choose **Windows account**. Nothing else is needed; new servers start with it.
- **macOS and Linux**: choose **Windows account (Kerberos ticket)**. SSMW uses the Kerberos ticket you have: get one
  with `kinit name@COMPANY.EXAMPLE` (`klist` shows it), or with your company's single sign-on. The Kerberos libraries
  must be installed (macOS has them; Debian and Ubuntu: `libgssapi-krb5-2`). Write the server by its full name, not
  its address: `sql1.company.example`.
