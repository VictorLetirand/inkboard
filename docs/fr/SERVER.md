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
| `--mirror <dossier>` | dossier seulement : garde une copie du dossier dans un autre dossier (disque ou bucket monté), voir « Une copie ailleurs » |
| `--relay <url>` | relais à utiliser, retenu pour les démarrages suivants |
| `--hide-addresses` | ne met pas les adresses IP du serveur dans les liens |
| `--new-links` | nouvelles clés : les liens déjà donnés ne marchent plus. Pour un dossier : `--new-links <nom>` ou `--new-links --all` |
| `--show-links` | affiche aussi les liens |
| `--web-page <url>` | page ouverte par les liens navigateur |
| `--agent` | permet à un agent de la machine de dessiner, par `inkboard-mcp` ([ci-dessus](#un-agent-sur-le-serveur---agent)) |
| `--http [adresse:port]` | dossier seulement : [la page d'accueil](#la-page-daccueil---http) (défaut `127.0.0.1:8090`) |
| `--password-file <fichier>` | mot de passe de la page d'accueil (sinon `INKBOARD_PASSWORD`) |
| `--public-url <https://...>` | adresse vue par les navigateurs, derrière un proxy |
| `--plain-http` | laisser la page écouter au-delà de la machine sans HTTPS |
| `--allow-host <nom>` | un autre nom auquel la page répond |
| `--web-dir <dossier>` | client web construit à servir sous `/app/` |
| `--max-import-mb <n>` | plus gros fichier importé par la page (défaut 32, 256 au plus) |
| `--mcp-http` | dossier seulement : [un agent à distance](#un-agent-à-distance---mcp-http) sur `/mcp` de la page d'accueil |
| `--mcp-token-file <fichier>` | son jeton (32 caractères au moins, différent du mot de passe de la page) |
| `--mcp-read-only` | l'agent à distance peut seulement regarder et rendre |

## La page d'accueil (`--http`)

Pour un dossier servi, une page web peut lister les tableaux (avec le nom du document de ceux en mémoire et les invités connectés),
créer et importer des tableaux, montrer les liens d'un tableau et en refaire. Sans `--http`, rien de tout cela n'existe et aucun port
n'est ouvert. Elle est refusée pour un fichier seul.

```bash
printf '%s\n' 'une longue phrase secrète' > password.txt && chmod 600 password.txt
inkboard-server serve boards/ --http --password-file password.txt     # http://127.0.0.1:8090/
```

`--http 127.0.0.1:9000` choisit une autre adresse. La page ne démarre jamais sans un mot de passe d'**au moins 12 caractères**, lu une
fois :

- dans `--password-file <fichier>` (recommandé ; la fin de ligne est retirée), ou
- dans la variable `INKBOARD_PASSWORD`, qui **reste dans l'environnement du processus** : d'autres outils du même compte, ou
  `docker inspect`, peuvent l'y lire.

Pour le changer, redémarrer le serveur (toutes les sessions tombent). La page elle-même est en anglais.

**Ce qu'elle fait.** Créer (mêmes noms que les fichiers d'un dossier, jamais un nom déjà pris, casse ignorée). Importer un fichier
`.inkboard` d'au plus `--max-import-mb` (32) : ce doit être un tableau que cette version lit, il est **réécrit** à partir de ce que le
serveur en a compris, et il ne remplace jamais un fichier. Liens : les quatre liens d'un tableau, montrés dans cette seule réponse.
Nouveaux liens : après confirmation, comme `--new-links`, tout de suite ; les invités présents restent. **Ce qu'elle ne peut pas
faire, exprès :** supprimer, renommer ou écraser un tableau, télécharger son contenu, lire le journal, changer le mot de passe ou une
option. Pour supprimer un tableau, retirer son fichier du dossier.

### Le client web (`--web-dir`)

`--web-dir <dossier>` sert le [client web](WEB.md) sous `/app/`, à **quiconque atteint le port, sans le mot de passe** : les invités
n'ont qu'un lien. Le construire avec `scripts/build_web.sh` (ou `.ps1`) ; le dossier est `crates/inkboard-app/web/dist`. La
construction y écrit `inkboard-version.txt`, et le serveur refuse de démarrer avec un client d'une autre version. La page des liens
propose alors « Open here ». Avec `--public-url` en plus, les liens navigateur (de la page et des fichiers `.links`) ouvrent
`<public-url>/app/` ; sinon ils gardent `--web-page`. Aucun dossier n'est listé et aucun lien symbolique n'est suivi. La compression
est laissée à un proxy. Tout ce que contient ce dossier est public : le serveur refuse de démarrer si le dossier servi ou le fichier
du mot de passe s'y trouve.

### Derrière un proxy, ou sur le réseau local

La page parle HTTP en clair. Elle n'écoute que sur la machine, sauf si vous dites comment elle est protégée :

- **Un proxy inverse en HTTPS** (recommandé) : `--public-url https://boards.example`. Le cookie est alors `Secure`, et les actions ne
  sont acceptées que depuis cette adresse. Le proxy doit transmettre l'en-tête `Host` tel quel (nginx :
  `proxy_set_header Host $host;` et `proxy_http_version 1.1;`), servir la page à la racine de son nom (pas de sous-chemin), et c'est là que se met HSTS.
- **HTTP en clair sur un réseau auquel vous acceptez de l'exposer :** `--plain-http`, par exemple
  `--http 192.168.1.5:8090 --plain-http`. **Qui écoute ce réseau lit le mot de passe, la session et les liens.** Le serveur le dit au
  démarrage et sur chaque page.

Le serveur ne répond qu'à `127.0.0.1`, `localhost` et `[::1]` avec son port, à son adresse d'écoute et à l'hôte de `--public-url` ;
tout le reste reçoit le statut 421 (cela bloque le rebinding DNS). Ajouter d'autres noms avec `--allow-host nas.local` (répétable).

### Avec Docker

L'image contient le client web dans `/usr/share/inkboard/web`. Dans le conteneur, la page doit écouter sur `0.0.0.0`, ce qui demande
`--plain-http` ou `--public-url` ; **ne publier le port que sur la boucle locale de l'hôte** (`-p 8090:8090` le publierait sur toutes
les interfaces) :

```bash
docker run -d --name boards -p 127.0.0.1:8090:8090 -v "$PWD/boards:/data" \
  -v "$PWD/password.txt:/run/secrets/inkboard_password:ro" inkboard-server \
  serve /data --http 0.0.0.0:8090 --plain-http --password-file /run/secrets/inkboard_password \
  --web-dir /usr/share/inkboard/web
```

L'avertissement sur HTTPS s'affiche ici aussi : le serveur ne peut pas savoir que le port n'est publié qu'en local. Le fichier doit
être lisible par l'utilisateur 10001. Si vous publiez un autre port (`-p 127.0.0.1:9000:8090`), ajoutez
`--allow-host 127.0.0.1:9000`. Derrière un proxy HTTPS, utiliser `--public-url` à la place de `--plain-http`.

### Page d'accueil : ce qu'elle protège et ne protège pas

Elle protège le registre contre : quelqu'un qui atteint le port sans le mot de passe ; un autre site ouvert dans votre navigateur
(chaque action exige son `Origin` et un jeton de votre session ; le cookie est `HttpOnly` et `SameSite=Strict` ; la page ne peut pas
être mise dans un cadre) ; le rebinding DNS ; un nom de tableau ou de document contenant du balisage. Les sessions finissent après
8 heures sans requête, après 7 jours au plus, à la déconnexion ou au redémarrage du serveur ; 16 au plus.

**Les essais sont limités pour tout le monde à la fois** (pas par adresse, qu'un proxy masque) : après 5 échecs en une minute chaque
essai attend une seconde, après 20 toute connexion est refusée pendant 5 minutes. Quelqu'un peut donc vous empêcher de vous connecter,
mais jamais fermer les tableaux ; les sessions déjà ouvertes continuent.

Elle ne protège **pas** contre :

- qui écoute le réseau quand il n'y a pas de HTTPS ;
- **un autre programme servant sous le même nom d'hôte** : les navigateurs envoient un cookie à tous les ports d'un hôte. Avec la page
  sur `127.0.0.1`, un autre compte de la machine qui fait tourner un serveur web sur un autre port et amène votre navigateur à le
  visiter reçoit le cookie de session et peut s'en servir. Sur une machine partagée, se déconnecter après usage, ou donner à la page un
  nom à elle ;
- quelqu'un qui occupe le port : 32 connexions à la fois, une requête par connexion, des en-têtes de 16 Kio en 10 secondes, une
  requête en 60 secondes (un import, 120). Un téléchargement très lent du client sous `/app/` est coupé par la même limite ; un proxy
  qui met en tampon l'évite ;
- un défaut du client web : il vient de la même origine que la page d'accueil, et aucune politique de contenu stricte ne le contraint
  encore. Le risque est faible (les tableaux sont dessinés sur un canvas, jamais en HTML) ;
- une machine, un proxy ou un navigateur compromis.

**Journal.** Chaque requête est une ligne `http: <adresse> <méthode> <chemin> <statut>`, chaque connexion refusée et chaque action une
de plus, avec le nom du tableau. Jamais de mot de passe, de session, de lien ni rien d'un tableau. Derrière un proxy, l'adresse est
celle du proxy. Les requêtes trop mal formées pour être lues reçoivent une réponse de la bibliothèque HTTP elle-même, sans les
en-têtes de la page et sans ligne au journal.

## Un agent à distance (`--mcp-http`)

Un client IA sur **une autre machine** peut dessiner sur les tableaux d'un dossier servi par `/mcp` de la page d'accueil
([MCP](https://modelcontextprotocol.io) sur HTTP, réponses en JSON seulement). Il faut `--http`, un dossier et un jeton. Sans
`--mcp-http`, `/mcp` n'existe pas (statut 404, comme toute page absente).

> **Le jeton donne l'écriture sur tous les tableaux du dossier.** Quiconque a un lien d'un tableau peut y écrire, et un texte écrit par
> un invité peut chercher à manipuler l'agent (injection d'instructions) : les réponses qui montrent un tableau marquent ce que les
> invités ont écrit comme non fiable, mais c'est le client et son modèle qui décident quoi en faire. Ne donnez le jeton qu'au client
> voulu, servez avec `--mcp-read-only` quand il n'a pas besoin de dessiner, et pensez aux points de restauration (plus haut).

```bash
inkboard-server mcp-token > mcp-token.txt && chmod 600 mcp-token.txt        # 32 octets aléatoires, en texte
inkboard-server serve boards/ --http --password-file password.txt \
  --mcp-http --mcp-token-file mcp-token.txt                                  # ajoutez --mcp-read-only pour seulement regarder
```

- **Le jeton** est lu une fois dans le fichier (`--mcp-token-file` : ni variable d'environnement ni argument) : 32 caractères au moins,
  ASCII visible, et **différent du mot de passe de la page** (le serveur refuse de démarrer s'ils sont égaux). Pour le changer,
  remplacez le fichier et redémarrez ; pour retirer l'accès, redémarrez sans `--mcp-http`.
- **Hors de la machine**, les règles de la page s'appliquent : `--public-url https://...` derrière un proxy HTTPS (recommandé, le jeton
  voyage dans un en-tête) ou `--plain-http` ; sinon le serveur ne démarre pas, et rien n'est écrit avant.
- **Les tableaux sont nommés, jamais atteints par un chemin.** `path` vaut `Plan` ou `Plan.inkboard` ; un séparateur, `..`, une lettre
  de lecteur ou une autre extension sont refusés. L'agent n'a aucun accès aux fichiers de la machine : ni `export`, ni `add_image`, ni
  `render` avec `output` (sans lui, `render` rend une image), ni `save_board` (le serveur enregistre). Ces outils ne sont pas listés,
  et refusés s'ils sont appelés. `create_board` crée un tableau vide par son nom et n'en remplace jamais. Avec `--mcp-read-only`, seuls
  les outils qui regardent sont listés et acceptés.
- **Mêmes protections que l'agent local** : l'appel s'exécute là où ceux de `--agent` s'exécutent, un point de restauration est écrit
  avant le premier changement d'une session et avant toute suppression ([points de restauration](#points-de-restauration)), et ce que
  les invités ont écrit est marqué non fiable. `--agent` et `--mcp-http` sont indépendants et peuvent coexister.
- **Protocole.** `POST /mcp` avec `Authorization: Bearer <jeton>` et `Content-Type: application/json` : `initialize`,
  `notifications/initialized`, `ping`, `tools/list`, `tools/call` ; toute autre méthode est « method not found ». Pas de lot, pas de
  flux d'évènements (`GET` et `DELETE` donnent 405), pas de session, rien de gardé ouvert.
- **Ce qui le protège.** Le jeton à chaque requête, comparé en temps constant (sinon 401, sans détail). Aucun cookie n'est lu, et une
  requête qui porte un en-tête `Origin` (donc venue d'une page web) est refusée en 403 : aucun navigateur ne peut l'appeler. La
  vérification de `Host` de la page s'applique. Les échecs sont limités comme ceux de la page, avec **leur propre compteur** : bloquer
  `/mcp` ne bloque pas la page, ni l'inverse. Un blocage est global (n'importe qui peut en provoquer un) : **un jeton valide est donc accepté même pendant un blocage** ; les jetons faux ou absents restent bloqués. Le corps est lu après l'acceptation du jeton, 8 Mio au plus. Un appel s'exécute à la fois,
  par la file que la page utilise ; un second reçoit « occupé » (503) au lieu d'attendre ; les invités ne sont jamais retenus par une
  connexion lente.
- **Journal.** `mcp: <outil> on <tableau>: ok` ou `refused`, et les essais refusés du jeton. Jamais un jeton, un argument ou un texte. L'agent ne reçoit jamais de chemin du serveur dans une erreur : un message générique, le détail est au journal.

Configurer un client (la forme exacte dépend du client ; il doit envoyer l'en-tête à chaque requête) :

```json
{ "mcpServers": { "inkboard": {
    "type": "http", "url": "https://boards.example/mcp",
    "headers": { "Authorization": "Bearer <le contenu de mcp-token.txt>" } } } }
```

Avec Docker, ajoutez les options et le fichier de jeton à la commande de [la page d'accueil](#avec-docker), par exemple
`-v "$PWD/mcp-token.txt:/run/secrets/inkboard_mcp_token:ro"` et `--mcp-http --mcp-token-file /run/secrets/inkboard_mcp_token`.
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

## Une copie ailleurs (`--mirror`)

`inkboard-server serve tableaux --mirror /mnt/copie` garde le dossier servi et un second dossier en phase, pour que le serveur puisse
tourner sur une machine dont le disque est jeté (conteneur, VM) et repartir ailleurs sans rien perdre ni changer ses liens.

- Au démarrage, avant de servir, les fichiers que la copie contient et que le dossier servi n'a pas sont rapatriés : tableaux, clés des
  liens, et identité du serveur (les liens donnés avant marchent donc encore). Un fichier présent des deux côtés avec un contenu différent n'est **pas** remplacé : il est signalé et laissé tel quel des deux côtés. Une exception : le dossier servi se souvient de ce qu'il a vu à chaque passage (le fichier `.mirror-state`, jamais copié, lié à la destination). Un dossier inchangé depuis, relancé après qu'un autre serveur a travaillé sur la copie, prend donc le fichier plus récent de la copie au lieu de servir l'ancien. Un fichier que la copie n'a plus, et qui n'a pas changé ici depuis, est mis de côté dans `.mirror-aside/` (jamais supprimé). Un fichier changé des deux côtés reste un conflit.
- Toutes les dix secondes, et une dernière fois à l'arrêt, ce qui a changé dans le dossier servi est copié vers le miroir, et ce qui a été supprimé y est supprimé. Les fichiers de verrou restent locaux. Si le dossier servi est vide alors que la copie ne l'est pas, rien n'est supprimé de la copie (un disque non restauré ne doit pas la vider).
- **Plusieurs serveurs sur une copie : un travaille, les autres attendent.** Avant de lire quoi que ce soit dans la copie, un serveur prend le droit d'y travailler (un objet bail, `leases/server`, pris et renouvelé par des écritures conditionnelles). Un second serveur lancé sur la même copie le dit et attend ; quand le premier s'arrête (il rend le droit) ou meurt (il ne renouvelle plus pendant `--mirror-lease-seconds`, 30 par défaut), le serveur en attente prend le relais : il remplit son dossier depuis la copie (tableaux, clés des liens et identité, donc **les liens donnés avant continuent de marcher**) et sert. Un serveur qui ne peut pas renouveler le droit pendant les deux tiers de ce temps arrête de servir, et celui qui constate qu'un autre a pris le relais s'arrête aussitôt et ne copie plus rien. Cela donne un serveur de secours, une mise à jour progressive, et une machine remplaçable.
- Une reprise après un plantage perd ce que le serveur mort n'avait pas encore copié (dix secondes de travail au plus). Les horloges des machines doivent s'accorder à quelques secondes près (la fin du bail est une heure du jour). Avec un *dossier* comme miroir, la première prise est sûre, mais deux serveurs en attente qui reprennent un bail expiré au même instant ne le sont pas (utilisez un bucket).
- Non couvert : **deux serveurs qui servent des tableaux différents en même temps** depuis une même copie. Un lien désigne un serveur (son adresse et son identité) : un tableau devrait être joignable par un lien qui pointe vers le serveur qui le détient, ce qui demande une conception à part (voir STORAGE_BACKENDS.md).
- Si quelqu'un modifie entre-temps un tableau de la copie, le serveur le remarque (la version a changé), le dit, et
- **La copie contient les clés des liens** (comme le dossier) : donnez-lui la même protection. Sous Linux et macOS, les fichiers créés dans un miroir ne sont lisibles que par leur propriétaire.
- **Un bucket** (compatible S3 : Cloudflare R2, AWS S3, MinIO) : `--mirror s3://bucket/prefixe --s3-endpoint https://<compte>.r2.cloudflarestorage.com`, avec les clés d'un jeton limité à ce bucket dans l'environnement (`INKBOARD_S3_ACCESS_KEY_ID`, `INKBOARD_S3_SECRET_ACCESS_KEY` ; `AWS_ACCESS_KEY_ID` et `AWS_SECRET_ACCESS_KEY` sont lues aussi). Les clés ne sont jamais prises sur la ligne de commande ni affichées. La région est `auto` (R2) ; `--s3-region` la change. Une adresse `http://` n'est acceptée que pour un service sur la même machine.
- **Vérifié et non vérifié.** Les requêtes sont signées comme dans la documentation d'AWS (les exemples publiés donnent les mêmes signatures) et l'ensemble est testé contre un faux serveur des appels utilisés. Il n'a **pas** encore tourné contre un vrai bucket R2 ou S3 : essayez d'abord sur un bucket vide. Une suppression conditionnelle est une vérification de la version puis une suppression (non atomique).
- La conception, et la suite (plusieurs serveurs sur un bucket), sont dans [STORAGE_BACKENDS.md](STORAGE_BACKENDS.md).
- Rien ne change pour l'agent MCP : il travaille sur le dossier servi.

## Réseau

Le serveur doit pouvoir joindre un relais : un navigateur passe toujours par là. Par défaut, le premier démarrage choisit un des relais
publics de n0 et le garde, car les liens le nomment ; s'il devient injoignable, le serveur refuse de démarrer et `--relay` en choisit un
autre (les liens changent alors). Pour héberger le vôtre : [RELAY.md](RELAY.md). Le trafic est chiffré entre le serveur et chaque invité ;
le relais ne peut pas le lire. Le serveur, lui, détient le tableau en clair.

Les liens contiennent aussi les adresses du serveur (publique et locales), pour que les invités tentent un chemin direct : quiconque a
un lien les apprend. `--hide-addresses` les retire : les invités passent alors par le relais, même si un invité connecté peut encore
les apprendre quand un chemin direct s'établit.

Aucun port n'est à ouvrir (`--agent` n'écoute que sur `127.0.0.1`, et `--http` aussi sauf indication contraire). Sans `--web-dir`, le
serveur ne sert pas de client web : les liens navigateur ouvrent la page publiée, qui doit parler la même version du protocole de
partage que le serveur.

## Limites

- Un dossier ne sert que ses propres fichiers, pas ceux de ses sous-dossiers ; un tableau, une fois lu, reste en mémoire jusqu'à l'arrêt.
- Un invité ne peut pas changer les verrous : ce qui est verrouillé dans le fichier le reste pendant qu'il est servi.
- On ne peut pas exclure un invité en particulier. Quiconque a un lien, même de lecture seule, peut prendre toutes les places libres et
  les garder ; la seule réponse est `--new-links`, qui coupe les deux liens.
- `--new-links` ne change pas l'identité réseau du serveur : un ancien détenteur sait toujours où frapper. Pour la changer aussi,
  supprimez `<tableau>.serve`, ou `.inkboard-server.json` pour un dossier (tous les liens changent).
- Le journal n'est pas découpé. Avec Docker, réglez-le, par exemple `--log-opt max-size=10m --log-opt max-file=3`.
