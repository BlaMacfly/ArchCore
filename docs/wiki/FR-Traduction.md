# Traduction française

ArchCore accompagne une traduction complète du jeu en français, côté client et côté serveur.

## Activer le français dans le client

Le client lit un entier dans `Launcher/LanguageInfo.txt`. La valeur **17** sélectionne le dossier
`Game/ini_fr`, qui contient 19 fichiers de textes. La valeur 5 correspond à l'anglais.

Les modèles d'objets viennent eux aussi du dossier de la langue : le client lit
`ini_fr/ItemTemplateAll.ini`, puis `ini_fr/ItemTemplateAll2.ini`, mais seulement si le premier a été
chargé. Sans `ItemTemplateAll.ini`, aucun objet n'existe côté client : l'inventaire et les boutiques
restent vides. Ce fichier manquait dans `ini_fr`, il a été copié depuis `Game/ini` (noms des objets
en anglais, à traduire). `archcore i18n apply` ne le supprime pas.

## Chaîne d'outils

1. `archcore i18n strings` liste ce qui reste en anglais dans `data/i18n/pending-en.json`.
2. Les traductions sont ajoutées à `data/i18n/fr.json`, la mémoire de traduction.
3. `archcore i18n apply` reconstruit `Game/ini_fr` à partir de la copie d'origine `ini_fr.orig`.
   Il rechiffre les fichiers en RC4 et les encode en Windows-1252, ce qui garde les accents.

Options de `archcore i18n apply` : `--dry` pour un essai sans écriture, `--ascii` pour retirer les accents.
L'outil repart toujours de `ini_fr.orig`, on peut donc le relancer autant de fois que nécessaire.

## Format de `fr.json`

```json
{
  "files": {
    "UI_1024X768.ini": { "1:Fabriquer": "1:Créer" },
    "uimessage.txt": { "ko:<texte coréen>": "<traduction>" }
  },
  "global": { "<texte exact>": "<traduction>" }
}
```

- La clé est le texte exact de la cellule dans `ini_fr.orig` : une colonne séparée par des tabulations,
  ou la valeur après `=`.
- Le préfixe `ko:` cible les textes restés en coréen (CP949 décodé).

## Côté serveur

Les titres des PNJ (« <Marchand> Darryl ») sont traduits au chargement avec
`data/i18n/npc-titles-fr.json`, selon `World.Language` : c'est la langue des joueurs qui n'en ont pas
choisi d'autre.

## Langues du serveur

Depuis le 2026-10-19, le serveur sert ses textes dans la **langue du joueur** : un client ArchRust l'annonce
par la capacité `language/1` des [[Extensions ArchRust|FR-Extensions-ArchRust]] (sélecteur dans la fenêtre
Options), le choix suit le compte (`account.language`), et un client d'origine reçoit la dernière langue du
compte, sinon `World.Language`. Les noms des PNJ et des monstres partent localisés dans les paquets de vue ;
les autres textes (quêtes, objets, compétences, régions) se demandent par `TEXT_REQUEST`.

### Langues retenues

ArchLord n'a jamais eu de client multilingue unique ; les langues proposées (table `language`) viennent de
l'histoire du jeu :

| Code | Langue | Pourquoi |
|---|---|---|
| `ko` | coréen | version d'origine, NHN Corée (bêta ouverte 2005, service 2006) |
| `en` | anglais | Codemasters, Amérique du Nord et Europe (octobre 2006), puis Webzen monde (2009-2014) ; langue du client de référence |
| `ja` | japonais | NHN Japan, portail Hangame, « ARCHLORD ~THE GRAND CROSS~ » (bêta ouverte 26 juillet 2007) |
| `zh-CN` | chinois simplifié | Shanda, « 霸王 », version chinoise annoncée en mars 2006 |
| `de`, `fr`, `es`, `pt-BR` | allemand, français, espagnol, portugais | client multilingue annoncé par Webzen en janvier 2010 ; Archlord 2 (2014) : anglais, allemand, français (équipe de localisation Webzen Dublin) |
| `tr`, `ru`, `pl` | turc, russe, polonais | communautés de serveurs privés (fils turcs sur DonanimHaber, client russe non officiel d'Archlord 2) ; désactivées par défaut (`enabled = 0`) |

Sources : [Wikipédia, ArchLord](https://en.wikipedia.org/wiki/ArchLord) (dates et éditeurs),
[Engadget, 14 janvier 2010](https://www.engadget.com/2010-01-14-archlord-announces-server-and-content-updates-for-2010.html)
(client multilingue allemand, français, espagnol, portugais),
[WorthPlaying, octobre 2009](https://worthplaying.com/article/2009/10/8/news/69161-webzen-expands-its-archlord-to-north-america-europe-adds-new-character-class/)
(Webzen hors Corée, Japon et Chine), [Webzen, Archlord 2](https://company.webzen.com/en/pr/pressview?page=5&seq=363)
(anglais, allemand, français), [Impress Game Watch, juillet 2007](https://game.watch.impress.co.jp/docs/20070720/on0720.htm)
et [Inside Games](https://www.inside-games.jp/article/2007/07/20/22175.html) (Japon, Hangame),
[17173, mars 2006](https://news.17173.com/content/2006-03-24/20060324104258614.shtml) (Chine, Shanda),
[DonanimHaber](https://forum.donanimhaber.com/archlord-private-server--46358974) (communauté turque).
Les versions japonaise et chinoise avaient leurs propres clients : seuls `ini` (anglais) et `ini_fr`
(français) existent dans le client de référence (`client_folder`).

### Tables

- `language` : code BCP 47, noms, niveau (1 version officielle, 2 client Webzen 2010, 3 communauté),
  dossier de textes du client, `enabled`, ordre d'affichage. Les langues désactivées ne sont pas proposées.
- `localized_text` : une ligne par (`kind`, `ref_id`, `lang`). `kind` : `npc_name` (`npc_spawn.id`),
  `monster_name` (TID), `item_name`, `item_desc` (TID), `quest_name`, `quest_desc` (TID), `skill_name`
  (TID), `region_name`, `npc_dialog` (réservé).
- `account.language` (base d'authentification) : dernier souhait du compte.

Repli d'un texte : langue demandée → langue de base (`fr-CA` → `fr`) → titres de PNJ traduits
(`npc-titles-<langue>.json`) → anglais → texte d'origine du client. Une ligne `en` sert aussi à corriger un
texte d'origine pour tout le monde.

### Remplir les textes

```bash
archcore db-init                 # crée language et localized_text, ajoute account.language
archcore i18n db fr              # 555 noms de PNJ depuis npc-titles-fr.json, et la mémoire data/i18n/fr.json
```

`i18n db <langue>` remplace les lignes de cette langue pour les sortes qu'il produit, à partir des titres de
PNJ (`npc_name`, `monster_name`) et des entrées `global` de `data/i18n/<langue>.json` dont la clé est
exactement un nom de quête, d'objet, de compétence ou de région. Les traductions saisies à la main pour
d'autres identifiants se font directement dans `localized_text` :

```sql
INSERT INTO localized_text (kind, ref_id, lang, text) VALUES ('quest_name', 5007, 'de', 'Erste Schritte')
  ON DUPLICATE KEY UPDATE text = VALUES(text);
```

Le serveur relit les tables au démarrage. Vérification sans le jeu : `archcore sim lang` (page
[[Outils|FR-Outils]]).

### Textes de Webzen qu'une langue n'a pas

Le client de Webzen (import `--webzen`, page [[Outils|FR-Outils]]) n'a pas tout traduit : 275 quêtes de la chaîne
Dragon Scion (TID 4232 à 4584) n'existent qu'en coréen (ou en partie en français dans le dossier `fr/`), des textes de
quêtes sont restés en anglais dans les quatre dossiers de langue, et 2 094 des 2 768 titres n'ont de description
qu'en anglais (le client d'Archonia ne traduit que les 674 titres qu'il partage avec Webzen, et aucun en portugais).
Les textes de quêtes restés en anglais sont de deux sortes : identiques à l'anglais (noms de quêtes, dialogues,
résumés : 2 904 en français, 2 703 en allemand, 8 349 en espagnol, 8 255 en portugais, traduits par ArchCore le
9 décembre 2026), ou variantes de l'anglais (entre guillemets, quelques mots changés : environ 5 500 dialogues dans
chacun des dossiers espagnol et portugais, 4 en français et en allemand). L'import reconnaît ces variantes à leurs
mots-outils anglais (`webzen::looks_english` : au moins deux, et trois fois plus que de mots-outils de la langue) et
ne les prend pas pour des traductions : ArchCore les a traduites le 10 décembre 2026 (5 497 textes en espagnol, 5 495
en portugais). Les courtes variantes, qui n'ont qu'un mot-outil anglais ou aucun, sont reconnues depuis le
10 décembre 2026 par `webzen::short_english` : aucun mot-outil de la langue, et soit les seuls mots de la cellule
anglaise (« "1. Prepare 4,000 Gold." », « Old map »), soit au moins un mot-outil anglais et les seuls mots du
vocabulaire anglais des quêtes (« The Book of Ashes ») ; les lieux (`Area`, `Location`) n'y sont pas soumis, et
« was », « will » et « not » ne comptent pas comme anglais en allemand. Les guillemets et apostrophes typographiques
coréens restés dans le texte occidental (« ¡¯ », « ¡° ») se lisent ' et ", et « ¡­ » des points de suspension
(environ 590 cellules en français, 260 en allemand). Ces textes ont été traduits le même jour (152 lignes en
français, 111 en allemand, 202 en espagnol, 198 en portugais) ; un nom de quête qui est le nom d'un objet reste en anglais.
ArchCore en garde une traduction **hors du dépôt** (données de jeu), un fichier par langue, chargée par l'import :

```bash
archcore import ../ArchCore/data/client-ini --server <tables EP8> --webzen <client Webzen>/app/ini --traductions ../data/traductions
```

Format (`<langue>.tsv`, UTF-8) : `sorte TID champ origine traduction`, séparés par des tabulations (tabulation échappée
en `\t`, saut de ligne en `\n`). La sorte est `quest` (colonne de `questtemplate.ini`), `title` (colonne de
`titlestringtable.txt`), `group` (nom d'un groupe de quêtes), `line` (ligne d'un texte du client, voir « Textes du
client » plus bas : TID 0, champ = fichier) ou `mob` (réplique de `mobdialog.txt` : TID = groupe ×
1000 + moment × 100 + rang ; champ = moment, `idle`, `attack`, `target`, `die`, `spawn`, `chase` ou `miss`). Les
répliques des monstres ne sont traduites qu'en français, allemand, espagnol et portugais : la discussion passe en
Windows-1252, le japonais et le chinois y gardent l'anglais. Le texte d'origine est celui que l'import range :
une traduction dont l'origine a changé est ignorée et signalée dans `data/import-webzen.log`. Une traduction ne
remplace jamais un texte que la langue a déjà ; dans `localized_text`, elle porte la source `archcore-traduction`,
pour pouvoir la distinguer des textes de Webzen (`webzen`) et des saisies à la main (`manual`), et la remplacer.

Conventions suivies : noms de PNJ, de monstres, d'objets, de lieux et de races en anglais dans toutes les langues
(comme Webzen et les tables du client) ; noms et catégories de titres en anglais (comme les 674 titres traduits par
Archonia), seules les conditions et les effets sont traduits ; balises de couleur (`<HFFFA7272>`), sauts de ligne
(`</n>`) et nombres intacts ; anglais en ASCII (dossier `ini`, CP949), accents gardés en français, allemand, espagnol
et portugais (Windows-1252) ; vouvoiement en français, « Ihr » en allemand, tutoiement en espagnol, « você » en
portugais. À l'export (`export-client-tables`), un dossier sans traduction propre (`ini_ja`, `ini_zh`) prend la
traduction anglaise d'une quête restée en coréen ; `ini_ko` garde le coréen.

### Textes du client

Les fichiers de textes du client sont complétés à l'export (`export-client-tables`, `tools/textes.rs`) dans chaque
dossier de langue du jeu (`ini_fr`, `ini_de`, `ini_es`, `ini_ja`, `ini_zh`) et dans `ini_pt` (portugais du Brésil : Archonia n'a pas ce
dossier ; l'export le crée et ArchRust le lit) : descriptions d'objets (`itemtooltipdesc.txt`), options d'objets
(`itemoptiontable.txt`), infobulles de compétences (`skilltooltip.txt`), répliques de PNJ (`npcdialog.txt`), messages
d'interface (`uimessage.txt`), messages de passage de niveau (`levelupmessage.txt`) et chaînes système (`sysstr.txt`).
Une cellule restée en anglais prend, dans cet ordre :

1. la traduction de Webzen de la même cellule, rangée par l'import (`client_table` `textes/<fichier>@<langue>`) :
   10 783 textes en français, 10 788 en allemand, 9 549 en espagnol, 9 575 en portugais ; les cellules que Webzen a
   laissées en anglais sont écartées ;
2. sinon la mémoire de traduction de la langue. Une cellule est découpée en lignes (séparées par `\n`) ; chaque ligne
   déjà traduite par Webzen, par Archonia ou par ArchCore est reprise partout où la même ligne anglaise revient, avec
   d'autres nombres s'il le faut (« HP +50 » sert aussi pour « HP +30 »). Les lignes d'ArchCore (sorte `line`) passent
   avant ; sinon la traduction la plus fréquente l'emporte. Une cellule n'est remplacée que si toutes ses lignes ont
   une traduction.

ArchCore a traduit le 10 décembre 2026 les lignes qu'aucune source n'avait (sorte `line`, hors dépôt) : 1 743 en
français, 1 734 en allemand, 1 698 en espagnol, 3 947 en portugais, noms d'objets gardés tels quels compris. Une
ligne dont les nombres diffèrent de l'anglais, ou ne sont pas dans le même ordre, est écartée (résumé de l'import,
`data/import-webzen.log`). À l'export, 5 019 cellules sont ainsi traduites dans `ini_fr`, 4 559 dans `ini_de`, 4 320
dans `ini_es` et 16 166 dans `ini_pt`. Restent en anglais, volontairement, environ 200 à 290 cellules de l'épisode 8
par langue : noms d'objets servant de description, noms de classes, commandes (`/join`), identifiants internes et
mots identiques dans la langue. L'en-tête, les colonnes de noms et les commandes ne bougent jamais.

Japonais et chinois (10 décembre 2026) : les cellules de `ini_ja` et `ini_zh` sont lues dans la page de code du
dossier (Shift-JIS, GBK) ; les lignes d'Archonia y nourrissent la mémoire. ArchCore a traduit les lignes restantes :
3 406 en japonais (`ja.tsv`) et 4 331 en chinois simplifié (`zh-CN.tsv`), en gardant les noms en anglais comme
Archonia, les nombres en chiffres de l'anglais tels quels, et en caractères les nombres que l'anglais écrit en
lettres (« three skills », « July 28 »). À l'export, 4 311 cellules sont traduites dans `ini_ja` et 6 232 dans
`ini_zh` ; restent en anglais 227 cellules en japonais et 139 en chinois (noms, commandes, identifiants).

Quêtes en japonais et en chinois (10 décembre 2026) : ArchCore a traduit tous les textes de quêtes, soit
27 232 textes de 3 235 quêtes par langue (lignes `quest` de `ja.tsv` et `zh-CN.tsv`). Les quêtes dont la source
est coréenne sont traduites depuis la traduction anglaise d'ArchCore, avec le texte coréen pour origine. Les noms
propres (PNJ, monstres, objets, lieux, races, classes) restent en anglais, comme dans la mémoire d'Archonia ;
« Gold » devient ゴールド et 金币, « Ascetic » 苦行者 en chinois. À l'export, `QuestTemplate.ini` est écrit en
Shift-JIS dans `ini_ja` et en GBK dans `ini_zh` ; les cellules restées en anglais sont des noms (zones, objets).

Textes restés en coréen (11 décembre 2026) : `ini/` lui-même garde 31 textes en coréen (messages de boutique, de PvP,
de couvre-feu, types de guilde, une réplique de PNJ, le libellé « Options »), copiés tels quels dans les dossiers de
langue. ArchCore les traduit dans les sept langues (lignes `line` dont le texte d'origine est le coréen, dans
`en.tsv` comme ailleurs). L'export traite `ini/` en dernier ; dans `ini_ja` et `ini_zh`, une cellule qui a les octets
d'un texte coréen d'`ini/` se lit en CP949, et `ini_pt`, fabriqué depuis `ini/`, garde ces cellules en CP949 au lieu
de les changer en « ? ». Les 616 noms d'objets qu'Archonia a laissés en coréen dans `ini_ja/itemdatatable.txt`
prennent le nom anglais de la base (`webzen::looks_korean` : une cellule restée en coréen d'un dossier ni coréen ni
chinois n'est pas une traduction). Restent en coréen, voulus : les noms de régions de `RegionTemplate.ini` (clés du
glossaire), les en-têtes de `npcdialog.txt` et les alias de commandes tapés au clavier coréen (`sysstr.txt`).

Dossiers de langue de Webzen : une cellule est lue en coréen (CP949) quand ses octets hauts forment surtout des
syllabes hangûl, même avec un « … » isolé au milieu ; sinon en Windows-1252. Des textes comme « ¡Descuento… »,
« Ändern » ou « Água » ne sont donc plus pris pour du coréen, et une réplique restée en coréen n'est plus prise pour
une traduction.

## Règles

- Garder les accents : le jeu les affiche correctement en Windows-1252.
- Ne jamais traduire les commandes de discussion (`/join`, `/party`…) ni les noms de lieux.
- Vérifier la longueur : un texte plus long que l'original peut déborder de sa fenêtre.
