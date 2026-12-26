CREATE TABLE scanner_symbols (
  symbol TEXT PRIMARY KEY,
  mode TEXT NOT NULL CHECK (mode IN ('exempt','banned'))
);
