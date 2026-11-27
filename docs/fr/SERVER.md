# Servir un tableau sans écran

*English version: [../SERVER.md](../SERVER.md)*

`inkboard-server` sert un fichier `.inkboard`, ou [tous les tableaux d'un dossier](#un-dossier-entier), comme [sessions
partagées](SHARING.md) sur une machine sans écran. Les invités rejoignent avec les liens habituels, depuis un navigateur ou depuis
l'application, et les fichiers sont enregistrés au fil de leur travail. Personne n'est là pour les accepter.

> **État.** Nouveau et peu utilisé. Il se compile depuis les sources ou avec Docker ; aucun binaire ni image n'est publié.

## Lancer

```bash
cargo run --release -p inkboard-server -- serve plan.inkboard --create
```

Les liens sont écrits dans `plan.inkboard.links` (`--show-links` les affiche aussi). Arrêt par Ctrl+C, SIGTERM ou en fermant le terminal (sous Windows, Ctrl+Break aussi) : les invités sont
prévenus, le tableau est enregistré, le réseau est fermé.

Un serveur lancé par un programme qui a désactivé Ctrl+C pour lui (sous Windows, par exemple dans un nouveau groupe de processus)
ignore Ctrl+C : arrêtez-le autrement, par Ctrl+Break ou en fermant sa fenêtre, ou par SIGTERM ailleurs.

Avec Docker :

```bash
docker build -f packaging/docker/server.Dockerfile -t inkboard-server .
docker run -d --name board -v "$PWD/boards:/data" inkboard-server serve plan.inkboard --create
```

Le conteneur tourne avec l'utilisateur 10001, qui doit pouvoir écrire dans le dossier monté.

## Un dossier entier

```bash
cargo run --release -p inkboard-server -- serve tableaux/
```

Donnez un dossier au lieu d'un fichier et un seul processus sert tous les tableaux qu'il contient. Ils partagent l'identité réseau et le
relais du serveur ; chacun a ses clés, ses liens (`<nom>.inkboard.links`), ses invités, son fichier et son verrou. Les liens marchent
avec la même application et la même page web qu'avant. Les lignes du journal qui concernent un tableau commencent par son nom, comme
`[plan] saved ...`. Avec Docker :

```bash
docker run -d --name tableaux -v "$PWD/tableaux:/data" inkboard-server serve /data
```

**Quels fichiers.** Les fichiers `.inkboard` ordinaires du dossier lui-même : pas de sous-dossier, pas de lien symbolique. Le nom du
tableau est le nom du fichier sans `.inkboard` ; espaces et accents sont admis. Il compte 1 à 100 caractères, aucun de
`\ / : * ? " < > |`, aucun caractère de contrôle ou invisible (ni d'autre espace que l'espace ordinaire), ni point ni espace au début
ou à la fin, et n'est pas un nom réservé par Windows (`CON`, `NUL`, `COM1`..., y compris avant un point : `con.old`). Deux noms qui ne
diffèrent que par la casse n'en font qu'un. Les formes composée et décomposée d'une lettre accentuée (macOS peut produire l'une ou
l'autre) comptent comme deux noms différents. Un fichier refusé est signalé une fois au journal.

**Pendant qu'il tourne.** Le dossier est relu toutes les 5 secondes.

- Un nouveau fichier est servi, avec de nouvelles clés et de nouveaux liens. Le serveur ne crée pas de tableaux de lui-même :
  `--create` vaut pour un fichier.
- Un fichier retiré arrête son tableau et ses invités sont prévenus. Les modifications pas encore écrites vont dans
  `.inkboard-server/removed/<nom>-<date>.inkboard` (date en temps universel), jamais de nouveau dans le dossier.
- Renommer, c'est retirer puis ajouter : le tableau reçoit de nouveaux liens.
- **Les liens d'un tableau retiré prennent fin après 5 minutes.** Un fichier revenu avant (un outil de synchronisation qui le remplace,
  un fichier déplacé puis remis) garde ses liens. Après 5 minutes, le serveur supprime `<nom>.inkboard.serve` et `<nom>.inkboard.links`
  et le dit au journal ; un fichier qui reprend ensuite ce nom reçoit de nouveaux liens. Jusque-là, un fichier de ce nom, quel que soit
  son contenu, s'ouvre aux anciens liens. Le fichier `.serve` note depuis quand le tableau manque : redémarrer le serveur ne relance ni
  ne saute le délai ; un tableau trouvé absent au démarrage sans rien de noté est compté à partir de ce démarrage. Après un démarrage,
  le serveur attend aussi d'avoir vu lui-même le tableau manquer pendant une minute, quelle que soit l'absence notée.
  Un tableau devenu un dossier ou un lien symbolique compte comme absent. Sortir un tableau *avec* son fichier `.serve` puis les
  remettre garde ses liens, quelle que soit la durée : le serveur n'a alors rien à compter.
- **Limites de cette règle.** Ce qui se passe pendant que le serveur est arrêté ne se voit pas : un tableau retiré puis remis, ou
  remplacé par un autre fichier du même nom, pendant l'arrêt garde ses liens, même s'il manquait quand le serveur s'est arrêté. Pour
  couper les liens tout de suite, arrêtez le serveur et supprimez `<nom>.inkboard.serve`. Pendant que le serveur tourne, régler l'horloge
  de la machine ne change rien. Le temps passé à l'arrêt est lu sur cette horloge : reculée, rien n'en est compté ; avancée entre-temps,
  les liens d'un tableau absent peuvent prendre fin après la seule minute que le serveur a vue lui-même.
- Un tableau est lu à l'arrivée de son premier invité, puis reste en mémoire jusqu'à l'arrêt du serveur. Un fichier abîmé, ou d'une
  version plus récente, est donc signalé à ce moment-là ; ses invités voient seulement que le serveur est injoignable, et les autres
  tableaux continuent. Il est relu quand sa taille ou sa date de modification change, pas à chaque invité qui essaie.
- Si un autre programme modifie un fichier, la copie enregistrée à côté (`<nom>.conflict-<numéro>.inkboard`) n'est pas servie tant que
  ce serveur tourne. Après un redémarrage, c'est un tableau du dossier comme un autre.

**Limites d'un dossier.** Au plus `--max-boards` tableaux (50), pris dans l'ordre des noms ; les autres sont signalés et attendent une
place. `--max-guests` et les quotas des invités valent pour chaque tableau. Au plus 64 connexions à la fois peuvent être en attente
d'avoir dit quel tableau elles demandent, 5 secondes chacune ; quand toutes ces places sont prises, une nouvelle venue prend celle de
l'une d'elles, choisie au hasard. Cela limite ce qu'un inconnu peut occuper, pas la gêne que cause un déluge de connexions.

**Tableaux refusés.** Un seul serveur sert un dossier, et un tableau servi par `serve <fichier>` ne l'est pas en même temps par le
dossier, ni l'inverse. Un fichier `.serve` note le tableau pour lequel il a été créé : copié vers un autre tableau, ou renommé avec le
sien, il est refusé et le journal dit de le supprimer pour créer de nouveaux liens. Deux tableaux dont les fichiers contiennent les
mêmes clés ne sont jamais servis tous les deux. Un fichier `.serve` écrit par `serve <fichier>` n'est pas repris : le tableau n'est pas servi et le fichier reste tel quel ; supprimez-le pour créer
de nouveaux liens. De même, `serve <fichier>` refuse le fichier `.serve` d'un dossier.

**Nouveaux liens.** Arrêtez le serveur, puis relancez-le avec `--new-links <nom>` (à répéter pour plusieurs tableaux) ou
`--new-links --all`. Supprimer un fichier `.serve` pendant que le serveur tourne ne révoque rien. Le nom d'un tableau peut contenir des
caractères que votre terminal lit comme des commandes, tels que `$` ou un accent grave isolé : mettez-le entre apostrophes simples,
jamais entre guillemets (un nom qui contient une apostrophe demande l'écriture propre à votre terminal). C'est pourquoi les fichiers
`.links` ne donnent aucune commande toute faite.

## Un agent sur le serveur (`--agent`)

Un agent MCP lancé **sur la même machine** peut dessiner sur les tableaux servis avec le programme habituel [`inkboard-mcp`](MCP.md) et
ses outils habituels. Les invités voient ses modifications en direct, et l'endroit où il travaille. Sans `--agent`, rien de tout cela
n'existe : aucun port n'est ouvert.

```bash
inkboard-server serve boards/ --agent
```

Configurez ensuite le client MCP de l'agent avec la commande `inkboard-mcp` et les arguments

```
--root boards/ --live-file boards/.inkboard-server.live.json
```

Pour un seul tableau, `serve plan.inkboard --agent` publie `plan.inkboard.live.json`. Le serveur indique le fichier au démarrage. Sans
`--live-file`, `inkboard-mcp` s'adresse à l'application, pas au serveur. Avec Docker, l'agent tourne dans le conteneur (le port n'est
jamais publié) :

```bash
docker run -d --name boards -v "$PWD/boards:/data" inkboard-server serve /data --agent
docker exec -i boards inkboard-mcp --root /data --live-file /data/.inkboard-server.live.json
```

**Quel tableau.** `path` le désigne. Pour un dossier il est obligatoire ; pour un seul tableau il est facultatif. Un chemin du dossier
servi qui n'est pas servi (nom refusé, au-delà de `--max-boards`, dans un sous-dossier, absent) est une erreur. Un chemin hors du dossier
est traité par `inkboard-mcp` lui-même sur le fichier, dans la limite de `--root`. Le serveur n'accepte que des chemins absolus : lancez
`inkboard-mcp` avec `--root`.

**Ce qu'il fait.** L'agent écrit en tant qu'hôte. L'annulation d'un invité ne retire que ses propres modifications, et laisse tel quel ce
que l'agent a changé ensuite. L'agent n'a pas d'outil d'annulation : revenir en arrière passe par un
[point de restauration](#points-de-restauration). Les modifications sont enregistrées comme celles des invités (`save_board` écrit tout de
suite). Le journal dit `agent: <outil> on <tableau>`, jamais un argument, un texte ni le jeton.

**Ce que les invités écrivent n'est pas fiable.** Quiconque a un lien peut poser du texte sur un tableau, y compris pour pousser l'agent à
lire ou écraser des fichiers. Chaque réponse du serveur porte donc `untrusted_text`, et les objets modifiés en dernier par un invité de la
session en cours portent `author`. Le serveur refuse toujours `export`, `add_image` et `render` avec `output` ; `render` sans `output`
reste permis. Dans le dossier servi, l'agent peut créer un nouveau tableau `.inkboard` (servi dans les 5 secondes) mais jamais écraser un
fichier. Ces règles ne lient que les outils d'Inkboard : un agent qui dispose aussi d'un terminal ou d'outils de fichiers n'est pas
retenu par elles. Ne lui donnez pas plus que nécessaire.

**Qui peut l'atteindre.** Le port est sur `127.0.0.1` : tous les comptes de la machine peuvent s'y connecter, et seul le jeton protège. Le
jeton change à chaque démarrage et figure dans le fichier de découverte, lisible par son seul propriétaire sous Linux et macOS (sous
Windows, les droits du dossier s'appliquent). Le fichier est supprimé à l'arrêt ; après un plantage il en reste un périmé, que le
démarrage suivant avec `--agent` remplace. Après trois jetons faux, chaque autre attend une seconde, et le journal les signale au plus une
fois par minute.

**Un appel à la fois.** Le serveur exécute un appel par tour de boucle, et **rien d'autre n'est servi pendant qu'un appel tourne** : un très
gros `render` ou `batch` fait attendre les invités de tous les tableaux. Un appel sans réponse après 29 secondes reçoit « the server is
busy ». Un tour de plus de 2 secondes est signalé dans le journal.

## Points de restauration

Avec `--agent`, le serveur garde une copie du tableau avant que l'agent ne le modifie : avant la première modification d'une séance (une
séance se termine après dix minutes sans modification de l'agent) et avant tout appel qui supprime quelque chose. Si la copie ne peut pas
être écrite, l'appel est refusé et rien ne change. Les 20 plus récentes sont gardées par tableau, dans `.inkboard-server/restore/` à côté
du tableau ; tant que la séance dure, la copie de son début n'est pas supprimée pour faire de la place.

Pour les lister, ou en remettre une, **serveur arrêté** :

```bash
inkboard-server restore boards/plan.inkboard
inkboard-server restore boards/plan.inkboard auto-001800000000-000.inkboard.json
```

Une restauration remplace tout le tableau, **y compris ce que les invités ont fait après le point**. Le contenu du fichier est d'abord
gardé comme nouveau point (ou, s'il est illisible, comme fichier `damaged-...` à côté des points) : une restauration peut donc être
défaite. Les points sont retrouvés par le chemin absolu du tableau : désignez-le comme il était servi. Après le déplacement ou le
renommage d'un dossier ou d'un tableau, ses anciens points restent sur le disque mais ne sont plus listés pour lui.

## Options

| Option | Effet |
|---|---|
| `--create` | crée un tableau vide quand le fichier n'existe pas |
| `--name <nom>` | nom affiché dans la liste des participants (`Server` par défaut) |
| `--max-guests <n>` | invités présents en même temps sur un tableau (10 par défaut) |
| `--max-boards <n>` | dossier seulement : tableaux servis en même temps (50 par défaut) |
| `--relay <url>` | relais à utiliser, retenu pour les démarrages suivants |
| `--hide-addresses` | ne met pas les adresses IP du serveur dans les liens |
| `--new-links` | nouvelles clés : les liens déjà donnés ne marchent plus. Pour un dossier : `--new-links <nom>` ou `--new-links --all` |
| `--show-links` | affiche aussi les liens |
| `--web-page <url>` | page ouverte par les liens navigateur |
| `--agent` | permet à un agent de la machine de dessiner, par `inkboard-mcp` ([ci-dessus](#un-agent-sur-le-serveur---agent)) |

## Un lien vaut accès

**Quiconque a un lien entre, avec les droits de ce lien** (modification ou lecture seule). Ni approbation ni mot de passe. Ne donnez les
liens qu'à des personnes de confiance, et lancez `serve --new-links` pour mettre fin à ceux déjà donnés. Révoquer demande un
redémarrage et coupe tous les liens du tableau, pas celui d'une personne. Les tableaux d'un dossier partagent une identité réseau :
qui a le lien de l'un sait joindre le serveur, mais chaque tableau ne s'ouvre qu'avec ses propres clés.

## Les fichiers à côté du tableau

| Fichier | Contenu |
|---|---|
| `<tableau>.serve` | identité réseau du serveur, les deux clés de lien, le relais. **Secret** : avec lui, on peut se faire passer pour ce serveur. Sauvegardez-le si les liens doivent survivre à un changement de machine. |
| `<tableau>.links` | les liens, réécrits à chaque démarrage. **Secret** aussi. |
| `<tableau>.lock` | un seul serveur par tableau |

Pour un dossier, `<nom>.inkboard.serve` ne contient que le nom du tableau, ses deux clés de lien, un compteur et, tant que le tableau
manque, depuis quand. Le dossier reçoit :

| Fichier | Contenu |
|---|---|
| `.inkboard-server.json` | identité réseau du serveur, relais, nombre de démarrages. **Secret** : sauvegardez-le avec les fichiers `.serve`. |
| `.inkboard-server.lock` | un seul serveur par dossier |
| `.inkboard-server/removed/` | modifications non écrites de tableaux retirés pendant qu'ils étaient servis ; le serveur ne les supprime jamais |
| `.inkboard-server.live.json`, `<tableau>.live.json` | avec `--agent` : port, jeton et processus du serveur local. **Secret** ; supprimé à l'arrêt. |
| `.inkboard-server/restore/` | avec `--agent` : points de restauration ; ils restent quand un tableau est retiré |

Sous Linux et macOS, les fichiers qui contiennent des secrets ne sont lisibles que par leur propriétaire ; sous Windows, les droits du
dossier s'appliquent. Le journal ne contient jamais de clé, de lien ni de contenu d'un tableau ; il montre les noms choisis par les
invités.

## Ce qui survit à un redémarrage

- Les liens déjà donnés restent acceptés : même identité, mêmes clés, même relais. Leur texte peut différer après un redémarrage, car il
  contient aussi les adresses directes du serveur, qui changent ; le fichier `.links` contient le texte actuel.
- Le tableau tel qu'enregistré : environ deux secondes après la dernière modification, au plus tard toutes les dix secondes, et à l'arrêt.
- Un invité connecté lors d'un **arrêt normal** est prévenu que la session est finie ; rouvrir le lien le fait revenir.
- Un invité connecté lors d'un **plantage** se reconnecte seul. Ses modifications non envoyées sont abandonnées, et il en est averti.

Si un autre programme modifie le fichier pendant qu'il est servi, le serveur le laisse tel quel et enregistre désormais dans
`<tableau>.conflict-<numéro>.inkboard`.

## Réseau

Le serveur doit pouvoir joindre un relais : un navigateur passe toujours par là. Par défaut, le premier démarrage choisit un des relais
publics de n0 et le garde, car les liens le nomment ; s'il devient injoignable, le serveur refuse de démarrer et `--relay` en choisit un
autre (les liens changent alors). Pour héberger le vôtre : [RELAY.md](RELAY.md). Le trafic est chiffré entre le serveur et chaque invité ;
le relais ne peut pas le lire. Le serveur, lui, détient le tableau en clair.

Les liens contiennent aussi les adresses du serveur (publique et locales), pour que les invités tentent un chemin direct : quiconque a
un lien les apprend. `--hide-addresses` les retire : les invités passent alors par le relais, même si un invité connecté peut encore
les apprendre quand un chemin direct s'établit.

Aucun port à ouvrir, et le serveur ne sert aucune page web : les liens navigateur ouvrent la page publiée, qui doit parler la même
version du protocole de partage que le serveur.

## Limites

- Un dossier ne sert que ses propres fichiers, pas ceux de ses sous-dossiers ; un tableau, une fois lu, reste en mémoire jusqu'à l'arrêt.
- Un invité ne peut pas changer les verrous : ce qui est verrouillé dans le fichier le reste pendant qu'il est servi.
- On ne peut pas exclure un invité en particulier. Quiconque a un lien, même de lecture seule, peut prendre toutes les places libres et
  les garder ; la seule réponse est `--new-links`, qui coupe les deux liens.
- `--new-links` ne change pas l'identité réseau du serveur : un ancien détenteur sait toujours où frapper. Pour la changer aussi,
  supprimez `<tableau>.serve`, ou `.inkboard-server.json` pour un dossier (tous les liens changent).
- Le journal n'est pas découpé. Avec Docker, réglez-le, par exemple `--log-opt max-size=10m --log-opt max-file=3`.
