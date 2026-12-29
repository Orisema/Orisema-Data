-- Existing target credentials and connection ownership are deliberately untouched.
CREATE TABLE local_accounts (
    id UUID PRIMARY KEY,
    username TEXT NOT NULL UNIQUE CHECK (username ~ '^[a-z][a-z0-9._-]{2,31}$'),
    password_phc TEXT NOT NULL CHECK (password_phc LIKE '$argon2id$%'),
    is_admin BOOLEAN NOT NULL DEFAULT false,
    enabled BOOLEAN NOT NULL DEFAULT true,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- Keep the marker independent of the number of enabled administrators.
CREATE TABLE installation_state (
    singleton BOOLEAN PRIMARY KEY CHECK (singleton),
    initialized_at TIMESTAMPTZ
);
INSERT INTO installation_state (singleton) VALUES (true);

CREATE TABLE local_security_events (
    id UUID PRIMARY KEY,
    occurred_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    action TEXT NOT NULL,
    account_id UUID NOT NULL REFERENCES local_accounts(id)
);
