-- End-to-end encrypted libraries (docs/design/cloud-e2ee.md §7). The service keeps these for the
-- devices and reads none of them: records and boxes are signed or sealed by the devices.

-- The account's device list: signed, hash-chained records (§5.3), appended at the end only.
CREATE TABLE IF NOT EXISTS key_log (
  user_id TEXT NOT NULL,
  seq INTEGER NOT NULL,
  body TEXT NOT NULL,              -- the record as the device wrote it (JSON, base64 inside)
  created_at INTEGER NOT NULL,
  PRIMARY KEY (user_id, seq)
);

-- The account root key, sealed to each recipient (a device, the recovery key, the password) per epoch.
CREATE TABLE IF NOT EXISTS key_boxes (
  user_id TEXT NOT NULL,
  epoch INTEGER NOT NULL,
  recipient TEXT NOT NULL,         -- the recipient's X-Wing key fingerprint
  box TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  PRIMARY KEY (user_id, epoch, recipient)
);

-- Each encrypted library's key per epoch, wrapped under the account root key.
CREATE TABLE IF NOT EXISTS library_keys (
  library_id TEXT NOT NULL,
  epoch INTEGER NOT NULL,
  box TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  PRIMARY KEY (library_id, epoch)
);

-- An encrypted library's name and counts, sealed (its `name` is empty); when its plaintext was let go of.
ALTER TABLE libraries ADD COLUMN meta TEXT;
ALTER TABLE libraries ADD COLUMN plaintext_purged_at INTEGER;
