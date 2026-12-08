-- Boutique des Shrines (épisode 8) : les listes de vente payées en charisme et en Shrine Coins (armes Lumen, armures
-- Amento, élixirs) n'ont aucun vendeur dans les données ; ArchCore les confie aux PNJ « Event » des quatre villes de
-- race, qui n'avaient qu'un dialogue vide. Chacun vend les listes de sa race et les élixirs (443), réduites par « Race »
-- aux objets que la race peut porter ; les Dragon Scions, sans liste d'armures à eux, prennent les leurs dans celle de
-- toutes les armures (433). Plusieurs « Template » s'enchaînent dans l'ordre (world/npc_trade.rs).
--   516 <Anchorville> Event (humains, race 1) : armes 435, armures 436
--   517 <Golundo> Event (orcs, race 2) : armes 437, armures 438
--   518 <Norine> Event (elfes de lune, race 3) : armes 439, armures 440
--   519 <Cien> Event (Dragon Scions, race 4) : armes 441, armures 433
-- La fonction 9 s'ajoute avant « EnumEnd », une seule fois : le fichier se rejoue sans rien doubler.
UPDATE npc_spawn n
JOIN (
  SELECT 516 AS id, 426 AS tid, '435' AS weapons, '436' AS armours, '1' AS race
  UNION ALL SELECT 517, 426, '437', '438', '2'
  UNION ALL SELECT 518, 426, '439', '440', '3'
  UNION ALL SELECT 519, 426, '441', '433', '4'
) s ON s.id = n.id AND s.tid = n.tid
SET n.raw = JSON_ARRAY_INSERT(n.raw,
  CONCAT('$[', JSON_LENGTH(n.raw) - 1, ']'), JSON_ARRAY('Function', '9'),
  CONCAT('$[', JSON_LENGTH(n.raw), ']'), JSON_ARRAY('EventID', '0'),
  CONCAT('$[', JSON_LENGTH(n.raw) + 1, ']'), JSON_ARRAY('CondStart', '0'),
  CONCAT('$[', JSON_LENGTH(n.raw) + 2, ']'), JSON_ARRAY('CondEnd', '0'),
  CONCAT('$[', JSON_LENGTH(n.raw) + 3, ']'), JSON_ARRAY('NPCTradeStart', '0'),
  CONCAT('$[', JSON_LENGTH(n.raw) + 4, ']'), JSON_ARRAY('Template', s.weapons),
  CONCAT('$[', JSON_LENGTH(n.raw) + 5, ']'), JSON_ARRAY('Template', s.armours),
  CONCAT('$[', JSON_LENGTH(n.raw) + 6, ']'), JSON_ARRAY('Template', '443'),
  CONCAT('$[', JSON_LENGTH(n.raw) + 7, ']'), JSON_ARRAY('Race', s.race),
  CONCAT('$[', JSON_LENGTH(n.raw) + 8, ']'), JSON_ARRAY('NPCTradeEnd', '0'))
WHERE JSON_VALUE(n.raw, CONCAT('$[', JSON_LENGTH(n.raw) - 1, '][0]')) = 'EnumEnd'
  AND JSON_COMPACT(n.raw) NOT LIKE '%["Function","9"]%';
