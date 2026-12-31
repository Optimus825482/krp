-- Canlı 15 dk "+%1'e ulaşma" modeli (fast_rise_live, 148 özellik) tahmini.
ALTER TABLE opportunity_scans
    ADD COLUMN IF NOT EXISTS pred_rise15 DOUBLE PRECISION NOT NULL DEFAULT 0;
