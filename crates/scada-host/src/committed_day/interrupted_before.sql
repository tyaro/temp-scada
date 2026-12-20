SELECT 1 FROM sessions old JOIN session_evidence e USING(session_id)
JOIN recording_stopped_clocks w USING(session_id)
JOIN sessions n ON n.begin_commit=(SELECT MIN(begin_commit) FROM sessions WHERE begin_commit>old.begin_commit)
JOIN session_evidence ne ON ne.session_id=n.session_id
JOIN recording_activations a ON a.session_id=n.session_id AND a.commit_version=n.begin_commit
WHERE old.session_id=?1 AND old.state='interrupted' AND e.end_ms IS NULL
  AND w.begin_commit=old.begin_commit AND w.last_sequence=old.last_sequence
  AND old.begin_commit<w.witness_commit AND w.witness_commit<old.end_commit
  AND old.end_commit<n.begin_commit AND n.begin_commit<=(SELECT last_commit FROM store_meta WHERE singleton=1)
  AND w.clock_epoch=e.clock_epoch AND e.start_ms<=e.observed_frontier_ms
  AND e.observed_frontier_ms<=w.observed_ms AND w.observed_ms<?2
  AND ne.clock_epoch<>e.clock_epoch AND a.clock_epoch=ne.clock_epoch
  AND ne.start_ms BETWEEN w.observed_ms AND ?2
  AND json_extract(a.receipt_json,'$.start.atMs')=ne.start_ms
  AND json_extract(a.receipt_json,'$.start.clockEpoch')=ne.clock_epoch
  AND json_extract(a.receipt_json,'$.spec.sessionId')=n.session_id
  AND json_extract(a.receipt_json,'$.commitVersion')=n.begin_commit
  AND json_extract(a.request_json,'$.sessionId')=n.session_id
  AND json_extract(a.request_json,'$.start.atMs')=ne.start_ms
  AND json_extract(a.request_json,'$.start.clockEpoch')=ne.clock_epoch
  AND NOT EXISTS(SELECT 1 FROM commits c WHERE c.session_id=old.session_id
      AND (c.commit_version NOT BETWEEN old.begin_commit+1 AND w.witness_commit-1 OR c.sequence>old.last_sequence))
  AND NOT EXISTS(SELECT 1 FROM observations o WHERE o.session_id=old.session_id
      AND (o.clock_epoch<>e.clock_epoch OR o.sample_time_ms NOT BETWEEN e.start_ms AND e.observed_frontier_ms))
  AND NOT EXISTS(SELECT 1 FROM recording_gaps g WHERE g.session_id=old.session_id
      AND (g.clock_epoch<>e.clock_epoch OR g.from_ms<e.start_ms OR g.observed_at_ms>e.observed_frontier_ms
           OR g.commit_version NOT BETWEEN old.begin_commit+1 AND w.witness_commit-1))
