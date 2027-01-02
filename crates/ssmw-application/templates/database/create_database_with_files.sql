-- Create a database with its data and log files where you choose (folders on the server, ending with their
-- separator: D:\Data\ or /data/). Left empty, a folder is the server's default.
DECLARE @data nvarchar(260) = N'<data_folder, nvarchar(260),>', @log nvarchar(260) = N'<log_folder, nvarchar(260),>';
IF @data = N'' SET @data = CAST(SERVERPROPERTY('InstanceDefaultDataPath') AS nvarchar(260));
IF @log = N'' SET @log = CAST(SERVERPROPERTY('InstanceDefaultLogPath') AS nvarchar(260));
DECLARE @sql nvarchar(max) = N'CREATE DATABASE [<database_name, sysname, SampleDb>]
ON PRIMARY (
	NAME = N''<database_name, sysname, SampleDb>'',
	FILENAME = N''' + REPLACE(@data, N'''', N'''''') + N'<database_name, sysname, SampleDb>.mdf'',
	SIZE = <data_size, , 64MB>,
	FILEGROWTH = <data_growth, , 64MB>
)
LOG ON (
	NAME = N''<database_name, sysname, SampleDb>_log'',
	FILENAME = N''' + REPLACE(@log, N'''', N'''''') + N'<database_name, sysname, SampleDb>_log.ldf'',
	SIZE = <log_size, , 64MB>,
	FILEGROWTH = <log_growth, , 64MB>
);';
EXEC (@sql);
GO
