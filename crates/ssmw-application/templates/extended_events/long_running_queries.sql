-- Statements, procedure statements and calls from applications that take longer than the threshold, kept in memory
-- (read them from the session's ring buffer). On Azure SQL Database: ON DATABASE instead of ON SERVER.
IF EXISTS (SELECT 1 FROM sys.server_event_sessions WHERE name = N'<session_name, sysname, long_queries>')
	DROP EVENT SESSION [<session_name, sysname, long_queries>] ON SERVER;
GO
CREATE EVENT SESSION [<session_name, sysname, long_queries>] ON SERVER
ADD EVENT sqlserver.sql_statement_completed (
	ACTION (sqlserver.database_name, sqlserver.client_app_name, sqlserver.username, sqlserver.sql_text)
	WHERE duration > <threshold_microseconds, bigint, 1000000>
),
ADD EVENT sqlserver.sp_statement_completed (
	ACTION (sqlserver.database_name, sqlserver.client_app_name, sqlserver.username, sqlserver.sql_text)
	WHERE duration > <threshold_microseconds, bigint, 1000000>
),
ADD EVENT sqlserver.rpc_completed (
	ACTION (sqlserver.database_name, sqlserver.client_app_name, sqlserver.username, sqlserver.sql_text)
	WHERE duration > <threshold_microseconds, bigint, 1000000>
)
ADD TARGET package0.ring_buffer (SET max_memory = 4096)
WITH (STARTUP_STATE = OFF);
GO
ALTER EVENT SESSION [<session_name, sysname, long_queries>] ON SERVER STATE = START;
GO
