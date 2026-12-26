-- Rows go to one partition per range; every partition here lives in the PRIMARY filegroup.
CREATE PARTITION FUNCTION [<function_name, sysname, pf_ByYear>] (<column_type, , date>)
	AS RANGE RIGHT FOR VALUES (<boundaries, , '2025-01-01', '2026-01-01', '2027-01-01'>);
GO
CREATE PARTITION SCHEME [<scheme_name, sysname, ps_ByYear>]
	AS PARTITION [<function_name, sysname, pf_ByYear>] ALL TO ([PRIMARY]);
GO
