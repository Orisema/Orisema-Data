-- Single trusted workstation. Only the CLI can explicitly assign the entire inventory.
CREATE TABLE local_inventory_operator (
    singleton BOOLEAN PRIMARY KEY DEFAULT true CHECK (singleton),
    account_id UUID NOT NULL UNIQUE REFERENCES local_accounts(id)
);
