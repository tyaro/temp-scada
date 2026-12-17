-- The expired ranges of one series (?1) that overlap [?2, ?3), each checked
-- against its session and the completed job that last extended it.
SELECT max(e.from_ms,?2) AS from_ms, min(e.to_ms,?3) AS to_ms,
    CASE WHEN length(CAST(e.job_id AS BLOB)) BETWEEN 1 AND 64
        AND substr(e.job_id,1,1) GLOB '[A-Za-z0-9]'
        AND e.job_id NOT GLOB '*[^A-Za-z0-9._:-]*' AND instr(e.job_id,char(0))=0
        AND s.state IN ('closed','interrupted') AND e.deleted_records BETWEEN 1 AND s.last_sequence
        AND j.state='complete' AND e.to_ms<=j.cutoff_ms AND j.cutoff_ms<=?4
        AND j.begin_commit>0 AND j.begin_commit<j.completion_commit AND j.completion_commit<=?5
        AND j.last_step BETWEEN 1 AND 9007199254740991
        AND j.deleted_ticks BETWEEN 1 AND 9007199254740991
        AND j.deleted_observations BETWEEN j.deleted_ticks AND j.deleted_ticks*8
        AND latest.completed=1 AND latest.commit_version=j.completion_commit
        AND latest.deleted_ticks BETWEEN 0 AND 1024 AND latest.deleted_ticks<=j.deleted_ticks
        AND latest.deleted_observations BETWEEN latest.deleted_ticks AND latest.deleted_ticks*8
        AND latest.deleted_observations<=j.deleted_observations
    THEN 0 ELSE 1 END AS corrupt
FROM expired_ranges e
LEFT JOIN sessions s ON s.session_id=e.session_id
LEFT JOIN retention_jobs j ON j.job_id=e.job_id
LEFT JOIN retention_job_steps latest ON latest.job_id=j.job_id AND latest.step=j.last_step
WHERE e.series_id=?1 AND e.from_ms<?3 AND e.to_ms>?2
ORDER BY e.from_ms, e.session_id
