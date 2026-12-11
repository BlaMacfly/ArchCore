# French translation

ArchCore comes with a full French translation of the game, on both the client and the server side.

## Enable French in the client

The client reads an integer from `Launcher/LanguageInfo.txt`. The value **17** selects the
`Game/ini_fr` folder, which holds 19 text files. The value 5 is English.

Item templates also come from the language folder: the client reads `ini_fr/ItemTemplateAll.ini`,
then `ini_fr/ItemTemplateAll2.ini`, but only if the first one loaded. Without `ItemTemplateAll.ini`,
no item exists on the client side: the inventory and the shops stay empty. This file was missing from
`ini_fr` and was copied from `Game/ini` (item names in English, to be translated). `archcore i18n apply`
does not delete it.

## Tool chain

1. `archcore i18n strings` lists what is still in English in `data/i18n/pending-en.json`.
2. Translations are added to `data/i18n/fr.json`, the translation memory.
3. `archcore i18n apply` rebuilds `Game/ini_fr` from the original copy `ini_fr.orig`.
   It re-encrypts the files with RC4 and encodes them in Windows-1252, which keeps accents.

`archcore i18n apply` options: `--dry` for a trial without writing, `--ascii` to strip accents.
The tool always starts from `ini_fr.orig`, so it can be run again as often as needed.

## `fr.json` format

```json
{
  "files": {
    "UI_1024X768.ini": { "1:Fabriquer": "1:Créer" },
    "uimessage.txt": { "ko:<Korean text>": "<translation>" }
  },
  "global": { "<exact text>": "<translation>" }
}
```

- The key is the exact text of the cell in `ini_fr.orig`: a tab-separated column, or the value
  after `=`.
- The `ko:` prefix targets texts left in Korean (decoded CP949).

## Server side

NPC titles ("<Merchant> Darryl") are translated on load with `data/i18n/npc-titles-fr.json`,
according to `World.Language`: the language of players who chose no other.

## Server languages

Since 2026-10-19 the server serves its texts in the **player's language**: an ArchRust client announces it
through the `language/1` capability of the [[ArchRust extensions|EN-ArchRust-extensions]] (selector in the
Options window), the choice follows the account (`account.language`), and an original client gets the
account's last language, otherwise `World.Language`. NPC and monster names leave localized in view packets;
other texts (quests, items, skills, regions) are fetched with `TEXT_REQUEST`.

### Languages kept

ArchLord never had a single multi-language client; the offered languages (`language` table) come from the
game's history:

| Code | Language | Why |
|---|---|---|
| `ko` | Korean | original version, NHN Korea (open beta 2005, service 2006) |
| `en` | English | Codemasters, North America and Europe (October 2006), then Webzen worldwide (2009-2014); language of the reference client |
| `ja` | Japanese | NHN Japan, Hangame portal, "ARCHLORD ~THE GRAND CROSS~" (open beta 26 July 2007) |
| `zh-CN` | Simplified Chinese | Shanda, "霸王", Chinese version announced in March 2006 |
| `de`, `fr`, `es`, `pt-BR` | German, French, Spanish, Portuguese | multi-language client announced by Webzen in January 2010; Archlord 2 (2014): English, German, French (Webzen Dublin localisation team) |
| `tr`, `ru`, `pl` | Turkish, Russian, Polish | private-server communities (Turkish threads on DonanimHaber, unofficial Russian Archlord 2 client); disabled by default (`enabled = 0`) |

Sources: [Wikipedia, ArchLord](https://en.wikipedia.org/wiki/ArchLord) (dates and publishers),
[Engadget, 14 January 2010](https://www.engadget.com/2010-01-14-archlord-announces-server-and-content-updates-for-2010.html)
(German, French, Spanish, Portuguese client),
[WorthPlaying, October 2009](https://worthplaying.com/article/2009/10/8/news/69161-webzen-expands-its-archlord-to-north-america-europe-adds-new-character-class/)
(Webzen outside Korea, Japan and China), [Webzen, Archlord 2](https://company.webzen.com/en/pr/pressview?page=5&seq=363)
(English, German, French), [Impress Game Watch, July 2007](https://game.watch.impress.co.jp/docs/20070720/on0720.htm)
and [Inside Games](https://www.inside-games.jp/article/2007/07/20/22175.html) (Japan, Hangame),
[17173, March 2006](https://news.17173.com/content/2006-03-24/20060324104258614.shtml) (China, Shanda),
[DonanimHaber](https://forum.donanimhaber.com/archlord-private-server--46358974) (Turkish community).
The Japanese and Chinese versions had their own clients: only `ini` (English) and `ini_fr` (French) exist
in the reference client (`client_folder`).

### Tables

- `language`: BCP 47 code, names, tier (1 official version, 2 Webzen 2010 client, 3 community), client
  text folder, `enabled`, display order. Disabled languages are not offered.
- `localized_text`: one row per (`kind`, `ref_id`, `lang`). `kind`: `npc_name` (`npc_spawn.id`),
  `monster_name` (TID), `item_name`, `item_desc` (TID), `quest_name`, `quest_desc` (TID), `skill_name`
  (TID), `region_name`, `npc_dialog` (reserved).
- `account.language` (auth database): the account's last wish.

Text fallback: requested language → base language (`fr-CA` → `fr`) → translated NPC titles
(`npc-titles-<language>.json`) → English → the client's original text. An `en` row also corrects an
original text for everyone.

### Filling the texts

```bash
archcore db-init                 # creates language and localized_text, adds account.language
archcore i18n db fr              # 555 NPC names from npc-titles-fr.json, plus the data/i18n/fr.json memory
```

`i18n db <language>` replaces that language's rows for the kinds it produces, from the NPC titles
(`npc_name`, `monster_name`) and from the `global` entries of `data/i18n/<language>.json` whose key is
exactly a quest, item, skill or region name. Hand-written translations for other identifiers go straight
into `localized_text`:

```sql
INSERT INTO localized_text (kind, ref_id, lang, text) VALUES ('quest_name', 5007, 'de', 'Erste Schritte')
  ON DUPLICATE KEY UPDATE text = VALUES(text);
```

The server reads the tables at startup. Check without the game: `archcore sim lang` ([[Tools|EN-Tools]]
page).

### Webzen texts a language lacks

The Webzen client (`--webzen` import, [[Tools|EN-Tools]] page) did not translate everything: 275 quests of the Dragon
Scion chain (TIDs 4232 to 4584) only exist in Korean (or partly in French in the `fr/` folder), quest texts were left
in English in the four language folders, and 2,094 of the 2,768 titles only have an English description
(Archonia's client only translates the 674 titles it shares with Webzen, and none in Portuguese).
Quest texts left in English come in two kinds: identical to the English (quest names, dialogs, summaries: 2,904 in
French, 2,703 in German, 8,349 in Spanish, 8,255 in Portuguese, translated by ArchCore on 9 December 2026), or English
variants (in quotes, a few words changed: about 5,500 dialogs in each of the Spanish and Portuguese folders, 4 in
French and German). The import recognizes these variants by their English function words (`webzen::looks_english`:
at least two, and three times more than the language's function words) and does not take them as translations;
ArchCore translated them on 10 December 2026 (5,497 texts in Spanish, 5,495 in Portuguese). Short variants, with a
single English function word or none, are recognized since 10 December 2026 by `webzen::short_english`: no function
word of the language, and either only words of the English cell (`"1. Prepare 4,000 Gold."`, "Old map") or at least
one English function word and only words of the English quest vocabulary ("The Book of Ashes"); places (`Area`,
`Location`) are not subject to it, and "was", "will" and "not" do not count as English in German. Korean
typographic quotes and apostrophes left in Western text ("¡¯", "¡°") are read as ' and ", and "¡­" as an ellipsis
(about 590 cells in French, 260 in German). These texts were translated the same day (152 lines in French, 111 in German, 202 in Spanish, 198 in Portuguese); a quest
name that is an item name stays in English. ArchCore keeps a
translation of them **outside the repository** (game data), one file per language, loaded by the import:

```bash
archcore import ../ArchCore/data/client-ini --server <EP8 tables> --webzen <Webzen client>/app/ini --traductions ../data/traductions
```

Format (`<language>.tsv`, UTF-8): `kind TID field original translation`, tab-separated (tab escaped as `\t`, line
break as `\n`). The kind is `quest` (`questtemplate.ini` column), `title` (`titlestringtable.txt` column), `group`
(quest group name), `line` (a line of a client text, see "Client texts" below: TID 0, field = file) or `mob`
(`mobdialog.txt` line: TID = group × 1000 + moment × 100 + rank; field = moment, `idle`,
`attack`, `target`, `die`, `spawn`, `chase` or `miss`). Monster speech is only translated into French, German, Spanish
and Portuguese: chat goes through Windows-1252, where Japanese and Chinese keep the English. The original text is the one the import stores: a translation whose original changed is ignored
and reported in `data/import-webzen.log`. A translation never replaces a text the language already has; in
`localized_text` it carries the `archcore-traduction` source, so it can be told apart from Webzen texts (`webzen`) and
hand-written ones (`manual`), and replaced.

Conventions: NPC, monster, item, place and race names in English in every language (like Webzen and the client
tables); title names and categories in English (like the 674 titles Archonia translated), only conditions and effects
are translated; color tags (`<HFFFA7272>`), line breaks (`</n>`) and numbers untouched; English in ASCII (`ini` folder,
CP949), accents kept in French, German, Spanish and Portuguese (Windows-1252); formal "vous" in French, "Ihr" in
German, "tú" in Spanish, "você" in Portuguese. On export (`export-client-tables`), a folder without its own
translation (`ini_ja`, `ini_zh`) takes the English translation of a quest left in Korean; `ini_ko` keeps Korean.

### Client texts

The client text files are completed on export (`export-client-tables`, `tools/textes.rs`) in every language folder of
the game (`ini_fr`, `ini_de`, `ini_es`, `ini_ja`, `ini_zh`) and in `ini_pt` (Brazilian Portuguese: Archonia lacks this folder; the export
creates it and ArchRust reads it): item descriptions (`itemtooltipdesc.txt`), item options (`itemoptiontable.txt`),
skill tooltips (`skilltooltip.txt`), NPC lines (`npcdialog.txt`), interface messages (`uimessage.txt`), level-up
messages (`levelupmessage.txt`) and system strings (`sysstr.txt`). A cell left in English takes, in this order:

1. Webzen's translation of the same cell, stored by the import (`client_table` `textes/<file>@<language>`): 10,783
   texts in French, 10,788 in German, 9,549 in Spanish, 9,575 in Portuguese; cells Webzen left in English are dropped;
2. otherwise the language's translation memory. A cell is split into lines (separated by `\n`); every line already
   translated by Webzen, Archonia or ArchCore is reused wherever the same English line comes back, with other numbers
   if needed ("HP +50" also serves "HP +30"). ArchCore lines (kind `line`) come first; otherwise the most frequent
   translation wins. A cell is only replaced when all its lines have a translation.

On December 10, 2026 ArchCore translated the lines no source had (kind `line`, outside the repository): 1,743 in
French, 1,734 in German, 1,698 in Spanish, 3,947 in Portuguese, item names kept as they are included. A line whose
numbers differ from the English one, or are not in the same order, is dropped (import summary,
`data/import-webzen.log`). On export, 5,019 cells are thus translated in `ini_fr`, 4,559 in `ini_de`, 4,320 in
`ini_es` and 16,166 in `ini_pt`. About 200 to 290 Episode 8 cells per language stay in English on purpose: item names
used as descriptions, class names, commands (`/join`), internal identifiers and words that are the same in the
language. The header, name columns and commands never change.

Japanese and Chinese (December 10, 2026): `ini_ja` and `ini_zh` cells are read in the folder's code page
(Shift-JIS, GBK); Archonia's lines there feed the memory. ArchCore translated the remaining lines: 3,406 in Japanese
(`ja.tsv`) and 4,331 in Simplified Chinese (`zh-CN.tsv`), keeping names in English like Archonia, the English
numbers written in digits as they are, and numbers the English spells out ("three skills", "July 28") in
characters. On export, 4,311 cells are translated in `ini_ja` and 6,232 in `ini_zh`; 227 cells stay in English in
Japanese and 139 in Chinese (names, commands, identifiers).

Quests in Japanese and Chinese (December 10, 2026): ArchCore translated every quest text, 27,232 texts from 3,235
quests per language (`quest` rows of `ja.tsv` and `zh-CN.tsv`). Quests whose source is Korean are translated from
ArchCore's English translation, with the Korean text as the original. Proper names (NPCs, monsters, items, places,
races, classes) stay in English, as in Archonia's memory; "Gold" becomes ゴールド and 金币, "Ascetic" 苦行者 in
Chinese. On export, `QuestTemplate.ini` is written in Shift-JIS in `ini_ja` and GBK in `ini_zh`; the cells left in
English are names (areas, items).

Texts left in Korean (December 11, 2026): `ini/` itself keeps 31 texts in Korean (shop, PvP and curfew messages, guild
types, one NPC line, the "Options" label), copied as they are into the language folders. ArchCore translates them in
all seven languages (`line` rows whose original is the Korean text, in `en.tsv` as elsewhere). The export handles
`ini/` last; in `ini_ja` and `ini_zh`, a cell with the bytes of a Korean text of `ini/` is read as CP949, and
`ini_pt`, built from `ini/`, keeps those cells in CP949 instead of turning them into "?". The 616 item names Archonia
left in Korean in `ini_ja/itemdatatable.txt` take the English name from the database (`webzen::looks_korean`: a cell
left in Korean in a folder that is neither Korean nor Chinese is not a translation). Intentionally left in Korean:
region names of `RegionTemplate.ini` (glossary keys), the `npcdialog.txt` headers and the command aliases typed on a
Korean keyboard (`sysstr.txt`).

Webzen language folders: a cell is read as Korean (CP949) when its high bytes mostly form hangul syllables, even with
an isolated "…" in the middle; otherwise as Windows-1252. Texts such as "¡Descuento…", "Ändern" or "Água" are thus no
longer taken for Korean, and a line left in Korean is no longer taken for a translation.

## Rules

- Keep accents: the game displays them correctly in Windows-1252.
- Never translate chat commands (`/join`, `/party`…) or place names.
- Watch the length: a text longer than the original can overflow its window.
