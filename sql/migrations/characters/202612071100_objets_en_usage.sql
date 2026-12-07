-- Objets Cash en cours d'utilisation à la sortie du monde (consumables.rs, « reprise ») : rallumés, costume remis et
-- effets reposés à l'entrée en jeu.
ALTER TABLE character_items
    ADD COLUMN IF NOT EXISTS in_use TINYINT NOT NULL DEFAULT 0 COMMENT 'objet Cash en cours d''utilisation à la sortie : repris à l''entrée' AFTER locked;
