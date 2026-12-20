# Tools

Every tool is a subcommand of the `archcore` executable (see [[Installation|EN-Installation]]). Run
them from the repository root; they read `config/auth.conf` and `config/world.conf`, or those of the folder
named by `ARCHCORE_CONF_DIR` (see [[Configuration|EN-Configuration]]).

| Command | Role |
|---|---|
| `archcore config migrate <archcore.json> [folder] [--force]` | Converts a former JSON configuration into `auth.conf` and `world.conf` |
| `archcore db-init [--account name pass [gm]]` | Creates the databases, replays the baseline and applies the missing migrations; with `--account`, creates or updates an account |
| `archcore db-check` | Read-only consistency check: schema versions, references between databases, identifier ranges; exits with an error on a serious anomaly (see [[Database\|EN-Database]]) |
| `archcore decrypt [source] [destination]` | Decrypts `Game/ini` (RC4, MD5("1111")) into `data/client-ini` |
| `archcore import [folder] [--server folder] [--webzen folder [--traductions folder]]` | Imports into `archcore_world` the episode 8 values (original server tables, `--server` or `data/server-ini`, required) with the names, visuals and purely client tables of `data/client-ini` (CP949 → UTF-8, see "Episode 8 values" below), the ground height from the Game folder's `world/b*x.ma2` (`map_height`, a few minutes), monster spawns, drops and the server map; with `--webzen`, quests, experience curve, titles, masteries and tips of the official Webzen client (see "Webzen source"); with `--traductions`, ArchCore's translations of the Webzen texts a language lacks (see "ArchCore translations"); finally applies the `content/*.sql` content layer, records each source in `import_run` and prints the summary of rows kept and dropped per table |
| `archcore export-client-tables <folder> [--game folder]` | Writes the value tables from the world database in the client format, for ArchRust (see "Export for the client") |
| `archcore migrate-ep8 [--apply \| --restore n]` | Report, then migration of existing characters to the episode 8 values (see "Character migration") |
| `archcore content` | Applies the `content/*.sql` content layer to the world database again, without reimporting (see [[Database\|EN-Database]]) |
| `archcore sim client\|move\|shop\|addon\|lang\|combat\|equip\|potion\|scroll\|patrol\|bag\|skill\|effects\|bank\|portal\|guild\|guildlead\|guilddestroy\|guildmark\|guildbattle\|guildrelation\|guildwarehouse\|guildstage\|gm\|trade\|quest\|mobskill\|counter\|partyskill\|mastery …` | Simulated clients (see below) |
| `archcore i18n strings [Game]` | Lists the texts still in English in `data/i18n/pending-en.json` |
| `archcore i18n coverage [Game]` | Measures how much of `ini_fr` is translated |
| `archcore i18n apply [--ascii] [--dry]` | Applies the translation memory to the client (see [[Translation|EN-Translation]]) |
| `archcore i18n db [language]` | Fills `localized_text` (world database) for a language: translated NPC titles and the `data/i18n/<language>.json` memory (see [[Translation|EN-Translation]]) |
| `archcore re extract-schemas <files…>` | Extracts packet schemas from Ghidra pseudocode into `data/re/packet-schemas.json` |

## Client simulator

```bash
archcore sim client <user> <password> [character] [commands…]
```

It prints every packet exchanged, the number of NPCs received, and ends with "flux complet OK".
Arguments after the character are sent as chat once in game (`/GetExp` by default), which tests GM
commands. It is the quickest way to check a server change without starting the game.

In Git Bash, prefix with `MSYS_NO_PATHCONV=1`, otherwise `/GetExp` is turned into a Windows path.

**Scenario server.** Scenarios expect a test server set up for them, and a database reset between runs (each one
cleans up what it creates, but a failure leaves its state behind):

| Setting | For |
|---|---|
| `Rules.EntryInvincibleSeconds = 0` | all those hit right after entering the game (combat, potions, pk, counter-attack…) |
| `Siege.CarveSeconds = 5`, `Siege.MinGuildMembers = 1`, `Siege.MinGuildAgeDays = 0`, `ARCHCORE_SIEGE_ENABLED=0` | `siege`, `archlord` |
| `Item.TransformMaxDurationMs = 8000` (server and simulator) | `morph` |
| `World.ExitOnRestart = 1` | `shutdown` (the server stops: start it again afterwards) |
| `ARCHCORE_GUILD_DESTROY_DELAY_HOURS=0`, `ARCHCORE_GUILD_BATTLE_READY_SECONDS=10` | guilds, guild battles (`guilddestroy` wants the default delay instead) |
| Shrine 1 with 5 s carving and 10 s occupation (`shrine` table of the test world database) | `shrine` |
| `ARCHCORE_SIM_CREATE_TID=1724` when SimScion is first created | `evolution` |

Before each run: inventories (statuses 0 and 6) and murderer points of GmTest, SimA, SimB, Testeur and Second, and
GmTest's titles, reset; `guild*`, `archlord`, `castle*` tables emptied with the server stopped (it keeps them in
memory). A character whose connection drops stays in the world for 60 s (reconnection) and saves its position again
when leaving: `party`, `partyskill`, `recall` and `evolution`, which place their characters through the database,
wait for that delay to end.

## Two-player test

```bash
archcore sim move [userA] [passA] [charA] [userB] [passB] [charB]
```

Two simulated clients enter the world (accounts `sima` and `simb` by default, characters created as
needed). The test checks that they see each other, that one's movement is relayed to the other, that
they lose sight of each other out of range, and that disconnecting removes the character. It moves
the characters and saves their position: run it against a test server, for example:

```bash
ARCHCORE_CONF_DIR=config/test archcore all      # other ports, other databases
ARCHCORE_CONF_DIR=config/test archcore sim move
```

The test server has its own three databases, the world included: otherwise `archcore db-init` run for it
would also apply the world migrations to the main server. To create its world database, copy the main
server's (`CREATE DATABASE archcore_test_world`, then `mariadb-dump archcore_world | mariadb
archcore_test_world`), set it in `Database.World`, also give it its own log database (`Database.Logs`, for example `archcore_test_logs`,
created by `db-init`), and run `ARCHCORE_CONF_DIR=config/test archcore db-init`.

## Shop test

```bash
ARCHCORE_CONF_DIR=config/test archcore sim shop [user] [pass] [character]
```

The character (`sima` / `SimA` by default) gets 1000 gold and appears next to Darryl (Anchorville).
The test opens his shop, checks the list, buys 3 small life potions and sells them back. It changes
the character's gold, position and inventory: run it against a test server too.

```bash
ARCHCORE_CONF_DIR=config/test archcore sim arrows [user] [pass] [character]
```

Arrows and bolts, at 0.1 gold each (`simb` / `SimB` by default, 60 gold, next to the archer weapons
merchant White in Anchorville). As in the client, a stack costs the integer part of price ×
quantity: 10 arrows cost 1 gold, 100 cost 10, 500 (50 gold) are refused for lack of money, 5 arrows
cost nothing. Assumes an untaxed region.

```bash
ARCHCORE_CONF_DIR=config/test archcore sim shrineshop [user] [pass] [character]
```

Shrine shop of the "Event" NPCs (GM account, `gmtest` / `GmTest` by default; world imported with the content layer): at
the <Cien> Event, 16 items in order (Lumen Karon and Xenon, Dragon Scion Amento armour, elixirs); Lumen Karon refused
with 119 Shrine Coins (result 11), bought with 120 in two stacks (240,000 charisma points, stacks removed), Elixir of
Accuracy bought (charisma at 0 in the database), a second one refused (result 10); at the <Anchorville> Event, 34
items in order (lists 435, 436 and 443). It sets the character's charisma and removes its Shrine Coins in the
database.

```bash
ARCHCORE_CONF_DIR=config/test archcore sim levelreward [GM user] [pass] [GM] [user] [pass] [character]
```

Level-up rewards (`gmtest` / `GmTest` and `test2` / `Second` by default; world imported with
`leveluprewardtable.txt`): the character goes back to level 1 with no item, mail or milestone, and a full inventory
(125 Ordinary Letter Paper); on entry, milestone 1: Cash items in the Cash inventory (status 51), the others mailed by
"ArchCore"; one slot freed, the dated socketed armour collected (sockets in field 6 of the conversion, expiry date and
socketed TIDs in the database) then worn; with its date past in the database, it disappears on reconnection (op 1,
message); `/level 10` then `/exp` up to level 20 give milestones 10 and 20; nothing is given again on reconnection. It
changes the character's level, experience, items and mail.

```bash
ARCHCORE_CONF_DIR=config/test archcore sim bossspawn [GM user] [pass] [GM] [user] [pass] [character]
```

Roaming bosses (`gmtest` / `GmTest` and `sima` / `SimA` by default; world imported with `spawnbosstemplate.ini`): table
kept (6 bosses, 41 positions) and the table's delays in `monster_spawn`; `/boss`: each boss waits within its delay or
lives at a position of its table; `/boss spawn tiger`: announcement (type 10) to the GM and to SimA, boss alive at a
position of the table; the GM (invincible) goes there and sees the Invader Tigerorus; a second `/boss spawn tiger`
removes it from view (op 3) and announces it again; an unknown group and an unknown action are refused. The GM goes
back to where it started, invincibility removed.

```bash
ARCHCORE_CONF_DIR=config/test archcore sim mobdialog [GM user] [pass] [GM]
```

Monster speech (`gmtest` / `GmTest` by default; world imported with `--webzen`): table kept (Webzen's 20 groups,
without Archonia's) and `/mobdialog` counts; rate raised to 1000 % (the table's chances at 1); the GM (invincible) goes
to the Goblin Scouts and a monster in sight says an idle line (type 0, the monster's CID, a text of its group or its
translation); `/mobdialog <moment>` for the seven moments: the monster named by the reply said a line of that moment
before it; fight at the goblin's level + 2: the goblin hit says its target line, strikes the GM without invincibility
and says so, dies and says so. Even after a failure, the GM goes back to the server rule's rate, its level, no
invincibility and where it started. A server running scenario after scenario is better off with
`Rules.MobDialogRate = 0`: a monster's line can pass for the reply another scenario waits for; `sim mobdialog` raises
the rate itself.

## Combat test

```bash
ARCHCORE_CONF_DIR=config/test archcore sim combat [user] [pass] [character] [monster]
```

The character, a GM account (`gmtest` / `GmTest` by default), goes hunting the requested monster
(`Green Worm` by default) north of Anchorville (Limelight North). The test has two parts:

1. **Defeat**: it attacks; the monster fights back; it moves 1500 units away and the monster chases it;
   it dies, asks to be resurrected and comes back to the village with full HP.
2. **Victory**: with `/invincible 1`, it attacks another monster, which no longer wounds it; the monster
   dies, experience is gained, its loot falls on the ground (at least gold) and the character picks it
   all up; the corpse disappears and the monster respawns.

It then sets `/invincible 0` and brings the character back to the village. Allow about 2 min: a
level 1 warrior without a weapon hits a Green Worm (136 HP) for 2 to 3 HP per hit, and the worm kills
it (120 HP) in about twenty seconds.

## Equipment test

```bash
ARCHCORE_CONF_DIR=config/test archcore sim equip [user] [pass] [character]
```

A GM account (`gmtest` / `GmTest` by default) creates a short sword, a human warrior armour (level 2) and
a mage wand with `/create`, wears the sword (damage 11 to 13) then the armour (defense 4), sees the wand
refused (class), then puts both away. SimA, standing nearby, must see the sword appear on them and then
disappear. The created items stay in the inventory.

## Potion and regeneration test

```bash
ARCHCORE_CONF_DIR=config/test archcore sim potion [user] [pass] [character]
```

A GM account (`gmtest` / `GmTest` by default) creates 3 Small Life Potions, gets wounded by a Green Worm,
becomes invincible and goes back to the village; the test waits for out-of-combat regeneration (HP rising
about ten seconds after the last hit), drinks a potion (HP up, stack down, op 4), then checks that a second
potion right away is refused.

## Scroll and patrol tests

```bash
ARCHCORE_CONF_DIR=config/test archcore sim scroll [user] [pass] [character]
ARCHCORE_CONF_DIR=config/test archcore sim patrol [user] [pass] [character]
```

`sim scroll` (GM account `gmtest` by default) creates three scrolls and checks the Tullan passport (fixed
destination), the round trip (village, then back to Tullan with op 6) and the plain passport (village).
`sim patrol` (`sima` by default) stands still among the Green Worms and waits for monsters to wander
(walking), then goes back to the village.

## Inventory and resurrection test

```bash
ARCHCORE_CONF_DIR=config/test archcore sim bag [user] [pass] [character]
```

A GM account (`gmtest` by default) creates a new stack of Small Mana Potions, splits it (op 17), merges it
back (op 2 onto the original stack's slot) then destroys it (op 21); finally `/kill` and resurrection: it
must come back at Anchorville's resurrection point (-476000, -61000).

## Bank and trading test

```bash
ARCHCORE_CONF_DIR=config/test archcore sim bank [user] [pass] [character]
ARCHCORE_CONF_DIR=config/test archcore sim portal [user] [pass] [character]
ARCHCORE_CONF_DIR=config/test archcore sim trade [userA passA charA userB passB charB]
ARCHCORE_CONF_DIR=config/test archcore sim party [userA passA charA userB passB charB]
ARCHCORE_CONF_DIR=config/test archcore sim guild [userA passA charA userB passB charB]
ARCHCORE_CONF_DIR=config/test archcore sim gm [user] [pass] [character]
ARCHCORE_CONF_DIR=config/test archcore sim refusal [userA passA charA userB passB charB]
```

`sim bank` (GM account `gmtest`) checks that depositing without a keeper is refused, opens the bank at
Holly (south of Anchorville), buys the second page (1,000,000 coins) and is refused the next one, deposits a
potion stack and 1000 coins, reconnects and finds them, then withdraws them and destroys the stack.
`sim portal` (GM account `gmtest`) stands 2500 units from the Anchorville portal and addresses it: the
server makes it run then grants; paid trip (100 coins) to the Scout's Grounds, unlinked trip refused, paid
return (500 coins) to Anchorville. `sim trade` puts GmTest (GM) and SimA at the same spot: GmTest offers
a potion stack (refused on the Ex grid, kept for the Marvel Scroll of Release, then put on the targeted slot 0,1,2) and 500 coins, SimA 100 coins;
requester read from field 2 of op 3; the offered item cannot be destroyed; locks (ops 16 / 18 with the CID),
GmTest alone unlocks (SimA's lock stays, its "ready" waits), exchange (SimA receives the stack, money is
adjusted on both sides); bound letters (735, 736): refused without a scroll, Marvel Scroll of Release (11256) put on the
Ex grid (op 1 then op 0 status 14) and given back on cancel (status 51), only one bound letter per trade, traded with
the scroll, used up; then a second request refused with op 5. `sim party` (SimA and
SimB) checks that inviting an unknown name is refused, the invitation and acceptance (party and member list
on both sides), party chat, the leader setting experience sharing (refused to the other), the leader handover,
then the kick, which disbands the party. `sim guild` (GmTest master, SimA) refuses a name with a space,
creates SimGuild (10,000 coins), meets SimA's refusal as SimA blocks guild invitations (system message 42),
invites SimA who accepts, checks guild chat and the notice, a leave request
accepted by the master, coming back then being kicked, the guild found again on reconnecting, the new name
(refusals 53 outside the guild, 51 name with a space, 54 same name; SimGuild → SimGuild2: op 30, op 0 and op 8 under
the new name, then back), and finally disbanding (wrong password refused). `sim charging` (GmTest) checks the expanded inventory: deposit refused without a
bag, small bag (row 4 refused, [0, 3, 3] accepted, status 8 in the database), large bag ([2, 7, 3]), taking back to the
inventory. `sim itemlock` (GmTest) locks a sword (op 36 at 0x2000, `locked` = 1 in the database), checks that destroying
it is refused, also after entering the world again, then unlocks and destroys it; a sword bound by `/create … 1`
comes with flags 0x9 (op 0, `bound` = 1 in the database), read again on entry (op 2), and `sim trade` checks it cannot be
offered. `sim refusal` (GmTest, SimA) ticks GmTest's trade and party refusals
(op 0x11): SimA gets op 14 for its invitation and op 25 for its trade request, GmTest gets nothing. `sim gm` (GM account `gmtest`) checks `/speed` (run speed ×5 in the
factors received, refused above 10, back to ×1) and `/additem` (potions added, unknown TID refused), then
destroys the stack.

## Guild tests

```bash
ARCHCORE_CONF_DIR=config/test archcore sim guildlead [userA passA charA userB passB charB]
ARCHCORE_CONF_DIR=config/test archcore sim guildmark [userA passA charA userB passB charB]
ARCHCORE_CONF_DIR=config/test archcore sim guildbattle [userA passA charA userB passB charB]
ARCHCORE_CONF_DIR=config/test archcore sim guildrelation [userA passA charA userB passB charB]
ARCHCORE_CONF_DIR=config/test archcore sim guildwarehouse [userA passA charA userB passB charB]
ARCHCORE_CONF_DIR=config/test archcore sim guildstage setup|present|chef|dissoudre|guerre-prep|guerre-defi|guerre-refus|relation-prep|relation-repond|relation-demande|entrepot-prep [seconds]
```

These scenarios (`tools/sim/guilds.rs`) create helper accounts `simg01`… (password equal to the name) in the
test database when needed, to reach the head counts Archonia requires. `sim guilddestroy` (GmTest, server with a
non-zero `Guild.DestroyDelayHours`) creates a guild and checks that disbanding it at once is refused (code 46); the
other guild scenarios disband their guilds straight away and need that setting at 0. `sim guildlead` (GmTest master, SimA,
18 helper accounts: 20 members) checks the guild list (page, search, guild not found: code 47), enlarging (not
enough gold: code 44, then 60 places for 1,000,000 coins), SimA's appointment refused at level 1 then accepted
(op 48, sub-op 2 → 3 → 4 → 8), removing that rank, the handover (5 → 6 → 7 → 8: GmTest rank 1, SimA master),
the ranks read again on reconnecting and the disbanding by the new master. `sim guildmark` (GmTest, SimA,
9 helper accounts) checks the guild mark: nothing under 10 members, missing background (code 58), not enough
gold (code 57), purchase (60,000 coins) broadcast to the guild and in the links, a second guild asking for the
same mark (code 59) then buying it anyway (op 33), the mark read again on reconnecting. `sim guildbattle` (GmTest and SimA, each master of a 10-member
guild; the test server needs a short `Guild.BattleReadySeconds`, 10 for instance) checks guild battles:
unknown guild (code 27), levels too low (code 22, 100 as the second number), challenge refused (op 15, code 28,
then op 17, code 30), challenge accepted (op 16), cancelling too late (code 31), no hit before the start, start
(op 21), clock (op 22), an enemy killed (op 23: 1 point), surrender (op 24 → op 25: results 4 and 5, record
op 12), cancelling during the battle (op 18 → 19), victory by the enemy master's death (results 1 and 3), record
read again on reconnecting and battles refused by option (code 43). `sim guildrelation` (GmTest and SimA,
38 helper accounts) checks alliances and hostilities: unknown guild (0x3c), not enough members (0x42), request
refused (op 34 → 35, 0x44) then accepted (op 36 on both sides, roles 2 and 1, details op 44), already allied
(0x3e), hostility towards an ally (0x4b), alliance chat (`/u`: type 14 for the members of both guilds; refused
once the alliance is dissolved), leaving (op 37: 0x47, and 0x49 for the other one as the alliance is
dissolved), hostility refused (op 38 → 39, 0x52) then accepted (op 40, details op 45), already hostile (0x4c),
truce refused (op 41 → 39, 0x57) then accepted (op 43, 0x59), relations refused by option (0x40: code 94
for the alliance and the hostility), hostility read again on reconnecting and removed by
disbanding. `sim guildwarehouse` (GmTest master, SimA, 8 helper accounts) checks the guild warehouse at Holly:
keeper grant (function 35, op 3), refusal under 10 members (0x5f), opening (op 0, op 1 result 2), depositing a stack
(op 5 → status 53, cell in field 7) and 1000 coins (op 3), a member's rights (no withdrawal), a member's money
deposit seen by both, disbanding refused (0x60), read again on reconnecting, taking the stack back (op 6, gone for
the other one) and the money (op 4), expansion refused (result 4). `sim guildstage`
prepares ArchRust screenshots: `setup` creates SimLead (GmTest master, SimA level 20, 18 helper accounts) and
leaves the guild in place; `present` keeps SimA in the game, accepting appointments and handovers; `chef`
brings GmTest in, who offers SimA the sub-master rank then the guild; `dissoudre` disbands SimLead (and SimWarB); `guerre-prep` creates SimLead (GmTest) and SimWarB (SimA), 10
members each; `guerre-defi` has GmTest challenge SimWarB after `seconds`, wait for the start then surrender;
`guerre-refus` has GmTest refuse the challenges received for `seconds`; `relation-prep` like `guerre-prep` with
20 members per guild; `relation-repond` has GmTest accept alliances, hostilities and truces for `seconds`;
`relation-demande` has GmTest declare SimWarB hostile after `seconds`; `entrepot-prep` (after `guerre-prep`) takes
SimA to Holly, who deposits a stack and 1000 coins in SimWarB's warehouse and keeps another stack.

## Player-versus-player zones, reconnection and /last_refine tests

```bash
ARCHCORE_CONF_DIR=config/test archcore sim pvp [user] [pass] [character]
ARCHCORE_CONF_DIR=config/test archcore sim reconnect [userA passA charA userB passB charB]
ARCHCORE_CONF_DIR=config/test archcore sim lastrefine [user] [pass] [character]
```

`sim pvp` (GM account `gmtest`) hits a Green Worm north of Anchorville then stands at the Tullan city portal:
its request is ignored in combat, granted ten seconds after the last hit; it travels to the guild arena (a
player-versus-player zone), from where "Return" (op 7) brings it back to the Tullan portal; op 7 is refused
from an ordinary portal. `sim reconnect` (GmTest, SimA): key received on entry, GmTest's connection dropped
without leaving the world (SimA still sees it), resumption refused with a wrong key, accepted with the right
one (new key, view sent again, command on the new connection), then a second drop: GmTest leaves the world
after 60 s and the resumption is refused (about 70 s). `sim lastrefine` (GmTest) checks that `/last_refine` is
refused before any refine, refines recipe 4013, runs it again with `/last_refine`, then gets result 1
(missing ingredients).

## Production test

```bash
ARCHCORE_CONF_DIR=config/test archcore sim product [user] [pass] [character]
```

GM account (`gmtest`, GmTest): production skills and recipes wiped in the database, empty op 1 on entry, level 20,
gold, gathering knife and cooking tools (`/additem`). At Kauman (Anchorville's Adventurer): Cooking refused (code 1),
Collection Skill learnt (300 gold), then already learnt (code 2). North of the village, Green Worms killed then
gathered (cast accepted, op 2 → op 3: an item of set 46, experience in "dirt" factor 6) until one succeeds; the first
corpse is not gathered twice (code 7, cast refused with action 17). At Lucy (Cook): recipe refused without Cooking
(code 5), Cooking learnt, Broiled Meat of Vitality bought then already known, alchemy potion refused; crafting
without materials (code 6), then with materials and seasoning (used up) until one succeeds. Reconnection: op 1
returns the recipe. Everything is wiped at the end.

## Friends and mail test

```bash
ARCHCORE_CONF_DIR=config/test archcore sim buddy [userA passA charA userB passB charB]
ARCHCORE_CONF_DIR=config/test archcore sim mail [userA passA charA userB passB charB]
ARCHCORE_CONF_DIR=config/test archcore sim compensation [userA passA charA userB passB charB]
```

`sim compensation` (GmTest GM, SimA): the GM offers two potions to SimA's account (`/compensation`); SimA gets op 17
("190:2") with the character list, chooses its character (op 18), enters the game and gets the potions; on the next
login, no more op 17.

`sim buddy` (GmTest GM, SimA; lists wiped in the database at the start and at the end): empty lists on entry (op 9),
local ignore file sent by GmTest (op 15: SimB), server refusals (oneself code 4, unknown name code 2, "Buddy"
relation without being friends code 12, SimA's "refuse friend requests" option: op 3 at once), request accepted
(op 1 on both sides, online), duplicate (code 1), the friend's region (op 7); "Buddy" relation (test server with
`Mentor.MentorMinLevel` 1 and `Mentor.MenteeMaxLevel` 200): offer refused (op 13), accepted (op 12: 2 for GmTest, 1
for SimA), second offer refused (code 12), end asked by SimA (op 11 to both); SimA reconnects (op 6 offline then online, list read back
from the database), removes GmTest (on its side only) and ignores it with "Block Chat" and "Block Trade": whisper not
delivered, trade refused (op 25); party invitation received, then refused (op 14) with "Block Invites"; boxes
unticked, the whisper gets through; GmTest comes back and finds its friend and the ignored SimB. `sim mail` (GmTest
GM, SimA; mails wiped): GmTest gets 3 letter paper sheets and 5 potions, is refused an unknown recipient (code 2),
itself (code 1) and the attached paper (code 5), writes to SimA while offline with the potions (removed, one sheet
taken); SimA enters and gets the mail (op 0), reads it (recorded in the database), cannot delete it before collecting
the item (code 11), collects the potions (same item) then deletes it; a second letter arrives at once, SimA in game.

## Repair and mounts test

```bash
ARCHCORE_CONF_DIR=config/test archcore sim repair [user] [pass] [character]
ARCHCORE_CONF_DIR=config/test archcore sim ride [userA passA charA userB passB charB]
```

`sim repair` (GmTest GM; run with `Item.WeaponWearChance = 100` in the test server configuration): GmTest wears a
Short Sword (DUR 88) and a Halfsteel Armor (DUR 63), hits a Green Worm and sees the sword lose one point per hit
(AGPMITEM op 2, field 10: 87, 86, 85); `/durability 0`: the broken sword no longer counts in the damage;
`/durability 40`, items stored, reconnection: 40 read back on entering the game; at Halo's, opening (op 3 → op 4),
wrong cost (code 4), repair (gold debited at the client's price, items full, code 1), items already full (code 3),
potion (code 5). `sim ride` (SimDepart on the GM account, SimA watching): level 40, White Horse (TID 3002); mounting
(item worn, run speed 10,500, AgpmRide op 2 for both), reconnecting on horseback (field 18 = 2, op 2 on entry),
dismounting (op 4, original speed), mounting refused right after hitting a Green Worm (code 24, horse left in the
inventory) then accepted 11 s later, death on horseback (`/kill`): forced dismount.

## Metamorphosis and Scion evolution test

```bash
ARCHCORE_CONF_DIR=config/test archcore sim morph [accountA passA charA accountB passB charB]
ARCHCORE_SIM_CREATE_TID=1724 ARCHCORE_CONF_DIR=config/test archcore sim client test test SimScion   # once
ARCHCORE_CONF_DIR=config/test archcore sim evolution [accountA passA charA accountB passB charB]
```

`sim morph` (GmTest GM, SimA watching; run with `Item.TransformMaxDurationMs = 8000`): three Spider Potions (form 272,
damage +26 / +28) and a Passport; potion drunk (op 4, op 19 at 600,000 ms, higher damage, op 11 for both), second potion
refused (op 27 code 4), Passport refused; SimA comes back and gets GmTest through op 0 (original TID, bit 0) then op 11;
end of duration after 8 s (op 12 for both, original damage); GmTest comes back, drinks a potion and cancels it (op 13 →
op 12). Under the spider form, a Short Sword is worn then put away (AGPMITEM op 2, statuses 3 and 2) and the trade
asked of SimA is refused (op 5, nothing for SimA). Last, with Mutation level 1 set in the database, GmTest casts it on a
Green Worm: op 11 (form from the level's list), no hit on the animal, op 12 after 7 s, second Mutation without effect
during the immunity. `sim evolution` (GmTest GM, SimScion a Scion of the `test` account, placed at Gilliwen's, with no form nor
evolution skill at start): level 20 and gold from the GM, Slayer and Orbiter of Evolution learnt, Power Stunner refused
(code 5); Slayer of Evolution (Slayer factors, STR 83, op 4, op 26 → 1722 for both), Orbiter of Evolution (op 27 → 1724
then op 26 → 1723), active form cast again refused, reconnection (TID 1723, field 18 = 4, op 4 on entry, GM's view),
cancellation by AGPMSKILL op 7 action 4 (op 5, op 27 → 1724, form cleared in the database).

## Auction house, equipment switch and weather test

```bash
ARCHCORE_CONF_DIR=config/test archcore sim auction [accountA passA charA accountB passB charB]
ARCHCORE_CONF_DIR=config/test archcore sim itemset [account] [password] [character]
ARCHCORE_CONF_DIR=config/test archcore sim nature [accountA passA charA accountB passB charB]
```

`sim auction` (GmTest GM seller, SimA buyer; sales wiped, gold and CC set in the database): at Fotherbee ("Item
Trader"), opening (op 9 → op 10); refusal of a sword without a category, of a price under 100,000 and of a partial
stack; 5 potions listed for 150,000 gold and 20 CC (op 4, op 1, potions removed, 4,500 gold fee); SimA finds them by
TID (op 12, rowset line), is refused a wrong count (code 5), buys (same IID on her side, gold and CC debited, op 7);
GmTest gets op 3 (sold), a second purchase gives code 12; GmTest collects (op 6, gold and CC credited, op 2); a second
sale comes back on entering the game (op 1) and is cancelled (potions returned, op 5, op 2). `sim itemset` (GmTest):
field 26 = IID; sword and armour worn, saved in slot 3 (op 3, op 5, no op 4), stored then re-equipped by op 1 (op 4),
move (op 6) and removal (op 7) of a set item, empty slot worn (everything taken off), read back on entering (ops 3, 5
then 4), slot cleared (op 2). `sim nature`: GmTest then SimA 3 s later get the same clock (real gap × speed), clear
weather on entering; `/weather rain` received by both and when SimA reconnects, `/weather` describes the weather,
`/weather clear` received by both.

## Summons test

```bash
ARCHCORE_CONF_DIR=config/test archcore sim summons [account] [password] [character]
```

GmEffets (GM account) gets Griolli (TID 315) and Bomba (619) in the database, goes to level 80, invincible, among the
Green Worms. Griolli: creature view (TID 543), state 0x800 then AgpmSummons op 0, in this order (type 1, non-zero
timestamps). Attacking a distant worm: the spirit (range 1500) kills it before the master arrives, the experience goes
to the master. "Defense" propensity (op 2) sent back; refused for an ordinary monster. `/move`: op 1 then removal from
view. Bomba (Big Tim, 10 s): op 1 on expiry. Griolli then Bomba: the one-summon limit sends Griolli back (op 1) before
Big Tim (op 0). Doogie <Rank 1> (item 7564): pet (type 8, forced), sent back by using the item again. Level restored,
skills and item removed from the database at the end.

## Consumables, resurrection orb and skill reset test

```bash
ARCHCORE_CONF_DIR=config/test archcore sim consumables [account] [password] [character]
```

GmTest (GM account) starts with Dual Slash at level 2 only and an empty "skill init" string. Scorching Stew (TID 111):
effect 459 (AGPMSKILL op 4, 300 s), the item's op 4 with the skill's cooldown (420,000 ms), second stew refused (op 5).
Janus Talisman of Growth LV1 (50101): effect 1801 for 30 min, talisman consumed. Reverse Orb (1054): refused while alive
(op 5); after `/kill`, resurrection on the spot (op 1 status 0, op 4 then op 18 of 1,800,000 ms); dead again, a second
orb is refused during the cooldown (op 18 then op 27 code 3), back to town (op 9). Master (0x3B op 8 without an event):
Dual Slash removed (AGPMSKILL op 1), 560 coins refunded, op 23 "1", op 9 result 0; a second request, then another after
reconnecting (string read back from the database): result 1. Gem of origin (4876): Dual Slash, put back in the
database, removed (op 1), op 4. GmTest's skills, money and string restored at the end.

## Items without a skill test (Return Orb, Secret Safe, commands, fireworks, switched-on items)

```bash
ARCHCORE_CONF_DIR=config/test archcore sim usables [userA passA charA userB passB charB]
```

GmTest (GM) starts with Dual Slash at level 2, no extra bank page and a Bastard Sword +1 with two filled sockets; SimA
stands next to it. Return Orb (1171): AGPMSKILL op 13 on the normal attack refused, on Dual Slash → op 1, orb used up
(op 4), then refused without an orb. Secret Safe (3916) refused without page 2; `/safekeeper` (4923) opens the bank from
afar (AGPMEVENTBANK op 1), page 2 is bought there (op 22); two Secret Safes open pages 3 and 4 (field 23 = 2, 3,
message 30), the third is refused (message 29). `/merchant` (4924): a shop list. Release of Agreement (4877):
AGPMITEMCONVERT op 12 → op 0 (+1, 2 sockets, nothing set), item used up; a second try has no effect. Small firecracker
(4606): op 4 for GmTest and SimA, a second one refused (op 5). Fortune Manual (4569) and Talisman of Protection (1842):
op 26 on then off (op 3, op 23). `/nick`: 17 characters refused, "Héros" seen by both (field 27) and saved, "Il faut"
without the item. `/go`: absent player refused, GmTest moved away joins SimA, cooldown. GmTest's skills, money, bank
pages and signature restored at the end.

## Party recall, social actions, quick belt and return to character selection test

```bash
ARCHCORE_CONF_DIR=config/test archcore sim recall|social [accountA passA charA accountB passB charB]
ARCHCORE_CONF_DIR=config/test archcore sim quickbelt|returnlogin [account] [password] [character]
```

`sim recall`, GmTest (GM account) and SimA: Bead of Summoning (2756) without a party refused (AGPMITEM op 5); party
formed, GmTest moves away (`/move`) and recalls: op 4 to the caster, management op 15 (caster, name) to SimA, who
accepts (0x07 op 5 then op 16) and lands next to GmTest, op 16 to the caster; second recall declined (op 17 to the
caster); acceptance without a request ignored; Summoning Orb (1174): op 4 with 300,000 ms, second use refused (op 5).
`sim social`: SimA dances (op 16 type 5 received by both), type 17 ignored, an action too soon ignored then allowed.
`sim quickbelt`, GmTest: op 0 with 50 slots, op 1 without answer (skill moved within its row, potion, unknown item
emptied, life potion), bar read back on reconnecting (skill by its new id), vanished potion replaced, slot emptied;
GmTest's bar cleared at start and end. `sim returnlogin`, GmTest: 0x2F op 1 → op 5 and the world connection closed; on
the login server op 6, hash key, login, op 7, character list; same key refused (AGPMLOGIN op 15); entering the world
again.

## Titles test

```bash
ARCHCORE_CONF_DIR=config/test archcore sim title [accountA passA charA accountB passB charB]
```

GmTest (GM account, human knight) and SimA. Entering without a title: a single op 5 (0x5C = 0). Warrante ("<Title
Manager>", npc.ini 535): op 10 instead of the dialog. Novice Human Knight (140001) set as a goal at level 10: 6.1
result 0; at level 15: 6.1 then 6.3 = 15; at level 16, 6.3 = 16; 6.4 → 6.5 then op 1. Equipped: op 3 (1, 1), op 9 to
GmTest and to SimA placed next to him, strength + 2 ("<Title> Novice Knight"); SimA moved away then brought back
receives op 9 again. Removing it right after is refused (op 3 result 0, code 3). Deleting the active title: op 9 bUse
0 at SimA's, op 8; goal 10001 set then given up (op 8); `/title` without an active title. Storyteller (170001, a
Webzen title): at level 4, goal set (6.1), the personal quest Learning Skill (3196) taken and completed moves its
counter (6.3 = 1), goal given up. `isole.sh` empties `character_titles`, `character_title_goals` and
`characters.title_changed_at`.

## Chat, chat rooms, stylists and wanted posters test

```bash
ARCHCORE_CONF_DIR=config/test archcore sim chat|channel|customize|wanted [accountA passA charA accountB passB charB]
```

GmTest (GM account) and SimA. `sim chat`: SimA sends like Archonia "/p" and "/g" as type 0 (party and guild
refusals, not "Unknown command"), "/s" (type 1 received by GmTest), an unknown command (no answer), "/race" without a
trumpet (refused) then with two Race Trumpets given by the GM (AgpmAreaChatting type 19 "[Race Trumpet] [SimA] …" on
both sides, one trumpet used up; a second shout within the second refused; the next one uses up the last).
`sim channel`: public room (creation, name taken, joining, already a member, message relayed to both), private room
(op 8, wrong password, joining), leaving, invitation without password, player search, unknown room, empty room gone.
`sim customize`: at Gladiol's, opening (op 0 → op 1), hair style 4 refused for lack of gold then bought (gold taken,
field 21 for GmTest and for SimA), same hair style refused, hair style 1 restored. `sim wanted`: GmTest kills SimA
(op 6), bounty refused under the base bounty then accepted (op 7 and op 5 for GmTest), second one refused, board at
Rembrandt's (op 4 then end of page), SimA at level 60 kills GmTest: bounty paid (op 8 kind 4), op 8 kind 5 and op 7
flag 0 for GmTest; levels restored. Posters (`wanted_criminal`, `wanted_bounty`) stay in the database: empty them
between two runs.

## Fixed options test

```bash
ARCHCORE_CONF_DIR=config/test archcore sim fixedoptions [account pass char]
```

GmTest (GM) creates with `/create` equipment whose template has fixed options ("OptionTID"): the database holds exactly
these options, in order. The created items are then deleted.

## Follow test

```bash
archcore sim follow [accountA pwdA charA accountB pwdB charB]
```

GmTest (GM) and SimA north of Anchorville, 1,500 units apart (`/move`). Following oneself is ignored; the follow op 1
(target SimA, distance 500, flags 0x40) runs GmTest to 500 from SimA (0x40 with the target and distance, for him and
for SimA); the stop op 1 (flags 0x04) stops him and ends the follow.

## Server shutdown test

```bash
ARCHCORE_CONF_DIR=<config with World.ExitOnRestart = 1> archcore sim shutdown [accountA passA charA accountB passB charB]
```

**The server stops**: run it against a test instance whose `World.ExitOnRestart` is 1 (a copy of `config/test`).
GmTest (GM) puts SimA north of Anchorville (`/move` saves that start); SimA runs to a random point, a position not
yet in the database. `/announce_restart 0 2`: "Redémarrage du serveur." then "Arrêt du serveur." for both,
no trade cancellation (none in progress), connections closed, SimA's new position in the database, no connection possible any more.

## Quests test

```bash
ARCHCORE_CONF_DIR=config/test archcore sim quest [user] [pass] [character]
```

Webzen quests (`--webzen` import). The GM account (`gmtest`, human knight), set to level 4 (`/questreset` first
resets the test quests), takes Decision of Anchorville Trader's Union (3195) from the journal, is refused completing
it without the 5 Giant Bats, gets them counted in the database between two logins and completes it; takes Knight's
Armor (3188) with a Halfsteel Armor received (`/create`), inventory filled with swords: op 8, then completes it (armor
taken, reward read from the database received); is refused taking 3195 again and taking Alchemy Cauldron (3208,
level 15 to 17); takes Learning Skill (3196) and tracks it on screen (op 14); after reconnecting, 3195 and 3188 are
among the completed quests and 3196 is tracked; he untracks it and abandons it.

## World object quests test

```bash
ARCHCORE_CONF_DIR=config/test archcore sim questobject [user] [pass] [character]
```

Quests of a world object (`quest_object` table, `--webzen` import). The GM account (`gmtest`, human knight) is set to
level 58, with "Permission" (2830) completed in the database. Ancient Voice of Deribelle (object 178520354, its own
group): window asked for at 3000 units (nothing), "The Heir" (2831) refused from afar, window at 300 units (granted,
EVENT_BASE {1, 178520354, -, 27} sent back); 2831 taken at the object, handed in without killing Harn (refused), then
with it (counted in the database between two logins); "Power of Certificates" (2832) taken at the object, refused when
handed in to the object (the blacksmith Torune takes it back), then abandoned.

## World object pick-up test

```bash
ARCHCORE_CONF_DIR=config/test archcore sim questgather [user] [pass] [character]
```

AGPMQUEST op 11 (`--webzen` import). The GM account (`gmtest`) is set to level 58, with "Silent Protector" (2829)
completed in the database. "Permission" (2830, given and taken back by the Ancient Voice of Deribelle) asks for four
certificates, one per world object (columns `ObjectA` to `ObjectD`): pick-up refused outside the quest, then at 3000
units; accepted within 300 units of each object (certificate given, op 10, objectives met with the fourth); refused for
a certificate already held and for an object other than the rank's; quest handed in to the Voice, certificates taken.

## Experience beyond 2³² test

```bash
ARCHCORE_CONF_DIR=config/test archcore sim exp [user] [pass] [character]
```

Webzen curve (`--webzen` import: 6,298,132,446 points to pass level 120). The GM account, at level 120, receives
5,000,000,000 points (`/exp`): factors received (points 3 and 4: low and high 32 bits), `characters.exp` in the
database; on the next login, `/exp 1` gives 5,000,000,001; at level 112, 4,088,758,700 points bring him to level 113
with 7 points. Original level restored (experience 0).

## Skills test

```bash
ARCHCORE_CONF_DIR=config/test archcore sim skill [user] [pass] [character]
```

A GM account (`gmtest` by default, human warrior) checks that it knows "Normal Attack", goes to level 10
(`/level`), walks to Black, Anchorville's warrior trainer, learns Dual Slash (or is told "already learned"),
is refused Flame Core (a mage skill), upgrades Dual Slash, casts it on a Green Worm (cast, damage), checks
the refusal during the recast delay, then goes back to its original level.

```bash
ARCHCORE_CONF_DIR=config/test archcore sim effects [user] [pass] [character]
```

The GM account, with a separate character (`GmEffets`, created if needed, so as not to strengthen the one
used by the other tests), is raised to level 25 (at least 456 HP and 108 MP, from GrowUpFactor) and learns Speed Attack,
Defense Hold, Linear Blow and Blade Sting from Black (if needed). It checks the passive (defense +20), the buff (effect announced on itself, attack speed
+18 %), Linear Blow's area (target and neighbours hit) and Blade Sting's debuff (set on the Green Worm,
removed after 6 s). `/level` refills MP between casts.

```bash
ARCHCORE_CONF_DIR=config/test archcore sim status [user] [pass] [character]
```

The same character (`GmEffets`, level 25) learns Shield Bash from Black if needed, then casts it on Green
Worms, with `/recast` and `/level` between tries, until a stun lands (30 % chance, 25 tries at most): the
worm switches to state 0x1 (AGPMCHARACTER op 1, field 17), then back to 0 after 3 s.

```bash
ARCHCORE_CONF_DIR=config/test archcore sim mastery [user] [pass] [character]
ARCHCORE_CONF_DIR=config/test archcore sim partyskill [userA passA charA userB passB charB]
ARCHCORE_CONF_DIR=config/test archcore sim counter [user] [pass] [character]
ARCHCORE_CONF_DIR=config/test archcore sim mobskill [user] [pass] [character]
ARCHCORE_CONF_DIR=config/test archcore sim convert [user] [pass] [character]
ARCHCORE_CONF_DIR=config/test archcore sim refinery [user] [pass] [character]
ARCHCORE_CONF_DIR=config/test archcore sim gacha [user] [pass] [character]
ARCHCORE_CONF_DIR=config/test archcore sim cashmall [user] [pass] [character]
ARCHCORE_CONF_DIR=config/test archcore sim admin [userA passA charA userB passB charB]
```

`sim mastery` (GmTest, level 60) forgets Capacitate and Marching Song in the database, is refused Capacitate
at Black's ("Marching Song at level 4 required"), learns Marching Song, upgrades it three times, then learns
Capacitate. `sim partyskill` (GmTest, given Marching Song in the database, and SimA) forms a party: Marching
Song strengthens SimA next to GmTest (AGPMSKILL op 4 on SimA), not when SimA is 3000 units away. `sim counter`
gives GmTest Counter Attack level 10 in the database (a berserker skill, removed at the end), sets it to level
1, provokes a Green Worm and waits for a hit sent back (attacker = player, result 12), `/level 1` restoring HP
when needed. `sim mobskill` (GmTest, level 40) joins Midas, hits it once and waits for it to cast Insanity
(the monster's op 7, op 8 on the player with physical and water damage), then to cast it again 6 s later.
`sim convert` (GmTest, GM account) opens the window of Halo the blacksmith in Anchorville, gets a Bastard
Sword (with 1 to 3 options and its sockets rolled), a water stone and two reinforcement potions (`/additem`),
adds a socket (repeated until it succeeds),
sets the stone (op 7, result 0) then an attack prayer stone (rune, op 8, result 1), reinforces the sword to +1 then +2, logs in again and reads the state back
(+2, sockets, stone and rune) from the items received on entry, then destroys the sword. `sim refinery` (GmTest, GM account) opens an alchemy sphere, is refused a lone potion
(result 2), gets the quote then refines 100 Breath Elemental Stones into 10 Gale Elemental Stones (recipe 4013,
5000 gold), refines the recipe again by its id (op 6), is refused without ingredients (result 1), then refines a
White Wing Dagger and its stones (recipe 183) into a dagger with one option. `sim gacha` (GmTest, level 25) gets
nothing from a pedestal 3000 units away nor from an alchemy sphere, opens Anchorville's weapon pedestal (op 1:
code 1, 1 Fortune Gate Pass required, non-empty strip), is refused without a pass (op 3, code 1), draws an item of
the strip with three passes, is refused with a full bag (swords, code 4), then draws at the charisma pedestal for
100 points. `sim cashmall` (GmTest) opens the Cash shop (op 7 and op 1: tabs, products of tab 0), is refused with a
stale version (code 4) and without enough Cash (code 2), buys the cheapest product after `/cash` (item received, 10
Cash left in field 10, code 1), refreshes its balance (op 6), then sends AgcmRecruit ops 4 and 6 (no answer, session
still open).
`sim admin` (GmTest, GM account, and SimA, no rights): the GM tool and developer console packets of Webzen's client
sent by SimA get no answer; GmTest opens the tool (op 2 → op 0), searches SimA by name then by account (op 3 →
op 4: name, account, online), an unknown name (message), changes its gold through the sheet (op 10, code 5 →
`/money`) and is refused the HP code, creates two potions (op 12, sub-op 0 → `/create`), types "GetExp" in the
console (AgpmScript op 0 → op 2) then an unknown line, sends KillGameServer (AgpmCasper op 3 → restart announced,
cancelled by `/announce_restart 0`) and disconnects SimA (op 11 → `/disconnect`).

```bash
ARCHCORE_CONF_DIR=config/test archcore sim heroic [user] [pass] [character]
ARCHCORE_CONF_DIR=config/test archcore sim divide [userA passA charA userB passB charB]
ARCHCORE_CONF_DIR=config/test archcore sim dispel [user] [pass] [character]
ARCHCORE_CONF_DIR=config/test archcore sim ignore [user] [pass] [character]
ARCHCORE_CONF_DIR=config/test archcore sim rune [user] [pass] [character]
ARCHCORE_CONF_DIR=config/test archcore sim trigger [user] [pass] [character]
```

Skills and items (`tools/sim/competences.rs`, GmTest, GM account; skills and items set in the database, then
removed). `sim heroic` goes to levels 89, 100 and 120 and reads the heroic points ("dirt" factors, index 7: 0,
21, 71), earns 300 charisma points with `/charisma 300` (status 4) and reads them back after logging in again.
`sim divide` gives GmTest Martyr's Mark level 7, forms a party with SimA and casts the skill (effect on both); a
Green Worm hits SimA and GmTest takes 40 % of the hit (AGPMCHARACTER op 1). `sim dispel` puts Blade Sting level
10 on a Green Worm, then Antimagic (level 100 for its 500 MP) removes it (AGPMSKILL op 5) long before its 33 s.
`sim ignore` sets a water stone into a Short Sword in the database: against a worm with 50 % resistance, the
water part of a hit is 3, then 4 under Stunner level 20 (48 % of resistances ignored). `sim rune` sets an ice
prayer stone (TID 588) in the database and hits until Cold Prayer Stone <Small> fires (AGPMSKILL op 8, ice
damage, then op 4: slow). `sim trigger` gives the sword option 5658 (28 % chance to stun for 3 s) and hits until
a worm is stunned (field 17), the state lifting 3 s later.

## ArchRust extensions test

```bash
ARCHCORE_CONF_DIR=config/test archcore sim addon [userA passA charA userB passB charB userC passC charC]
```

Three simulated clients enter the world at the same spot: A and B (`sima` / `SimA`, `simb` / `SimB`)
negotiate the extensions on every connection as ArchRust will, C (`gmtest` / `GmTest`) behaves like the
original client and must be a GM (`archcore db-init --account gmtest gmtest 3`). The test checks:

- an AddOn whisper from A to B (sender filled in by the server, payload intact, no echo for A);
- a `SAY` message, received by A and B;
- every refusal: recipient without extensions, offline recipient, reserved `AC.` prefix, invalid prefix,
  256-byte payload, unsupported party channel, player under `/chatban`;
- that an AddOn message sent without negotiation is ignored;
- the rate limit: out of a burst of 25 messages, 20 go through and 5 are refused;
- that C never receives a `0xAC` packet.

The protocol is described on the [[ArchRust extensions|EN-ArchRust-extensions]] page.

## Language test

```bash
ARCHCORE_CONF_DIR=config/test archcore sim lang [user] [pass] [character]
```

The same character (`sima` / `SimA` by default) enters the world several times with the `language/1`
capability:

- in French (language announced in `HELLO`): `HELLO_ACK` grants `language/1`, applies `fr` and lists the
  offered languages; the NPC names received are recorded;
- in English: NPC names differ ("<Marchand> Darryl" → "<Merchant> Darryl");
- `TEXT_REQUEST` returns the same names as the view packets, then `SET_LANGUAGE fr` brings them back to
  French; an unknown language (`xx-YY`) falls back to `World.Language`, a malformed code and an unknown kind
  get `INVALID_REQUEST`;
- in "automatic" mode (HELLO without a language): `HELLO_ACK` announces the default language, then a
  `LANGUAGE_ACK` on entry gives the account's language (`en`), and names are in English;
- with the original client (no `HELLO`): no `0xAC` packet, names in the account's language;
- finally the account is set back to French.

`archcore db-init` must have been run (`language` and `localized_text` tables, `account.language` column);
`archcore i18n db fr` is optional, the translated NPC titles serving as fallback.

## Episode 8 values

`archcore import` takes game values from the original server tables ("EP8 tables") and, from the Archonia
client, only names, visuals and purely client tables (`tools/ep8.rs`):

| Rule | Detail |
|---|---|
| Presence | A value row (skill, skill level, item, option, rune, template, recipe, region, shop, teleport point) exists only if it exists in the EP8 table; a row of the EP8 table the client does not know (38 shops, 21 "Trainer" / "Event" NPCs, 5 teleport points, the `NPC Arena Coin` column) is not imported |
| Values | Columns of the EP8 table; Archonia's columns (options' `CategoryName`, runes' `AlwaysSuccess`, refining's `Keep …`, `Critical_Defense_Rate`, monsters' `Regen_HP`…) are not read: the rule falls back to the original neutral value (refined item is new, rune by `Success_Rate`) |
| Names | The client's, joined by TID (`ItemName`, `Name`, options' `Description`) |
| Skills | `skilltemplate.ini`, `skillspec.txt`, `skillconst.txt`, `skillconst2.txt`; the name → TID join uses the EP8 template (930 is "<Battle>Skill Upgrade" there, 524's name is badly encoded on the client side); `skill_template` keeps the client's name and icons |
| Experience | Levels 1 to 100 from the EP8 table, 101 to 121 from the client; with `--webzen`, the whole Webzen curve (1 to 121) |
| Growth | `growupfactor.ini`; template 1276 (ArchLord), missing from the EP8 table, keeps the client's growth |
| NPCs | `npc.ini` merge: client name; EP8 template, position and events (parallel Function / EventID lists, element by element); quests (27), repair (17) and wanted board (32) from the client, which the EP8 table removed; EP8 shop if imported, otherwise the client's; an NPC moved more than 1,000 units off the client's terrain keeps its position; NPCs with a non-EP8 template (2207) and NPCs 814 and 526 dropped. 35 numbers point to another NPC in the EP8 table (Christmas trees, "Event" NPCs instead of title managers, Battle Square supervisors…): those client NPCs keep their values, the EP8 table's are not imported |
| Purely client tables | With `--webzen`, Webzen quests, titles and masteries (see "Webzen source"). Without: quests (39 removed: the 30 citing a non-EP8 monster or item to bring back, and 9 whose "TID;count" reward is an Archonia item — Shard of Rebirth, Tempering Gem…; their emptied groups too), masteries, titles, production, boss window (13 Archonia bosses removed), sieges: kept, without rows citing a non-EP8 TID |
| Damage sharing | `divide` column of the EP8 table (Divine Protection 1, Martyr's Mark 2): the caster takes the share of the party; the bit 16 Archonia added is no longer required |
| Monster regeneration | No original column: ArchCore rule (healed when they return to their spawn point) |

Summary of the last import (copy databases): 16,973 items kept (3,848 dropped), 2,028 templates (428),
1,825 skills (923), 10,910 skill levels (2,042), 5,025 options (1,097), 532 runes (606), 4,541 recipes
(1,190), 300 regions (31), 301 teleport points (5), 557 NPCs (2 from the client, 8 with an Archonia template;
56 of the EP8 table not imported), 144 shops (39), 12 bosses (13); with `--webzen`: 3,235 quests (35), 1,044 quest
groups (2), 780 world objects with quests, 2,768 titles (0), 287 masteries (0), 121 experience levels.

## Webzen source

`archcore import … --webzen <folder>` reads the `ini` folder of the official Webzen client (files encrypted with RC4
over the whole file, key MD5("1111"), or already plain; `tools/webzen.rs`). Its data dates from 2011: it only
replaces tables the EP8 tables do not have, and only for what it cites that exists in the imported EP8 tables.
Nothing is copied into the repository: the import reads the files on disk.

| Table | Webzen files | Rule |
|---|---|---|
| Quests (`quest_template`) | `fr/questtemplate.ini` (3,270 quests, three header lines), `questtemplate.ini` | Values from the `fr/` folder; English texts from the root when it has the quest, otherwise those of `fr/` (often left in Korean); texts per language from `fr/`, `de/`, `esp/` and `portu/`, except those left in Korean or English (`webzen::looks_english`, count in the summary). Dropped: a quest citing a non-EP8 monster, item or skill (none), a quest no kept NPC gives or takes back (except personal quests, `Self_Quest`), a quest following a dropped quest. A world object quest (`GiveNpcName` or `ConfirmNpcName` in digits: the object number) is given and taken back by the object's group (event 27 of the EP8 tables' `obj*.ini`, `quest_object` table). Archonia's 14 quests (TID ≥ 4585, origin not proven) are gone |
| Groups (`quest_group`) | `fr/questgroup.ini`, `questgroup.ini` | Lists from `fr/`, names from the root; a group emptied by dropped quests is removed |
| NPCs (`npc_spawn`) | `npc.ini` | Webzen quest events (function 27) on the NPCs kept by the EP8 merge, when the Webzen NPC has the same name or template |
| Texts (`localized_text`, `client_table`) | `fr/`, `de/`, `esp/`, `portu/` | Name (`quest_name`) and starting dialog (`quest_desc`) in fr, de, es, pt-BR (source `webzen`); each language's texts stored in `client_table` (`questtemplate.ini@<language>`) for the export; a cell left in Korean is not a translation |
| Experience (`level_exp`) | `levelupexp.txt` | Levels 1 to 121, instead of the EP8 table and the client; beyond 2³² from level 113 (64-bit integers everywhere: database, server, packets, ArchRust) |
| Titles (`title_template`) | `titledatatable.txt`, `titlestringtable.txt` | 2,768 titles (Collector, Expert Collector, Natural Enemy, Addict, Killer, Advanced, Storyteller, Researcher), without Archonia's own titles; dropped: non-EP8 cost, skill, or target of a condition or effect (none); kept files stored in `client_table` for the export |
| Masteries (`skill_mastery`) | `skillmastery_high.txt`, `skillmastery_heroic.txt` | Original conditions and TIDs; a single heroic tree per class (the Berserker's second tree, Archonia's berserk mode, is no longer read) |
| Tips (`client_table`) | `tiptext.txt` | 158 banner tips, stored as is for the export, instead of Archonia's 176 (its server rates, Discord, social networks, events); in English, as in both clients |

`Title_Check_N` does not mean the same in both tables: Webzen writes the TID of the first title of the family that
defines the condition (its client reads the column as is), Archonia a type number. ArchCore keeps Webzen's meaning and
maps Archonia's types (`world/titles.rs`, `check::normalize`):

| Condition (Webzen) | Type (Archonia) | Counts |
|---|---|---|
| 1 Collector | — | item Set picked up from a monster (loot), as many as the quantity |
| 10001 Expert Collector | 2 | gathering on a corpse of creature Set (and its deaths with `Title.CollectCountsKills`) |
| 30001 Natural Enemy | — | creature Set killed |
| 40001 Addict | 5 | item Set used |
| 90001 Killer | — | player killed |
| 140001 Advanced | 15 | level |
| 170001 Storyteller | — | quest completed |
| 200001 / 200002 / 200003 Researcher | 25 / 26 / 27 | Alchemy / Cooking / Gathering level |

Effects beyond Archonia's, always on the equipped title: 1 and 2 quest reward experience and gold + Value_1 %, 6
spirit stone Value_1 insertion success + Value_2 points, 8 experience from creature Value_1 + Value_2 %.

Every dropped row and its reason is written to `data/import-webzen.log`; the import prints the count per reason. Last
import (copy databases): 3,235 quests out of 3,270 (3 without a kept NPC: 3296, whose group 391 no NPC carries, 4372
and 4373, which no group cites; 32 following them), 1,044 groups (2 emptied), 780 world objects with quests, 2,768
titles, 287 masteries.

### ArchCore translations

`archcore import … --webzen <ini folder> --traductions <folder>` adds the Webzen texts a language lacks, translated for
ArchCore (`tools/traductions.rs`): one `<language>.tsv` file per code of the `language` table (`en.tsv`, `fr.tsv`,
`pt-BR.tsv`…), UTF-8, one line per text: kind (`quest`, `title`, `group`, `mob`, `line`), TID, field (column of `questtemplate.ini` or
`titlestringtable.txt`, `name` for a group), original text as imported, translation; `line` is a line of the client
texts (TID 0, field = the file it comes from, original = the English line, same numbers in the same order in the
translation); `#` comments a line, `\t`, `\n`
and `\\` are escaped. The folder holds game data: it stays outside any repository (`../data/traductions` next to
ArchCore-core). `--traductions` requires `--webzen`.

| Rule | Effect |
|---|---|
| Original text | A line only applies if the imported cell still holds its original text; otherwise it is "stale" and written to `data/import-webzen.log` |
| Never instead of an original | A cell the language already has (Webzen text of the language, Webzen English client text for `en`, title from the client's language folder at export, `localized_text` row from another source) stays as is |
| Storage | `client_table`: `traduction/questtemplate.ini@<language>`, `traduction/titlestringtable.txt@<language>`, `traduction/questgroup.ini@<language>`, `traduction/textes/lignes@<language>` (kind `line`); `localized_text`: quest names and starting dialogs, source `archcore-traduction` (column widened by migration `202611101000`) |
| Export | `export-client-tables`: Webzen texts of the language, else the language's translation, else the English translation (except `ini_ko`, which keeps Korean); titles: the client's language folder row, else the translated row |
| Next import | All translations are rewritten on each `--webzen` import; without `--traductions`, they leave the database |

The import summary gives, per language, the translated quest and title texts, the stale lines and the client text
lines (a line whose numbers differ from the English one is dropped and written to `data/import-webzen.log`).

## Export for the client

`archcore export-client-tables <folder>` writes, from the world database (`content/` layer included), the
value tables in the client's exact format (`tools/export.rs`), for ArchRust's "server data" folder
(`server-data/` next to `realmlist.wtf`, read before the packs):

- `ini/` and every client language folder (`ini_fr`, `ini_de`…) that has its own copy of the table; client
  file names (`itemdatatable.txt`, `SKILL_CONST.txt`, `RefineryItem2.txt`, `LevelUpExp.txt`…);
- client headers and column order; a column specific to Archonia stays present and empty;
- plain text, CRLF line endings, the folder's code page: CP949 for `ini/` and `ini_ko`, Windows-1252 for
  `ini_fr`, `ini_de`, `ini_es`, `ini_pt`, Shift-JIS for `ini_ja`, GBK for `ini_zh`;
- in a language folder, the client's translated texts are kept, values come from the database;
- client texts (`itemtooltipdesc.txt`, `itemoptiontable.txt`, `skilltooltip.txt`, `npcdialog.txt`, `uimessage.txt`,
  `levelupmessage.txt`, `sysstr.txt`): in every language folder of the game, and in `ini_pt` (Brazilian Portuguese,
  which Archonia lacks), a cell left in English takes Webzen's translation of the same cell, else the one from the
  language's translation memory (`tools/textes.rs`, [[Translation|EN-Translation]] page); headers, names and commands
  never change; the summary gives, per folder, the translated texts and those still in English;
- quests (`questtemplate.ini`): database rows under the client header, texts in the folder's language taken from
  Webzen (`questtemplate.ini@<language>`); groups (`questgroup.ini`): the database's; titles (`titledatatable.txt`,
  `titlestringtable.txt`) and masteries (`SkillMastery_High.txt`, `SkillMastery_Heroic.txt`): files stored by the
  import (Webzen), a title translated by the client keeping its text in a language folder; banner tips
  (`tiptext.txt`): Webzen's, stored by the import, instead of Archonia's (which advertise its server);
  `LevelUpExp.txt`: the database curve (64 bits);
- `tables.toml` at the root: `format`, `fingerprint` ("sha256:…", paths and contents of the files),
  `software`, `generated`.

With `Client.TablesDir` (see [[Configuration|EN-Configuration]]), the world server reads that fingerprint at
start-up and announces it to ArchRust clients (`client-tables/1` capability,
[[ArchRust extensions|EN-ArchRust-extensions]]). The client's Game folder comes from `Client.DataDir`, or
`--game`.

## Character migration

`archcore migrate-ep8` compares characters with the EP8 world database and writes a report per character:
non-EP8 items, options and runes removed, skill levels above the EP8 maximum (140 skills go from 20 to 15
levels), non-EP8 skills. With `--apply`, in one transaction and without destroying anything (table
`ep8_quarantine`, see [[Database|EN-Database]]): non-EP8 items quarantined (with the mail and sales citing
them), non-EP8 options and runes removed, levels brought down to the maximum, non-EP8 skills removed, and a
free skill reset offered to everyone ("skill init" emptied), as the point costs of levels changed. Quests (in
progress or completed) and titles (owned or targeted) missing from the imported tables (after a `--webzen` import)
are reported too, then quarantined with their original row (kinds `quest`, `title`, `title_goal`); an empty quest or
title table is not checked. `--restore n` undoes pass n. Back up the databases (`mariadb-dump`) before `--apply`.

## Original server tables

Monster spawns and the server map are not in the client: they come from the original ArchLord server
tables, included in `data/server-ini` with the map in `world/node_data`. `archcore import` finds them
automatically. Use `--server` to choose another folder:

| File | Content | Table |
|---|---|---|
| `spawndatatable.txt` | What: group, monster template and level, count, respawn delay, siege war. The level kept is the template's in `characterdatatable.txt` (EP8); boss delays come from the client's boss window (`UIBoss.xml`) | `monster_spawn` |
| `spawninstancetable.txt` | Where: position, orientation, radius of each point (a name may have several positions) | `monster_spawn` |
| `world/node_data` (next to it or in the sibling folder) | Map: 16 × 16 segments of 400 units per sector, blocked ground and region | `map_segment` |
| `itemdroptable.txt` | Each monster's own items: count, rate out of 100,000 | `monster_drop` |
| `groupdroprate.txt` | Drop groups: rate, `DropMeditation` sensitivity, level bonus | `drop_group` |
| `droprankrate.txt` | Item ranks given by the monster's drop rank | `drop_rank_rate` |
| `aidatatable.txt` | Monster AI: skills cast (TID;level), HP condition, number of casts, normal hits | `monster_ai` |

```bash
archcore db-init
archcore import
```

Rows of `spawndatatable.txt` without a position in `spawninstancetable.txt` are skipped and counted.

## Unit tests

```bash
cargo test
```

## Reverse engineering

The findings were made with [REA](https://github.com/morluto/rea) and Ghidra 12. The approach is
described on the [[Reverse engineering|EN-Reverse-engineering]] page.
