# SQL Server Agent and mail

## SQL Server Agent jobs

**Job Activity Monitor** on *SQL Server Agent* lists the jobs with their state, last and next run; choose one to see
its history, start it, start it at a chosen step (**Start at Step…**), stop it, or enable and disable it. **New Job…**
on the *Jobs* folder and **Properties** on a job (or in the monitor) open the Job page: the name, owner, category,
description and whether it is enabled; the steps (Transact-SQL, CmdExec, PowerShell and the other subsystems Agent
has), each with its database or proxy, what to do on success and on failure, retries and an output file, which can be
reordered (go-to targets follow the move) and the step the job starts with; the schedules, with a summary such as
*Every 2 weeks on Monday, Friday, at 02:00* (a schedule other jobs share says that changing it changes theirs); and
the notifications (e-mail or page an operator, the Windows event log, delete the job). The page warns about steps
nothing leads to and about a job that is running. **Apply** saves only what changed, in one transaction in msdb (a
step changed in place keeps its history), and refuses if someone changed the job or its schedules since the page read
it; **Open as script** shows the same batch. After a run, **Refresh** reads the job back, and keeps your edits when the
run changed nothing. Multiserver jobs are changed on their master server. Changing jobs needs an operator, and
sysadmin or `db_owner` in msdb on SQL Server's side; only sysadmin changes a job someone else owns, or a job's owner.

## Operators, alerts and proxies

**New Operator…**, **New Alert…** and **New Proxy…** on their folders under *SQL Server Agent*, and **Properties** on
one, open its page; **Delete…** asks first and deletes it in msdb.

- **Operator**: the name, whether it is enabled, its e-mail and pager e-mail names, the pager's hours on workdays,
  Saturday and Sunday, and the alerts and jobs that tell it.
- **Alert**: an error by its number or errors of a severity (in one database or any, with text the message must
  contain), or a performance counter rising above, falling below or becoming equal to a value; whether it is
  enabled, the job it starts, the operators it tells and how (e-mail, pager), the message sent too, and the wait
  between answers. WMI alerts are listed and deleted here but changed in a query window.
- **Proxy**: the credential it runs as, the subsystems job steps may run in it, who may use it (logins, server
  roles, msdb roles; sysadmin may use every proxy) and the job steps that run in it. Proxies need a Windows
  credential, so the folder is hidden on SQL Server on Linux and on Azure SQL Managed Instance.

Like the Job page, **Apply** runs the change in one transaction in msdb and **Open as script** shows it. The pages
need sysadmin on SQL Server's side (msdb's procedures for them take nobody else), and changing needs an operator.

## Database Mail

*Management › Database Mail* (not on Express) › **Configure Database Mail…** opens one page for it, for sysadmins:

- **State**: whether Database Mail is on (the `Database Mail XPs` option; **Turn on** sets it, showing the advanced
  options only for that) and whether its queue sends messages (**Start the queue** / **Stop the queue**; stopped,
  messages wait in it).
- **Accounts**: the SMTP servers it sends through — the sender's address and name, reply-to, server, port, SSL and
  how it signs in (anonymously, as SQL Server's service account, or with a user name and password). Saving runs on
  the server: the SMTP password never goes through a query window, and **Open as script** shows `<password>` in its
  place. The stored password stays unless a new one is typed; a new user name needs its password.
- **Profiles**: the accounts each one tries, in order, and whether it is public (every msdb user in
  `DatabaseMailUserRole` may send with it) and the default public profile.
- **Send a test e-mail** through a profile, **System parameters** (retries, the largest attachment, logging level, …),
  and the latest 100 messages and log lines.

Everything but an account runs as a script in a query window (**Open as script** shows it first); the page reads
itself again when you come back to it. What you were editing stays, also after **Refresh** or a refused run: an editor
closes once the server has its changes, or with **Cancel**.
SQL Server Agent's own mail profile (for its alerts and job notifications) isn't set here yet.
