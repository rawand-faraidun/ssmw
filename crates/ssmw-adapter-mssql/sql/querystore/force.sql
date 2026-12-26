-- name: querystore.force
-- min_version: 13
-- engines: onprem, azure_db, azure_mi
-- scope: database (the [db].sys.sp_executesql hop)
-- permissions: ALTER on the database
-- params: @query_id bigint, @plan_id bigint, @force bit
-- result: none (errors when the plan doesn't belong to the query, or Query Store is read-only)
SET LOCK_TIMEOUT 5000;
IF @force = 1
	EXEC sys.sp_query_store_force_plan @query_id = @query_id, @plan_id = @plan_id;
ELSE
	EXEC sys.sp_query_store_unforce_plan @query_id = @query_id, @plan_id = @plan_id;
