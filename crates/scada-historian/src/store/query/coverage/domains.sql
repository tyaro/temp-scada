-- The recording domains of one series (?1) that can decide the coverage of
-- [?2, ?3). Sessions outside the window are not read, so the number of past
-- recordings does not limit a query.
--
-- A domain without an end masks the gaps of every other domain from its start
-- on. Of those only the two that start first can matter: the first masks all
-- that the later ones do, and the second stands in where the gap is the first
-- one's own. The sessions of the window's gaps are always read.
WITH member AS (
    SELECT m.session_id, m.segment_id, s.session_id AS known, s.begin_commit,
           e.session_id AS timed, e.start_ms, e.end_ms
    FROM session_members AS m
    LEFT JOIN sessions AS s ON s.session_id = m.session_id
    LEFT JOIN session_evidence AS e ON e.session_id = m.session_id
    WHERE m.series_id = ?1
),
chosen AS (
    -- A member without its session is reported as corrupt, never dropped.
    SELECT session_id FROM member WHERE known IS NULL
    UNION
    -- One untimed session is enough to leave the whole window unknown.
    SELECT session_id FROM (
        SELECT session_id FROM member WHERE known IS NOT NULL AND timed IS NULL
        ORDER BY begin_commit, session_id LIMIT 1
    )
    UNION
    SELECT session_id FROM member WHERE start_ms < ?3 AND end_ms > ?2
    UNION
    SELECT session_id FROM (
        SELECT session_id FROM member
        WHERE timed IS NOT NULL AND end_ms IS NULL AND start_ms < ?3
        ORDER BY start_ms, session_id LIMIT 2
    )
    UNION
    SELECT g.session_id FROM member JOIN recording_gaps AS g USING (session_id)
    WHERE g.from_ms < ?3 AND g.to_ms > ?2
)
SELECT s.session_id, s.spec_json, s.state, s.last_sequence, s.begin_commit, s.end_commit, m.segment_id,
       e.session_id AS evidence_id, e.clock_epoch, e.start_ms, e.observed_frontier_ms, e.end_ms, e.plan_id, e.plan_revision,
       p.members_json, p.created_commit, meta.last_commit, d.descriptor_json AS member_descriptor
FROM chosen
JOIN session_members AS m ON m.session_id = chosen.session_id AND m.series_id = ?1
LEFT JOIN sessions AS s ON s.session_id = m.session_id
LEFT JOIN session_evidence AS e ON e.session_id = s.session_id
LEFT JOIN recording_plans AS p ON p.plan_id = e.plan_id AND p.revision = e.plan_revision
LEFT JOIN segments AS d ON d.series_id = m.series_id AND d.segment_id = m.segment_id
CROSS JOIN store_meta AS meta
WHERE meta.singleton = 1
ORDER BY s.begin_commit, s.session_id
LIMIT 257
