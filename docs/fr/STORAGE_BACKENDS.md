# User story : les tableaux sur du stockage objet (S3 / Cloudflare R2), conception cible

Statut : proposition, rien n'est implémenté. Écrit après une première lecture de `inkboard-server` (`folder.rs`, `main.rs`) et de `inkboard-core::serial`. C'est la cible complète ; l'ordre de livraison est à la fin.

## Histoire

En tant que personne qui fait tourner `inkboard-server` sur des machines jetables (conteneur, VM, serverless), je veux que les tableaux vivent dans un bucket compatible S3 (Cloudflare R2 d'abord), pour que :
- le serveur n'ait aucun disque durable : un redémarrage, un redéploiement ou un changement d'hôte ne perd rien ;
- plusieurs serveurs puissent servir les mêmes tableaux (mise à jour progressive, secours, un par région) sans jamais les corrompre ;
- rien ne change pour les personnes et les agents : mêmes liens, même page web, même `/mcp`.

## Aujourd'hui

Le serveur sert un **dossier**. Tout passe par `std::fs` : liste, vérifications `symlink_metadata`, sauvegarde atomique (fichier temporaire puis `rename`, `serial.rs`), `create_dir`, `remove_file`. Chaque tableau a des fichiers voisins (`.serve` clés des liens, `.links`, `.lock`) et le dossier a un verrou (`.inkboard-server.lock`) : un serveur par dossier. Aucun client S3 n'existe. Un bucket monté marche mais est lent, sans verrou et dangereux avec deux serveurs.

## Conception cible

**1. Un trait `Storage`** dans une nouvelle crate `inkboard-storage` (le cœur reste sans entrées/sorties). Opérations, toutes par nom relatif à la racine :
`list(prefixe) -> [{nom, taille, version}]`, `get(nom) -> (octets, version)`, `put(nom, octets, cond) -> version` avec `cond` = `Any | IfAbsent | IfVersion(v)`, `delete(nom, IfVersion?)`, `copy(de, vers)`. `version` est une chaîne opaque (ETag pour S3 ; taille + mtime + empreinte pour le dossier). Les échecs sont typés : `NotFound`, `Conflict` (précondition refusée), `Unavailable` (réessayer), `Denied`, `Corrupt`.

**2. Trois implémentations** : `LocalFolder` (le comportement d'aujourd'hui, même `rename` atomique, même refus des liens symboliques et des noms bizarres), `S3` (SigV4, tout endpoint compatible S3, style chemin ou hôte virtuel, R2 d'abord ; envoi multipart au-delà d'un seuil ; chiffrement côté serveur laissé au bucket), `Memory` (tests, injection de pannes : latence, erreurs, conflits).

**3. Tout est objet.** Tableaux, `.serve`, `.links` et verrous de tableau deviennent des objets sous le même préfixe ; `folder.rs` ne parle plus qu'au trait. Renommer un tableau = `copy` + `delete` (S3 n'a pas de renommage), dans un ordre tel qu'un plantage laisse un doublon, jamais une perte, et une passe de réparation au démarrage supprime le doublon.

**4. Plusieurs écrivains, sans risque.**
- *Bail de serveur* : chaque serveur inscrit `servers/<id>` (hôte, heure de démarrage, expiration) et le maintient. C'est de l'information, pas un verrou.
- *Concurrence optimiste par tableau* : chaque sauvegarde est `put(..., IfVersion(v))`. Sur `Conflict`, le serveur recharge le tableau distant ; si l'autre modification touche d'autres objets, il réapplique ses opérations en attente par-dessus (l'éditeur applique déjà des opérations, pas des documents entiers), sinon il garde la version distante et prévient l'auteur (même message qu'un fichier modifié sur disque aujourd'hui). Un tableau n'est jamais écrasé en silence.
- *Sessions en direct* : les personnes qui éditent un tableau doivent être sur un seul serveur à la fois (le relais et la présence sont en mémoire). Un tableau a un **bail d'hébergement** (`leases/<tableau>`, créé par `IfAbsent` puis renouvelé par `IfVersion`, expiration de quelques secondes, barrière par la version) : le serveur qui le tient fait tourner la session en direct ; un autre serveur qui reçoit une requête pour ce tableau répond par une redirection vers le détenteur (ou reprend le bail une fois expiré). Vérifié : `docs/fr/RELAY.md` dit que le relais ne garde rien et que l'ordinateur de l'hôte reste le serveur de la session ; la session en direct vit donc dans la mémoire d'un seul serveur et un bail d'hébergement est nécessaire.

**5. Vitesse masquée, rien de perdu.** Les lectures passent par un cache local revalidé par la version. Les écritures sont regroupées et retardées un peu (quelques secondes, réglable), avec un petit journal local pour qu'un plantage entre la modification et l'envoi soit rattrapé au démarrage suivant. Les envois ratés sont retentés avec attente croissante ; le journal du serveur, la page d'accueil et `/status` montrent ce qui est en attente et depuis combien de temps ; à l'arrêt, les écritures en attente sont vidées (attente bornée, puis signalement). Les changements faits par d'autres serveurs sont vus en interrogeant `list` (R2 n'a pas de notification bon marché), à un intervalle qui s'adapte à l'activité.

**6. Contenu lourd à part (deuxième temps du format).** Les images et pages de PDF importées au-delà d'une taille sont stockées une fois sous `assets/<sha256>` et référencées par le tableau : un trait de crayon ne renvoie pas des mégaoctets, et deux tableaux qui partagent une image partagent l'objet. Demande un numéro de version du format et un lecteur qui ouvre encore les tableaux à ressources intégrées.

**7. Sécurité.** Les clés viennent de l'environnement ou d'un fichier (jamais de la ligne de commande, jamais dans un journal, un tableau, un lien ni une erreur envoyée à un agent) ; un jeton limité à un bucket suffit ; le nom du bucket et l'endpoint ne sont pas montrés aux agents ni aux invités (même règle que les chemins locaux) ; HTTPS seulement sauf `--allow-insecure-endpoint` (serveurs de test locaux) ; les noms d'objets sont validés comme les noms de dossier aujourd'hui (pas de `..`, pas de caractères étranges).

**8. Exploitation.** `inkboard-server --storage s3://bucket/prefixe --endpoint URL --region auto` ; `ink storage copy <de> <vers>` (du local vers le bucket et retour, avec vérification que tout est arrivé) ; `ink storage check` (identifiants, liste, écriture conditionnelle prise en charge, décalage d'horloge, réparations) ; indicateurs dans `/status` (écritures en attente, dernier succès, tentatives, conflits, détenteur du bail).

## Critères d'acceptation

1. La même suite de tests de comportement passe sur `LocalFolder`, `Memory` et `S3` (contre le faux serveur) ; le mode dossier ne change pas pour les utilisateurs.
2. Un plantage à n'importe quel point d'une sauvegarde ou d'un renommage laisse tous les tableaux lisibles (testé en coupant le faux serveur à chaque requête).
3. Deux serveurs qui écrivent le même tableau ne perdent jamais une modification en silence ; un conflit perdu est signalé à son auteur.
4. Un tableau a au plus une session en direct à la fois sur tous les serveurs ; si le détenteur meurt, un autre reprend dans la durée du bail.
5. Bucket injoignable quelques minutes : l'édition continue, rien n'est perdu, et tout arrive au bucket ensuite.
6. Aucune clé, aucun endpoint ni nom de bucket dans une ligne de journal, une page, un fichier de tableau, un lien ou un résultat d'outil (testé en parcourant toutes les sorties d'une session avec des valeurs reconnaissables).
7. `ink storage check` distingue : mauvaises clés, bucket absent, écriture conditionnelle non prise en charge, décalage d'horloge.

## Contrepartie MCP (le MCP suit chaque ajout)

- Les agents passent par le `/mcp` du serveur, qui marche sur ce que le serveur stocke ; `list_boards` et `describe_board` cachent les détails de stockage.
- `inkboard-mcp` (local, stdio) reçoit `--storage` une fois le serveur prêt, par le même trait, pour que `create_board` et les autres marchent aussi sur un bucket.
- `docs/MCP.md`, `docs/fr/` et le skill `inkboard-diagrams` disent que sur un bucket les chemins de tableaux sont des noms, pas des chemins de fichiers.

## Ordre de livraison (chaque étape peut sortir seule)

1. Trait, `LocalFolder` et `Memory` ; `folder.rs` et `serial` passent par le trait ; aucun changement visible ; tous les tests existants verts.
   - Fait en chemin (pas dans cet ordre) : crate `inkboard-storage` avec le trait, `LocalFolder`, `Memory`, une suite de conformité commune ; un `Mirror` (un dossier local gardé en phase avec un stockage, un seul écrivain) ; un backend `S3` (SigV4 écrit à la main, testé contre un faux serveur et les exemples de signature d'AWS, **pas encore contre un vrai bucket**) ; `inkboard-server --mirror <dossier ou s3://...>`. Cela donne « pas de disque durable, un serveur » sans toucher à `folder.rs`.
   - Reste à faire pour cette étape : `folder.rs` et `inkboard-mcp` travaillent avec des `Path` (verrous du système, fichiers privés, identité de fichier pour l'agent, politique de liens). Les mettre sur le trait demande que le trait grandisse (verrous, fichiers privés) ou qu'une partie reste locale. Les étapes 3 et 4 (plusieurs serveurs) en dépendent.
2. Backend `S3` avec faux serveur et tests de conformité ; `--storage` avec un seul serveur et le journal local ; `ink storage check` et `copy`.
3. Concurrence optimiste et rechargement sur conflit ; interrogation des changements des autres serveurs.
4. Bail d'hébergement et redirections (plusieurs serveurs).
   - Fait sous une forme plus simple : **un bail pour tout le serveur** (`leases/server`, même mécanisme d'écritures conditionnelles) ; plusieurs serveurs peuvent donc être lancés sur une copie, un travaille et les autres attendent, et un serveur de secours reprend (même identité, donc les liens continuent de marcher). Non fait : des serveurs qui travaillent **en même temps sur des tableaux différents**. Constaté en construisant le premier : un lien désigne un serveur (adresse, identité), donc des détenteurs par tableau demandent des liens qui suivent le détenteur (une redirection ou une façade qui route par tableau) ; c'est une décision à part, à prendre avec les gens qui utilisent les liens.
5. Ressources stockées à part (changement de format).
6. Essai sur un vrai R2 avec un jeton limité, tests de charge et de pannes.

## Questions ouvertes

- Client S3 : SigV4 écrit à la main sur le client HTTP déjà présent dans le serveur (binaire et liste `cargo deny` les plus petits) ou une crate (`rust-s3` ; `aws-sdk-s3` est lourd). Recommandation : à la main, la surface fait six appels.
- Réappliquer des opérations en attente sur un tableau plus récent (point 4) : vérifié dans `inkboard-core/src/history.rs`. Les opérations sont adressées par identifiant de page et d'objet et `Document::apply` ignore une page ou un objet absent : c'est faisable. Limites : `Replace` écrit l'objet `after` en entier (deux modifications du même objet : la dernière gagne, donc le serveur doit comparer `before` à l'objet distant et signaler un conflit s'ils diffèrent), et `Insert`/`Reorder` utilisent des positions (bornées, l'ordre peut différer). L'étape 3 détecte ces cas et les signale au lieu de deviner.
- Que coûte à un éditeur la perte de quelques secondes d'écriture retardée lors d'un plantage brutal du serveur (le journal ne couvre que le même hôte) ?
- Coûts sur R2 : pas de frais de sortie, mais écritures et listes sont facturées : délai et intervalle d'interrogation à régler avec de vrais chiffres.
