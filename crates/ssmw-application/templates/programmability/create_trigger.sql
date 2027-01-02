-- Runs once per statement: `inserted` and `deleted` hold every row it changed.
CREATE OR ALTER TRIGGER [<schema_name, sysname, dbo>].[<trigger_name, sysname, Orders_Audit>]
ON [<schema_name, sysname, dbo>].[<table_name, sysname, Orders>]
AFTER <events, INSERT / UPDATE / DELETE, INSERT, UPDATE>
AS
BEGIN
	SET NOCOUNT ON;
	IF NOT EXISTS (SELECT 1 FROM inserted) AND NOT EXISTS (SELECT 1 FROM deleted)
		RETURN;

	<statement, , -- your statements>
END;
GO
