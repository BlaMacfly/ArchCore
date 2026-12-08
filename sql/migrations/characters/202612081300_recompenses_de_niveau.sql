-- Récompenses de niveau de l'épisode 8 (leveluprewardtable.txt, world/level_reward.rs) : paliers déjà reçus par
-- chaque personnage, enregistrés avant la remise des objets pour qu'un palier ne soit jamais donné deux fois.
CREATE TABLE IF NOT EXISTS character_level_reward (
    character_id INT UNSIGNED      NOT NULL,
    level        SMALLINT UNSIGNED NOT NULL COMMENT 'palier de leveluprewardtable.txt',
    received_at  TIMESTAMP         NOT NULL DEFAULT CURRENT_TIMESTAMP,
    PRIMARY KEY (character_id, level),
    CONSTRAINT fk_level_reward_character FOREIGN KEY (character_id) REFERENCES characters (id) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4;
