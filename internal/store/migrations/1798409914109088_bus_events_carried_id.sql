ALTER TABLE bus_events ADD COLUMN carried_id TEXT;
CREATE UNIQUE INDEX idx_bus_events_carried_id ON bus_events(carried_id) WHERE carried_id IS NOT NULL;
