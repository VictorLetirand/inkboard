# Servir un tableau sans écran

*English version: [../SERVER.md](../SERVER.md)*

`inkboard-server` sert un fichier `.inkboard` comme [session partagée](SHARING.md) sur une machine sans écran. Les invités rejoignent
avec les liens habituels, depuis un navigateur ou depuis l'application, et le fichier est enregistré au fil de leur travail. Personne
n'est là pour les accepter.

> **État.** Nouveau et peu utilisé. Il se compile depuis les sources ou avec Docker ; aucun binaire ni image n'est publié.

## Lancer

```bash
cargo run --release -p inkboard-server -- serve plan.inkboard --create
```

Les liens sont écrits dans `plan.inkboard.links` (`--show-links` les affiche aussi). Arrêt par Ctrl+C, SIGTERM ou en fermant le terminal (sous Windows, Ctrl+Break aussi) : les invités sont
prévenus, le tableau est enregistré, le réseau est fermé.

Avec Docker :

```bash
docker build -f packaging/docker/server.Dockerfile -t inkboard-server .
docker run -d --name board -v "$PWD/boards:/data" inkboard-server serve plan.inkboard --create
```

Le conteneur tourne avec l'utilisateur 10001, qui doit pouvoir écrire dans le dossier monté.

## Options

| Option | Effet |
|---|---|
| `--create` | crée un tableau vide quand le fichier n'existe pas |
| `--name <nom>` | nom affiché dans la liste des participants (`Server` par défaut) |
| `--max-guests <n>` | invités présents en même temps (10 par défaut) |
| `--relay <url>` | relais à utiliser, retenu pour les démarrages suivants |
| `--hide-addresses` | ne met pas les adresses IP du serveur dans les liens |
| `--new-links` | nouvelles clés : les liens déjà donnés ne marchent plus |
| `--show-links` | affiche aussi les liens |
| `--web-page <url>` | page ouverte par les liens navigateur |

## Un lien vaut accès

**Quiconque a un lien entre, avec les droits de ce lien** (modification ou lecture seule). Ni approbation ni mot de passe. Ne donnez les
liens qu'à des personnes de confiance, et lancez `serve --new-links` pour mettre fin à ceux déjà donnés. Révoquer demande un
redémarrage et coupe tous les liens, pas celui d'une personne.

## Les fichiers à côté du tableau

| Fichier | Contenu |
|---|---|
| `<tableau>.serve` | identité réseau du serveur, les deux clés de lien, le relais. **Secret** : avec lui, on peut se faire passer pour ce serveur. Sauvegardez-le si les liens doivent survivre à un changement de machine. |
| `<tableau>.links` | les liens, réécrits à chaque démarrage. **Secret** aussi. |
| `<tableau>.lock` | un seul serveur par tableau |

Sous Linux et macOS, les deux premiers ne sont lisibles que par leur propriétaire ; sous Windows, les droits du dossier s'appliquent. Le
journal ne contient jamais de clé, de lien ni de contenu du tableau ; il montre les noms choisis par les invités.

## Ce qui survit à un redémarrage

- Les liens : même identité, mêmes clés, même relais.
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

- Un tableau par serveur.
- Un invité ne peut pas changer les verrous : ce qui est verrouillé dans le fichier le reste pendant qu'il est servi.
- On ne peut pas exclure un invité en particulier. Quiconque a un lien, même de lecture seule, peut prendre toutes les places libres et
  les garder ; la seule réponse est `--new-links`, qui coupe les deux liens.
- `--new-links` ne change pas l'identité réseau du serveur : un ancien détenteur sait toujours où frapper. Pour la changer aussi,
  supprimez `<tableau>.serve` (tous les liens changent).
- Le journal n'est pas découpé. Avec Docker, réglez-le, par exemple `--log-opt max-size=10m --log-opt max-file=3`.
