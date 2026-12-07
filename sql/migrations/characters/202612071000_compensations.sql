-- Compensations de compte (AgpmLogin ops 17 à 19, boutons CTL_BTN_COMPEN de l'écran de sélection) : objets offerts au
-- compte, que le joueur attribue à l'un de ses personnages avant d'entrer en jeu ; ils lui sont donnés à son arrivée.
-- `items` : jusqu'à 10 objets « TID:quantité » séparés par des virgules (format lu par le client). `kind` 3 ou 4 :
-- réservée au personnage `character_name`, sinon à n'importe lequel du compte.
CREATE TABLE IF NOT EXISTS account_compensation (
  id                     INT UNSIGNED   NOT NULL AUTO_INCREMENT,
  account_id             INT UNSIGNED   NOT NULL,
  kind                   INT            NOT NULL DEFAULT 0,
  character_name         VARCHAR(48)    NOT NULL DEFAULT '',
  items                  VARCHAR(99)    NOT NULL,
  description            VARCHAR(200)   NOT NULL DEFAULT '',
  chosen_character_id    INT UNSIGNED   NULL COMMENT 'personnage choisi, posé à l''entrée dans le monde',
  granted_at             TIMESTAMP      NULL,
  created_at             TIMESTAMP      NOT NULL DEFAULT CURRENT_TIMESTAMP,
  PRIMARY KEY (id),
  KEY ix_compensation_account (account_id, granted_at),
  KEY ix_compensation_chosen (chosen_character_id, granted_at)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4;
