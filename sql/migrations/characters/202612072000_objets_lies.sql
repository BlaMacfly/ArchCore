-- Objets liés à leur personnage par un MJ (`/create "nom" <TID> <quantité> 1`, items.rs) : ni échange, ni courrier,
-- ni vente aux enchères, ni entrepôt de guilde ; drapeaux de liaison envoyés au client.
ALTER TABLE character_items
    ADD COLUMN IF NOT EXISTS bound TINYINT NOT NULL DEFAULT 0 COMMENT 'objet lié par un MJ : ne quitte pas son personnage' AFTER in_use;
